//! The desktop's list of programs that start when this person signs in.

use crate::APP_ID;
use gtk::glib;
use std::{env, fs, io, path::PathBuf};

fn file() -> PathBuf {
    glib::user_config_dir().join("autostart").join(format!("{APP_ID}.desktop"))
}

pub fn is_on() -> bool {
    fs::read_to_string(file()).is_ok_and(|text| is_entry_on(&text))
}

/// Desktops switch an entry off by a line in it instead of deleting it.
fn is_entry_on(text: &str) -> bool {
    !text.lines().any(|l| matches!(l.replace(' ', "").as_str(), "Hidden=true" | "X-GNOME-Autostart-enabled=false"))
}

pub fn set(on: bool) {
    let result = if on { write() } else { fs::remove_file(file()).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) };
    if let Err(e) = result {
        eprintln!("opening at sign-in could not be changed: {e}");
    }
}

/// An AppImage that was moved or updated has another path now.
pub fn refresh() {
    if is_on() && fs::read_to_string(file()).is_ok_and(|text| text != entry()) {
        set(true);
    }
}

fn write() -> io::Result<()> {
    let file = file();
    fs::create_dir_all(file.parent().expect("it is in a folder"))?;
    fs::write(file, entry())
}

/// Where this app is, or the AppImage it came in.
pub fn program() -> PathBuf {
    env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| env::current_exe().ok()).unwrap_or_else(|| "pipup-desktop".into())
}

fn entry() -> String {
    let program = quoted(&program().to_string_lossy());
    format!("[Desktop Entry]\nType=Application\nName=PiPup-desktop\nIcon={APP_ID}\nExec={program} --background\nX-GNOME-Autostart-enabled=true\n")
}

/// As the desktop entry specification wants it: quoted for the command, then escaped for the file.
fn quoted(path: &str) -> String {
    let mut text = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => text.extend(['\\', '\\', c]),
            '\\' => text.push_str("\\\\\\\\"),
            '%' => text.push_str("%%"),
            c => text.push(c),
        }
    }
    text + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quoted() {
        assert_eq!(quoted("/home/a b/PiPup 100%.AppImage"), "\"/home/a b/PiPup 100%%.AppImage\"");
        assert_eq!(quoted("/a$b"), "\"/a\\\\$b\"");
    }

    #[test]
    fn a_desktop_can_switch_it_off() {
        assert!(is_entry_on(&entry()));
        assert!(!is_entry_on("[Desktop Entry]\nHidden = true\n"));
        assert!(!is_entry_on("[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"));
    }
}
