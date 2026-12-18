#![cfg(windows)]

use std::ptr::null_mut;
use windows_sys::Win32::UI::Shell::ExtractIconExW;

#[test]
fn windows_shell_finds_an_icon_in_each_executable() {
    for path in [
        env!("CARGO_BIN_EXE_mergesync"),
        env!("CARGO_BIN_EXE_mergesync-approval"),
        #[cfg(feature = "mcp")]
        env!("CARGO_BIN_EXE_mergesync-mcp"),
        #[cfg(feature = "short-alias")]
        env!("CARGO_BIN_EXE_ms"),
    ] {
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        // SAFETY: The path is NUL-terminated. Index -1 and null output buffers
        // query the icon group count without allocating any icon handles.
        let count = unsafe { ExtractIconExW(wide.as_ptr(), -1, null_mut(), null_mut(), 0) };
        assert_eq!(count, 1, "expected one application icon group in {path}");
    }
}
