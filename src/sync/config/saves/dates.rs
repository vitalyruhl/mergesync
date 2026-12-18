//! Use UTC for stable names across time zones and daylight-saving transitions.
use super::*;

pub(super) fn expand(path: &Path) -> Result<PathBuf> {
    let s = path.to_str().ok_or(Error::UnsafePath)?;
    #[cfg(windows)]
    let (year, month, day, hour, minute, second) = {
        // SAFETY: GetSystemTime returns a fully initialized UTC value.
        let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTime(&mut t) };
        (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    };
    #[cfg(unix)]
    let (year, month, day, hour, minute, second) = {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Sync("INVALID_TIME"))?
            .as_secs();
        let now: libc::time_t = now.try_into().map_err(|_| Error::Sync("INVALID_TIME"))?;
        let mut t = std::mem::MaybeUninit::<libc::tm>::uninit();
        // SAFETY: the inputs are valid and gmtime_r initializes t on success.
        let t = unsafe {
            if libc::gmtime_r(&now, t.as_mut_ptr()).is_null() {
                return fail("INVALID_TIME");
            }
            t.assume_init()
        };
        (
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec,
        )
    };
    let date = format!("{year:04}-{month:02}-{day:02}");
    let datetime = format!("{date}_{hour:02}-{minute:02}-{second:02}");
    let expanded = s
        .replace("{year}", &format!("{year:04}"))
        .replace("{date}", &date)
        .replace("{datetime}", &datetime);
    for part in expanded.split('{').skip(1) {
        if let Some((key, _)) = part.split_once('}')
            && key.chars().all(|c| c.is_ascii_alphabetic())
        {
            return fail("INVALID_TEMPLATE");
        }
    }
    Ok(PathBuf::from(expanded))
}
