#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Launched by launchd as the privileged helper daemon (macOS only).
    #[cfg(target_os = "macos")]
    if std::env::args().any(|arg| arg == lockbox_lib::helper::HELPER_FLAG) {
        lockbox_lib::helper::run_helper_server();
        return;
    }
    lockbox_lib::run();
}
