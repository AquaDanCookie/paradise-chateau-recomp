//! Adds this copy of the game to the desktop's app menu. Wayland desktops also take the taskbar icon from there.
use std::path::PathBuf;

const ICON: &[u8] = include_bytes!("../../../assets/icon.png");

pub fn install() -> Result<(), String> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("There is no home folder.")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let icon = data.join("icons/hicolor/256x256/apps/paradise-chateau.png");
    // Inside quotes the format wants these characters escaped, and a percent sign doubled.
    let path = exe.display().to_string();
    let quoted: String = path.chars().fold(String::new(), |mut s, c| {
        match c {
            '\\' => s.push_str("\\\\\\\\"),
            '"' | '`' | '$' => s.extend(['\\', '\\', c]),
            '%' => s.push_str("%%"),
            c => s.push(c),
        }
        s
    });
    // The full icon path works even where the desktop has cached the icon folder.
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Paradise Chateau\nComment=Explore the chateau and solve its puzzles\n\
         Exec=\"{quoted}\"\nIcon={}\nTerminal=false\nCategories=Game;AdventureGame;\nStartupWMClass=paradise-chateau\n",
        icon.display()
    );
    let e = |e: std::io::Error| format!("Could not add it: {e}");
    crate::files::replace(&icon, ICON).map_err(e)?;
    crate::files::replace(&data.join("applications/paradise-chateau.desktop"), entry.as_bytes()).map_err(e)
}
