//! Paradise Chateau as a native program.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod data;
mod generated;
mod update;

fn main() {
    let home = data::home();
    let user_dir = std::env::var_os("PC_SAVE_DIR").map_or_else(|| home.join("save"), Into::into);
    let exe = std::env::current_exe().unwrap_or_default();
    let update = update::updater(&home, exe.clone(), data::launched());
    let load = Box::new(move |p: &std::sync::atomic::AtomicU32| data::load(&home, p));
    let end = pc_runtime::app::run(pc_runtime::app::Options { load, program: generated::program(), user_dir, update });
    if matches!(end, Ok(true)) {
        // The menu asked for a restart after an update.
        let _ = std::process::Command::new(exe).spawn();
    }
    if let Err(e) = end {
        eprintln!("error: {e}");
        if let Some((code, _)) = [data::MISSING, data::WRONG].into_iter().find(|k| k.1 == e) {
            // The launcher shows its own message for these.
            std::process::exit(code);
        }
        report(&e);
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn report(text: &str) {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(owner: *mut core::ffi::c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    // SAFETY: both strings are zero-terminated and outlive the call.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Paradise Chateau").as_ptr(), 0x10);
    }
}
/// Started from a desktop there is no terminal to read, so also try the common dialog programs.
#[cfg(not(windows))]
fn report(text: &str) {
    use std::io::IsTerminal;
    use std::process::Command;
    if std::io::stderr().is_terminal() || std::env::var_os("PC_SCRIPT").is_some() {
        return;
    }
    if Command::new("kdialog").args(["--title", "Paradise Chateau", "--error", text]).status().is_err() {
        let _ = Command::new("zenity")
            .args(["--error", "--no-markup", "--title=Paradise Chateau", &format!("--text={text}")])
            .status();
    }
}
