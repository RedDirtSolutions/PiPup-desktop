//! Starting other programs, and what the AppImage's starter (`packaging/AppRun`) put around this one: our own libraries
//! in the environment, which others must not get.

use gtk::{gdk, gio, prelude::*};
use std::{env, ffi::OsString, path::PathBuf};

/// The folder of the unpacked AppImage, when this runs from one.
pub fn app_folder() -> Option<PathBuf> {
    env::var_os("PIPUP_APPDIR").map(PathBuf::from)
}

/// What the starter changed, with the values from before. None was not set at all.
fn originals() -> impl Iterator<Item = (String, Option<OsString>)> {
    env::vars_os()
        .filter_map(|(name, value)| Some((name.to_str()?.strip_prefix("PIPUP_ORIGINAL_")?.to_owned(), Some(value).filter(|v| !v.is_empty()))))
}

/// A program of the system, with the system's own libraries.
pub fn command(program: &str) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    for (name, value) in originals() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

/// Opens a link, or an app with links, as the desktop would.
pub async fn open(app: &gio::AppInfo, links: &[&str]) -> Result<(), String> {
    let context = match gdk::Display::default() {
        Some(display) => display.app_launch_context().upcast(),
        None => gio::AppLaunchContext::new(),
    };
    for (name, value) in originals() {
        match value {
            Some(value) => context.setenv(name, value),
            None => context.unsetenv(name),
        }
    }
    app.launch_uris_future(links, Some(&context)).await.map_err(|e| e.message().to_owned())
}

/// Opens a link in the app that is chosen for such links.
pub async fn open_link(link: &url::Url) -> Result<(), String> {
    let app = gio::AppInfo::default_for_uri_scheme(link.scheme()).ok_or_else(|| format!("no app opens {} links", link.scheme()))?;
    open(&app, &[link.as_str()]).await
}
