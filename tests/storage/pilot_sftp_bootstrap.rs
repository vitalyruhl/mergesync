//! Operator-only marker bootstrap. Compiled separately with --cfg pilot_bootstrap.
use super::*;
use std::os::windows::{
    fs::OpenOptionsExt,
    io::{AsRawHandle, RawHandle},
};
const DESTINATION: &str = "/bootstrap";

#[repr(C)]
#[derive(Default)]
struct StandardInfo {
    allocation: i64,
    end: i64,
    links: u32,
    pending: u8,
    directory: u8,
}
impl StandardInfo {
    fn single_file(&self, size: usize, attributes: u32) -> bool {
        self.links == 1
            && self.pending == 0
            && self.directory == 0
            && self.end == size as i64
            && attributes & 0x400 == 0
    }
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileInformationByHandleEx(
        file: RawHandle,
        class: i32,
        info: *mut StandardInfo,
        size: u32,
    ) -> i32;
    fn GetFinalPathNameByHandleW(file: RawHandle, path: *mut u16, len: u32, flags: u32) -> u32;
}

fn open_source(path: &Path, size: usize) -> Result<fs::File> {
    let name = path.to_str().ok_or(Denied)?.replace('/', "\\");
    let bytes = name.as_bytes();
    if bytes.get(1..3) != Some(b":\\")
        || !bytes[0].is_ascii_alphabetic()
        || name[3..]
            .split('\\')
            .any(|p| p.is_empty() || p.ends_with(['.', ' ']) || p.contains(':'))
    {
        return Err(Denied);
    }
    let root = [bytes[0] as u16, 58, 92, 0];
    // SAFETY: NUL-terminated drive root, no access to the supplied path yet.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 3 | 6) {
        return Err(Denied);
    }
    for ancestor in path
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let meta = fs::symlink_metadata(ancestor)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(Denied);
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() != size as u64 {
        return Err(Denied);
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000) // FILE_FLAG_OPEN_REPARSE_POINT
        .open(path)?;
    let handle = file.as_raw_handle();
    let mut info = StandardInfo::default();
    let mut resolved = vec![0u16; 32768];
    // SAFETY: The file stays open and the two output buffers have the stated
    // lengths. FileStandardInfo is class 1 in the Windows SDK.
    let (ok, len) = unsafe {
        (
            GetFileInformationByHandleEx(
                handle,
                1,
                &mut info,
                std::mem::size_of::<StandardInfo>() as u32,
            ),
            GetFinalPathNameByHandleW(handle, resolved.as_mut_ptr(), resolved.len() as u32, 0)
                as usize,
        )
    };
    if ok == 0
        || !info.single_file(size, file.metadata()?.file_attributes())
        || len == 0
        || len >= resolved.len()
    {
        return Err(Denied);
    }
    let final_name = String::from_utf16(&resolved[..len]).map_err(|_| Denied)?;
    if !final_name
        .strip_prefix(r"\\?\")
        .is_some_and(|p| p.eq_ignore_ascii_case(&name))
    {
        return Err(Denied);
    }
    Ok(file)
}

// Check the binary age v1 envelope. No key or plaintext enters this tool.
fn envelope(data: &[u8]) -> bool {
    let Some(header) = data.strip_prefix(AGE) else {
        return false;
    };
    let Some(split) = header.windows(5).position(|s| s == b"\n--- ") else {
        return false;
    };
    let tail = &header[split + 5..];
    header.starts_with(b"-> ")
        && tail.len() >= 44 + 32
        && tail[43] == b'\n'
        && tail[..43]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(c))
        && header[..split]
            .iter()
            .all(|c| c.is_ascii_graphic() || b" \n".contains(c))
}

fn source(path: &Path, expected: &str, size: &str) -> Result<Vec<u8>> {
    let len = size.parse::<usize>().map_err(|_| Denied)?;
    if !(1..=LIMIT).contains(&len) || len.to_string() != size || !hash(expected) {
        return Err(Denied);
    }
    let mut file = open_source(path, len)?;
    let mut data = vec![0; len];
    file.read_exact(&mut data)?;
    if file.read(&mut [0])? != 0 || !envelope(&data) || digest(&data)? != expected {
        return Err(Denied);
    }
    Ok(data)
}

fn lstat(sftp: &mut Sftp, path: &[u8]) -> Result<(u32, u64)> {
    let frame = sftp.call(7, path, 105)?.ok_or(Unavailable)?;
    let mut attrs = Packet(&frame);
    let result = attrs.attributes()?;
    if !attrs.0.is_empty() {
        return Err(Unavailable);
    }
    Ok(result)
}

fn upload(mut sftp: Sftp, data: &[u8]) -> Result<Reply> {
    sftp.initialize()?;
    let dir = string(sftp.directory.as_bytes());
    if lstat(&mut sftp, &dir)?.0 & 0o170000 != 0o040000 {
        return Err(Denied);
    }
    sftp.create_exclusive(MARKER, data, 0o400)?;
    let path = sftp.path(MARKER);
    let (mode, size) = lstat(&mut sftp, &path)?;
    if mode & 0o170000 != 0o100000 || size != data.len() as u64 || sftp.read(MARKER)? != data {
        return Err(Unknown);
    }
    Ok(Reply::Written)
}

fn prepare() -> Result<(Command, Vec<u8>)> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [path, sha, length] = args.as_slice() else {
        return Err(Denied);
    };
    let data = source(
        Path::new(path),
        sha.to_str().ok_or(Denied)?,
        length.to_str().ok_or(Denied)?,
    )?;
    let exe = env::current_exe()?;
    let root = exe.parent().ok_or(Denied)?;
    let binding = Binding::parse(&read_local(&root.join("pilot.conf"))?)?;
    if !matches!(
        binding.directory.as_str(),
        "/lab" | "/storage" | DESTINATION
    ) {
        return Err(Denied);
    }
    Ok((binding.ssh(root)?, data))
}

pub(super) fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let Ok((cmd, data)) = prepare() else {
        eprintln!("REFUSED");
        std::process::exit(2)
    };
    let reply = supervise(cmd, Duration::from_secs(30), move |tx, rx| {
        upload(
            Sftp {
                tx,
                rx,
                sequence: 0,
                directory: DESTINATION.into(),
            },
            &data,
        )
    });
    if reply != Ok(Reply::Written) {
        eprintln!("UNCONFIRMED");
        std::process::exit(1)
    }
    println!("VERIFIED");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    struct Lab(PathBuf);
    impl Lab {
        fn new(tag: &str) -> Self {
            let root = env::temp_dir().join(format!("marker {} {tag}", std::process::id()));
            fs::create_dir(&root).unwrap();
            fs::create_dir(root.join("bootstrap")).unwrap();
            Self(root)
        }
        fn send(&self, data: Vec<u8>, deny_read: bool) -> Result<Reply> {
            let mut cmd = Command::new(r"C:\Windows\System32\OpenSSH\sftp-server.exe");
            cmd.current_dir(&self.0)
                .env_clear()
                .env("PROGRAMDATA", &self.0);
            let operations = if deny_read {
                "open,close,write,lstat"
            } else {
                "open,close,read,write,lstat"
            };
            cmd.args(["-p", operations]);
            supervise(cmd, Duration::from_secs(8), move |tx, rx| {
                let session = Sftp {
                    tx,
                    rx,
                    sequence: 0,
                    directory: DESTINATION.trim_start_matches('/').into(),
                };
                upload(session, &data)
            })
        }
    }
    impl Drop for Lab {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(env::temp_dir().as_path()));
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn marker() -> Vec<u8> {
        [
            AGE,
            b"-> X25519 synthetic\nAAAA\n--- ",
            &[b'A'; 43],
            b"\n",
            &[42; 64],
        ]
        .concat()
    }
    #[test]
    fn check_bytes_hash_length_and_source_before_connection() {
        let lab = Lab::new("source");
        let input = lab.0.join(MARKER);
        let data = marker();
        fs::write(&input, &data).unwrap();
        let expected = digest(&data).unwrap();
        let n = data.len().to_string();
        assert_eq!(source(&input, &expected, &n), Ok(data.clone()));
        for size in ["0", "-1", "1", "67108865", "18446744073709551616"] {
            assert!(source(&input, &expected, size).is_err());
        }
        assert!(source(&input, &"0".repeat(64), &n).is_err());
        assert!(source(Path::new(MARKER), &expected, &n).is_err());
        assert!(source(&lab.0, &expected, &n).is_err());
        assert!(source(&lab.0.join("bootstrap/../mergesync.json"), &expected, &n).is_err());
        assert!(
            source(
                Path::new(r"\\host.invalid\share\mergesync.json"),
                &expected,
                &n
            )
            .is_err()
        );
        for invalid in [
            b"plaintext".as_slice(),
            b"age-encryption.org/v1\nnot-an-envelope",
        ] {
            fs::write(&input, invalid).unwrap();
            assert!(
                source(
                    &input,
                    &digest(invalid).unwrap(),
                    &invalid.len().to_string()
                )
                .is_err()
            );
        }
    }
    #[test]
    fn reject_reparse_points_and_multiple_links_without_creating_them() {
        let mut info = StandardInfo {
            links: 1,
            end: 128,
            ..Default::default()
        };
        assert!(info.single_file(128, 0x80));
        assert!(!info.single_file(128, 0x400));
        info.links = 2;
        assert!(!info.single_file(128, 0x80));
    }
    #[test]
    fn exclusive_upload_never_replaces_even_an_identical_marker() {
        let lab = Lab::new("publish");
        let data = marker();
        assert_eq!(lab.send(data.clone(), false), Ok(Reply::Written));
        assert!(lab.send(data.clone(), false).is_err());
        let mut other = data.clone();
        *other.last_mut().unwrap() ^= 1;
        assert!(lab.send(other, false).is_err());
        let dir = lab.0.join("bootstrap");
        assert_eq!(fs::read(dir.join(MARKER)).unwrap(), data);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[test]
    fn uncertain_readback_leaves_one_unmodified_claim() {
        let lab = Lab::new("unconfirmed");
        let data = marker();
        assert!(lab.send(data.clone(), true).is_err());
        assert_eq!(
            fs::read(lab.0.join("bootstrap").join(MARKER)).unwrap(),
            data
        );
    }
}
