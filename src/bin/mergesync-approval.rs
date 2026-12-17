//! Install separately in the protected platform location. No Git, SMB or
//! project filesystem operations take place in this process.
fn main() -> std::process::ExitCode {
    if mergesync::sync::approval::helper().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
