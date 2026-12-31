//! WebKit runs pages in processes of its own, which it only looks for in the folder it was built for. In an AppImage
//! they are elsewhere, and so is everything they need.
//!
//! WebKit has no setting for that folder. Its files stay as they are; what is changed is the name of the folder in the
//! memory of this process, before WebKit first reads it. The new name has to be as long as the old one, so it is a link
//! in the person's runtime folder, which nobody else can write to.

use crate::surroundings;
use rustix::mm::{MprotectFlags, mprotect};
use std::{env, fs, os::unix::fs::symlink, path::Path};

thread_local! {
    static CONTEXT: Result<webkit6::WebContext, String> = make();
}

/// With NVIDIA's own driver, videos in pages are plain green when WebKit hands them over as GL textures, so there it has
/// to do without. It reads this when it starts, and its processes inherit it.
///
/// # Safety
/// Nothing else may be running in this process yet, because it changes the environment.
pub unsafe fn prepare() {
    const NO_TEXTURES: &str = "WEBKIT_GST_DISABLE_GL_SINK";
    if Path::new("/proc/driver/nvidia/version").exists() && env::var_os(NO_TEXTURES).is_none() {
        unsafe { env::set_var(NO_TEXTURES, "1") };
    }
}

/// What all pages share, or why there can be no pages.
pub fn context() -> Result<webkit6::WebContext, String> {
    CONTEXT.with(Clone::clone)
}

fn make() -> Result<webkit6::WebContext, String> {
    if let Some(app) = surroundings::app_folder() {
        // WebKit would end the whole app when it cannot start these
        for (program, package) in [("/usr/bin/bwrap", "bubblewrap"), ("/usr/bin/xdg-dbus-proxy", "xdg-dbus-proxy")] {
            if !Path::new(program).exists() {
                return Err(format!("This PC needs {package} to show web pages"));
            }
        }
        settle(&app).map_err(|e| {
            eprintln!("web pages: {e}");
            "Web pages do not work in this AppImage".to_owned()
        })?;
        let made = webkit6::WebContext::new();
        made.add_path_to_sandbox(app, true);
        return Ok(made);
    }
    Ok(webkit6::WebContext::new())
}

fn settle(app: &Path) -> Result<(), String> {
    let folder = app.join("usr/lib/webkitgtk-6.0");
    let built_for = fs::read_to_string(app.join("usr/lib/webkitgtk-6.0.place")).map_err(|e| e.to_string())?;
    let built_for = built_for.trim_end();
    let link = gtk::glib::user_runtime_dir().join("pipup-wk");
    let link = link.to_str().ok_or("the runtime folder has a strange name")?;
    let new = same_length(link, built_for.len()).ok_or("the runtime folder has a long name")?;
    let _ = fs::remove_file(link);
    symlink(&folder, link).map_err(|e| e.to_string())?;
    match rename_in_memory(built_for.as_bytes(), new.as_bytes()) {
        0 => Err("WebKit does not name its folder".into()),
        _ => Ok(()),
    }
}

/// More slashes do not change what a path means.
fn same_length(path: &str, length: usize) -> Option<String> {
    let (folder, name) = path.rsplit_once('/')?;
    Some(format!("{folder}{}{name}", "/".repeat(length.checked_sub(path.len())? + 1)))
}

/// Replaces a text in the constants of the loaded WebKit, and says how often it was there.
fn rename_in_memory(old: &[u8], new: &[u8]) -> usize {
    assert_eq!(old.len(), new.len());
    let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mut count = 0;
    for line in maps.lines().filter(|l| l.contains("/libwebkitgtk-6.0.so") || l.contains("/libjavascriptcoregtk-6.0.so")) {
        let mut parts = line.split_whitespace();
        let (Some(range), Some("r--p")) = (parts.next(), parts.next()) else { continue };
        let mut ends = range.split('-').filter_map(|end| usize::from_str_radix(end, 16).ok());
        let (Some(start), Some(end)) = (ends.next(), ends.next()) else { continue };
        let place = std::ptr::with_exposed_provenance_mut::<u8>(start);
        // SAFETY: the kernel just listed this range as mapped and readable, and WebKit is never unloaded. The mapping
        // is private, so a change stays in this process.
        let found: Vec<_> = {
            let bytes = unsafe { std::slice::from_raw_parts(place, end - start) };
            bytes.windows(old.len()).enumerate().filter(|(_, text)| *text == old).map(|(at, _)| at).collect()
        };
        if found.is_empty() {
            continue;
        }
        // SAFETY: the same range, which holds constants only. It is writable just for these lines, nothing in WebKit
        // was started yet that could read them, and each text ends within the range.
        unsafe {
            if mprotect(place.cast(), end - start, MprotectFlags::READ | MprotectFlags::WRITE).is_err() {
                continue;
            }
            for at in &found {
                place.add(*at).copy_from_nonoverlapping(new.as_ptr(), new.len());
            }
            let _ = mprotect(place.cast(), end - start, MprotectFlags::READ);
        }
        count += found.len();
    }
    count
}

#[cfg(test)]
mod tests {
    use super::same_length;

    #[test]
    fn a_path_grows_but_keeps_its_meaning() {
        assert_eq!(same_length("/run/user/1/w", 16).as_deref(), Some("/run/user/1////w"));
        assert_eq!(same_length("/run/user/1/w", 13).as_deref(), Some("/run/user/1/w"));
        assert_eq!(same_length("/run/user/1/w", 12), None);
    }
}
