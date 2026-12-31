//! Volume, display, apps and playback of this PC.

use crate::{
    preferences::{Preferences, test_suite},
    session::Session,
    surroundings,
    volume::Volume,
};
use futures_util::future::LocalBoxFuture;
use gtk::{gio, gio::prelude::*, glib};
use pipup_desktop_core::{Controls, InstalledApp, Part, PlaybackCommand, SystemVolume};
use std::{env, rc::Rc};
use url::Url;

pub struct PcControls {
    preferences: Rc<Preferences>,
    session: Rc<Session>,
    volume: Rc<Volume>,
}

impl PcControls {
    pub fn new(preferences: Rc<Preferences>, session: Rc<Session>) -> Self {
        Self { preferences, session, volume: Volume::new() }
    }
}

impl Controls for PcControls {
    fn can(&self, part: Part) -> bool {
        part != Part::Display || self.session.display().is_possible()
    }

    fn allows(&self, part: Part) -> bool {
        let switched_on = self.preferences.get(|p| match part {
            Part::Volume => p.allow_volume,
            Part::Display => p.allow_display,
            Part::Apps => p.allow_apps,
            Part::Playback => p.allow_playback,
        });
        switched_on && self.can(part)
    }

    fn volume(&self) -> Option<SystemVolume> {
        self.volume.get()
    }
    fn set_volume(&self, level: f64) -> bool {
        self.volume.set(level)
    }
    fn set_muted(&self, muted: bool) -> bool {
        self.volume.set_muted(muted)
    }

    fn is_display_on(&self) -> bool {
        self.session.display().is_on()
    }

    fn set_display(&self, on: bool) -> LocalBoxFuture<'_, bool> {
        Box::pin(async move {
            // a test must not blank the screen of whoever runs it
            if !on && test_suite().is_some() && env::var_os("PIPUP_PRIVATE_DESKTOP").is_none() {
                return false;
            }
            self.session.display().set(on).await
        })
    }

    fn installed_apps(&self) -> LocalBoxFuture<'_, Vec<InstalledApp>> {
        Box::pin(async { apps().into_iter().map(|(public, _)| public).collect() })
    }

    fn open(&self, app: Option<String>, link: Option<Url>) -> LocalBoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let Some(app) = app else {
                let Some(link) = link else { return Ok(()) };
                return surroundings::open_link(&link).await;
            };
            let same = |a: &str| a.to_lowercase() == app.to_lowercase();
            let file = |i: &gio::AppInfo| i.id().is_some_and(|id| same(&id) || same(id.trim_end_matches(".desktop")));
            let found = apps().into_iter().find(|(public, info)| same(&public.id) || same(&public.name) || file(info));
            let (public, info) = found.ok_or_else(|| format!("{app} is not installed"))?;
            let links: Vec<_> = link.iter().map(Url::as_str).collect();
            if !links.is_empty() && !info.supports_uris() {
                return Err(format!("{} cannot be given a link", public.name));
            }
            surroundings::open(&info, &links).await
        })
    }

    fn send(&self, command: PlaybackCommand) -> LocalBoxFuture<'_, bool> {
        Box::pin(async move { send(command).await.unwrap_or(false) })
    }
}

/// What the desktop's own menu of apps shows.
fn apps() -> Vec<(InstalledApp, gio::AppInfo)> {
    let mut found: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|a| {
            let (id, name) = (a.id()?.to_string(), a.display_name().to_string());
            Some((InstalledApp { id: public_id(&name, &id), name }, a))
        })
        .collect();
    found.sort_by_cached_key(|(a, _)| (a.name.to_lowercase(), a.id.clone()));
    found
}

/// The integration only takes letters, digits, dots and underscores, with a dot somewhere.
fn public_id(name: &str, file: &str) -> String {
    let id = file.trim_end_matches(".desktop");
    if id.contains('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_')) {
        return id.into();
    }
    let words: Vec<_> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let plain: String = words.join("_").chars().take(60).collect();
    // FNV-1a: it has to be the same after an update of this app
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{}.{:06x}", if plain.is_empty() { "app" } else { &plain }, hash >> 40)
}

const PLAYERS: &str = "org.mpris.MediaPlayer2.";

/// None when the bus or the player did not answer.
async fn send(command: PlaybackCommand) -> Option<bool> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let ask = async |to: &str, path: &str, interface: &str, method: &str, with: Option<&glib::Variant>| {
        bus.call_future(Some(to), path, interface, method, with, None, gio::DBusCallFlags::NO_AUTO_START, 2000).await.ok()
    };
    let names = ask("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames", None).await?;
    let (names,) = names.get::<(Vec<String>,)>()?;
    let (path, player) = ("/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player");
    let mut best: Option<(u8, String)> = None;
    for name in names.into_iter().filter(|n| n.starts_with(PLAYERS)) {
        let what = (player, "PlaybackStatus").to_variant();
        let Some(answer) = ask(&name, path, "org.freedesktop.DBus.Properties", "Get", Some(&what)).await else { continue };
        let status = answer.child_value(0).as_variant().and_then(|v| v.get::<String>()).unwrap_or_default();
        let mut rank = match status.as_str() {
            "Playing" => 4,
            "Paused" => 2,
            _ => 0,
        };
        // only passes on what another player does
        if !name.ends_with(".playerctld") {
            rank += 1;
        }
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((rank, name));
        }
    }
    let Some((_, name)) = best else { return Some(false) };
    let method = match command {
        PlaybackCommand::PlayPause => "PlayPause",
        PlaybackCommand::Play => "Play",
        PlaybackCommand::Pause => "Pause",
        PlaybackCommand::Stop => "Stop",
        PlaybackCommand::Next => "Next",
        PlaybackCommand::Previous => "Previous",
    };
    Some(ask(&name, path, player, method, None).await.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_are_what_the_integration_takes() {
        assert_eq!(public_id("Files", "org.gnome.Nautilus.desktop"), "org.gnome.Nautilus");
        let firefox = public_id("Firefox Web Browser", "firefox.desktop");
        assert!(firefox.starts_with("Firefox_Web_Browser.") && firefox.len() == "Firefox_Web_Browser.".len() + 6, "{firefox}");
        assert_ne!(firefox, public_id("Firefox Web Browser", "firefox-esr.desktop"));
        assert!(public_id("Télé", "tele-1.desktop").starts_with("T_l."));
        assert!(public_id("日本", "x.y-z.desktop").starts_with("app."));
    }
}
