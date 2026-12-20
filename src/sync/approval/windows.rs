use super::{DENIED, Result, fail, selection};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, WAIT_OBJECT_0},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        Threading::{
            GetExitCodeProcess, INFINITE, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject,
        },
    },
    UI::Shell::{
        FOLDERID_ProgramFiles, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        SHGetKnownFolderPath, ShellExecuteExW,
    },
};
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
unsafe fn string(p: *const u16) -> OsString {
    // Both Win32 allocation functions below return NUL-terminated strings.
    unsafe {
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(p, n))
    }
}
pub(super) fn root() -> Result<PathBuf> {
    let mut p = null_mut();
    // Use the system known folder, never a caller-controlled PATH search.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut p) < 0 {
            return Err(DENIED);
        }
        let base = PathBuf::from(string(p));
        CoTaskMemFree(p.cast());
        Ok(base.join("MergeSync"))
    }
}
pub(super) fn invoke(request: &str) -> Result<()> {
    let dir = root()?;
    let helper = dir.join("mergesync-approval.exe");
    if !helper.try_exists()? {
        return fail("APPROVAL_HELPER_MISSING");
    }
    selection::directory(&dir)?;
    selection::open_single_file(&helper)?;
    let exe = wide(helper.as_os_str());
    let cwd = wide(dir.as_os_str());
    let args = wide(request.as_ref());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: windows_sys::w!("runas"),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        lpDirectory: cwd.as_ptr(),
        ..Default::default()
    };
    // Buffers live through the synchronous shell call. Only this process
    // handle can authorize this request. A canceled prompt fails closed.
    unsafe {
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(DENIED);
        }
        let launched = ShellExecuteExW(&mut info);
        CoUninitialize();
        if launched == 0 || info.hProcess.is_null() {
            return Err(DENIED);
        }
        let mut exit = 1;
        let ok = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut exit) != 0
            && exit == 0;
        CloseHandle(info.hProcess);
        if !ok {
            return Err(DENIED);
        }
    }
    Ok(())
}

pub(super) fn caller(pid: u32) -> Result<String> {
    // Query the live caller token, even if a different administrator approved.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(DENIED);
        }
        let mut token = null_mut();
        let ok = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        CloseHandle(process);
        if ok == 0 {
            return Err(DENIED);
        }
        let mut buffer = [0usize; 128];
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut size,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err(DENIED);
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(DENIED);
        }
        let value = string(sid).to_string_lossy().into_owned();
        LocalFree(sid.cast());
        Ok(value)
    }
}
pub(super) fn create(dir: &Path, user: &str) -> Result<()> {
    std::fs::create_dir(dir)?;
    restrict(dir, user)
}
pub(super) fn restrict(path: &Path, user: &str) -> Result<()> {
    let rights = if path.is_dir() { "GRGX" } else { "GR" };
    let acl = format!("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;{rights};;;{user})");
    apply_acl(path, &acl, OWNER_SECURITY_INFORMATION)
}

// Only for a newly allocated, empty exchange state directory. New keys and
// checkpoints inherit this DACL. Do not change the owner or require elevation.
pub(super) fn private_exchange_state(dir: &Path) -> Result<()> {
    selection::directory(dir)?;
    if std::fs::read_dir(dir)?.next().is_some() {
        return Err(DENIED);
    }
    let user = caller(std::process::id())?;
    let acl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user})");
    apply_acl(dir, &acl, 0)
}

fn apply_acl(path: &Path, acl: &str, owner_flags: u32) -> Result<()> {
    let mut sd = null_mut();
    // SIDs come from the token API. Both wide strings live through the calls.
    // Free the descriptor returned by Windows regardless of the result.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(acl.as_ref()).as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(DENIED);
        }
        let ok = SetFileSecurityW(
            wide(path.as_os_str()).as_ptr(),
            owner_flags | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            sd,
        );
        LocalFree(sd);
        if ok == 0 {
            return Err(DENIED);
        }
    }
    Ok(())
}
