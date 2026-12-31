//! Settings, kept in a file that is written on every change.

use crate::sounds::Voice;
use pipup_desktop_core::{DeviceSettings, Placement};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    env, fs, io,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Look {
    /// The desktop's own colours and buttons.
    #[default]
    Native,
    /// Like the TV app.
    Classic,
}

pub const MAIN_SCREEN: &str = "main";
pub const POINTER_SCREEN: &str = "pointer";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Home Assistant recognises this PC by this id, so it must never change.
    pub device_id: String,
    pub device_name: String,
    pub webhook: Option<String>,
    pub update_source: Option<String>,
    pub update_checks: bool,
    pub trusted_addresses: Vec<String>,
    pub only_trusted: bool,
    /// Multiplies the automatic fit-to-screen scale.
    pub size_factor: f64,
    pub look: Look,
    /// [`MAIN_SCREEN`], [`POINTER_SCREEN`] or the id of one display.
    pub screen: String,
    pub remember_placements: bool,
    /// Where popups were dragged to, by popup id.
    pub placements: BTreeMap<String, Placement>,
    pub mute_all: bool,
    /// Escape closes popups. Off by default, because the app in use then misses that key press.
    pub escape_dismisses: bool,
    /// 0 to 1, on top of the volume a popup asks for.
    pub sound_volume: f64,
    pub speech_volume: f64,
    /// Path of a sound file, for popups that ask for the default chime; None is the app's own.
    pub chime: Option<String>,
    /// None follows the system setting.
    pub voice: Option<Voice>,
    // What Home Assistant may do to this PC. All off until switched on here.
    pub allow_volume: bool,
    pub allow_display: bool,
    pub allow_apps: bool,
    pub allow_playback: bool,
    pub did_set_up: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_id: uuid::Uuid::new_v4().to_string(),
            device_name: host_name(),
            webhook: None,
            update_source: None,
            update_checks: true,
            trusted_addresses: vec![],
            only_trusted: true,
            size_factor: 1.0,
            look: Look::Native,
            screen: MAIN_SCREEN.into(),
            remember_placements: true,
            placements: BTreeMap::new(),
            mute_all: false,
            escape_dismisses: false,
            sound_volume: 1.0,
            speech_volume: 1.0,
            chime: None,
            voice: None,
            allow_volume: false,
            allow_display: false,
            allow_apps: false,
            allow_playback: false,
            did_set_up: false,
        }
    }
}

pub fn host_name() -> String {
    let name = rustix::system::uname().nodename().to_string_lossy().trim_end_matches(".local").to_owned();
    if name.is_empty() { "Linux PC".into() } else { name }
}

/// Lets the contract tests run a second copy with its own settings and port. Debug builds only.
pub fn test_suite() -> Option<String> {
    if cfg!(debug_assertions) { env::var("PIPUP_TEST_SUITE").ok() } else { None }
}

pub fn test_port() -> Option<u16> {
    if cfg!(debug_assertions) { env::var("PIPUP_TEST_PORT").ok()?.parse().ok() } else { None }
}

type Listener = Rc<dyn Fn(&Settings, &Settings)>;

pub struct Preferences {
    settings: RefCell<Settings>,
    listeners: RefCell<Vec<(usize, Listener)>>,
    file: PathBuf,
}

impl Preferences {
    pub fn load() -> Rc<Self> {
        Self::load_from(match test_suite() {
            Some(suite) => env::temp_dir().join(suite),
            None => gtk::glib::user_config_dir().join("pipup-desktop"),
        })
    }

    fn load_from(folder: PathBuf) -> Rc<Self> {
        let file = folder.join("settings.json");
        let settings = match fs::read(&file) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|_| {
                let _ = fs::copy(&file, folder.join("settings.json.damaged"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        let made = Rc::new(Self { settings: RefCell::new(settings), listeners: RefCell::default(), file });
        made.save(); // keeps the new device id
        made
    }

    pub fn folder(&self) -> &Path {
        self.file.parent().expect("the file is in a folder")
    }

    pub fn get<T>(&self, read: impl FnOnce(&Settings) -> T) -> T {
        read(&self.settings.borrow())
    }

    /// Saves and tells everyone, if anything is different afterwards.
    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        let old = self.settings.borrow().clone();
        change(&mut self.settings.borrow_mut());
        let new = self.settings.borrow().clone();
        if new == old {
            return;
        }
        self.save();
        let listeners: Vec<_> = self.listeners.borrow().iter().map(|(_, l)| l.clone()).collect();
        for listener in listeners {
            listener(&old, &new);
        }
    }

    /// `listener` gets the settings as they were and as they are. The number is for [`Self::disconnect`].
    pub fn connect_changed(&self, listener: impl Fn(&Settings, &Settings) + 'static) -> usize {
        let mut listeners = self.listeners.borrow_mut();
        let id = listeners.last().map_or(0, |(id, _)| id + 1);
        listeners.push((id, Rc::new(listener)));
        id
    }

    pub fn disconnect(&self, id: usize) {
        self.listeners.borrow_mut().retain(|(i, _)| *i != id);
    }

    fn save(&self) {
        if let Err(e) = self.write() {
            eprintln!("the settings could not be saved: {e}");
        }
    }

    fn write(&self) -> io::Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(self.folder())?;
        let data = serde_json::to_vec_pretty(&*self.settings.borrow())?;
        // a PC that loses power halfway keeps the old file; nobody else may read it, the webhook is a secret
        let new = self.file.with_extension("json.new");
        let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
        file.write_all(&data)?;
        file.sync_all()?;
        fs::rename(new, &self.file)
    }
}

impl DeviceSettings for Preferences {
    fn device_id(&self) -> String {
        self.get(|s| s.device_id.clone())
    }
    fn device_name(&self) -> String {
        self.get(|s| s.device_name.clone())
    }
    fn webhook(&self) -> Option<String> {
        self.get(|s| s.webhook.clone())
    }
    fn set_webhook(&self, url: Option<String>) {
        self.change(|s| s.webhook = url);
    }
    fn update_source(&self) -> Option<String> {
        self.get(|s| s.update_source.clone())
    }
    fn set_update_source(&self, source: Option<String>) {
        self.change(|s| s.update_source = source);
    }
    fn update_checks(&self) -> bool {
        self.get(|s| s.update_checks)
    }
    fn set_update_checks(&self, on: bool) {
        self.change(|s| s.update_checks = on);
    }
    fn trusted_addresses(&self) -> Vec<String> {
        self.get(|s| s.trusted_addresses.clone())
    }
    fn set_trusted_addresses(&self, addresses: Vec<String>) {
        self.change(|s| s.trusted_addresses = addresses);
    }
    fn only_trusted(&self) -> bool {
        self.get(|s| s.only_trusted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, os::unix::fs::PermissionsExt};

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("pipup-preferences-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn settings_survive_and_stay_private() {
        let folder = folder("survive");
        let first = Preferences::load_from(folder.clone());
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        first.connect_changed(move |old, new| {
            assert!(!old.mute_all && new.mute_all);
            count.set(count.get() + 1);
        });
        first.change(|s| s.mute_all = true);
        first.change(|s| s.mute_all = true);
        assert_eq!(told.get(), 1);
        let second = Preferences::load_from(folder.clone());
        assert!(second.get(|s| s.mute_all));
        assert_eq!(second.device_id(), first.device_id());
        assert_eq!(fs::metadata(folder.join("settings.json")).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_damaged_file_is_kept_aside() {
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("settings.json"), "{ not json").unwrap();
        let made = Preferences::load_from(folder.clone());
        assert!(made.get(|s| s.only_trusted));
        assert_eq!(fs::read_to_string(folder.join("settings.json.damaged")).unwrap(), "{ not json");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn settings_from_an_older_version_get_the_missing_ones() {
        let folder = folder("older");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("settings.json"), r#"{"deviceId":"abc","muteAll":true}"#).unwrap();
        let made = Preferences::load_from(folder.clone());
        assert!(made.device_id() == "abc" && made.get(|s| s.mute_all && s.sound_volume == 1.0));
        fs::remove_dir_all(folder).unwrap();
    }
}
