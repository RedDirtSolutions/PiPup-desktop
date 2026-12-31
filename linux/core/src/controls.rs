use crate::{
    device::Device,
    fields::switch,
    http::{Reply, Request},
};
use futures_util::future::LocalBoxFuture;
use serde_json::{Map, Value, json};
use std::rc::Rc;
use url::Url;

/// What Home Assistant may do to the PC besides showing popups. Every part is off until the person at the PC allows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Volume,
    Display,
    Apps,
    Playback,
}

impl Part {
    /// As it is called in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Display => "Display",
            Self::Apps => "Apps and links",
            Self::Playback => "Playback",
        }
    }
}

/// The app implements this; tests use a stand-in.
pub trait Controls {
    /// Whether this desktop has a way to do it at all.
    fn can(&self, _: Part) -> bool {
        true
    }
    /// Switched on in the settings, and possible.
    fn allows(&self, part: Part) -> bool;

    /// None when there is no sound output.
    fn volume(&self) -> Option<SystemVolume>;
    /// `level` is 0 to 1. False when the output has no volume of its own.
    fn set_volume(&self, level: f64) -> bool;
    fn set_muted(&self, muted: bool) -> bool;

    fn is_display_on(&self) -> bool;
    /// Returns whether the display got there.
    fn set_display(&self, on: bool) -> LocalBoxFuture<'_, bool>;

    fn installed_apps(&self) -> LocalBoxFuture<'_, Vec<InstalledApp>>;
    /// Opens an app, a link, or a link in an app.
    fn open(&self, app: Option<String>, link: Option<Url>) -> LocalBoxFuture<'_, Result<(), String>>;
    fn send(&self, command: PlaybackCommand) -> LocalBoxFuture<'_, bool>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemVolume {
    pub level: f64,
    pub muted: bool,
    pub adjustable: bool,
}

impl SystemVolume {
    fn describe(self) -> Map<String, Value> {
        let percent = (self.level * 100.0).round() as i64;
        object(json!({
            "level": percent, "step": percent, "max": 100, "muted": self.muted, "fixed": !self.adjustable, "absolute": self.adjustable,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackCommand {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

const KEYS: [(&str, PlaybackCommand); 6] = [
    ("play_pause", PlaybackCommand::PlayPause),
    ("play", PlaybackCommand::Play),
    ("pause", PlaybackCommand::Pause),
    ("stop", PlaybackCommand::Stop),
    ("next", PlaybackCommand::Next),
    ("previous", PlaybackCommand::Previous),
];

/// Schemes whose links are files, or can run something, on a Linux desktop.
const FILE_SCHEMES: [&str; 26] = [
    "file",
    "smb",
    "sftp",
    "ssh",
    "fish",
    "ftp",
    "ftps",
    "dav",
    "davs",
    "webdav",
    "webdavs",
    "nfs",
    "afp",
    "afc",
    "mtp",
    "gphoto2",
    "admin",
    "trash",
    "recent",
    "burn",
    "computer",
    "network",
    "javascript",
    "vbscript",
    "data",
    "shell",
];

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

fn answer(status: u16, message: impl Into<String>, extra: Map<String, Value>) -> Reply {
    let mut body = extra;
    body.insert("ok".into(), (status == 200).into());
    body.insert("message".into(), message.into().into());
    Reply::json(status, &body.into())
}

fn refuse(status: u16, message: impl Into<String>) -> Reply {
    answer(status, message, Map::new())
}

fn not_allowed(part: Part, controls: Option<&dyn Controls>) -> Reply {
    let name = part.name();
    if controls.is_some_and(|c| !c.can(part)) {
        return refuse(501, format!("this PC's desktop does not let apps do that ({name})"));
    }
    refuse(501, format!("not allowed on this PC; turn on {name} under Control in PiPup-desktop's settings there"))
}

/// The parts of `/state` that make the integration create its control entities. Only what is allowed is there, so Home
/// Assistant shows no switch that cannot work.
pub(crate) fn add_to_state(controls: &dyn Controls, state: &mut Map<String, Value>) {
    let [volume, display, apps, playback] = [Part::Volume, Part::Display, Part::Apps, Part::Playback].map(|p| controls.allows(p));
    if display {
        state.insert("power".into(), json!({"canWake": true, "canSleep": true, "sleepMethod": "display"}));
    }
    if volume && let Some(v) = controls.volume() {
        state.insert("volume".into(), v.describe().into());
    }
    if volume || apps || playback {
        let mut keys: Vec<&str> = if playback { KEYS.map(|k| k.0).to_vec() } else { vec![] };
        if display {
            keys.push("wakeup");
        }
        state.insert("control".into(), json!({"launch": apps, "keys": keys}));
    }
}

impl Device {
    /// None when the path is not a control request.
    pub(crate) async fn control(&self, request: &Request) -> Option<Reply> {
        let allowed = |part| {
            let controls = self.controls();
            controls.clone().filter(|c| c.allows(part)).ok_or_else(|| not_allowed(part, controls.as_deref()))
        };
        let reply = match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/power") => match allowed(Part::Display) {
                Ok(c) => power(request, c).await,
                Err(no) => no,
            },
            ("GET" | "POST", "/volume") => match allowed(Part::Volume) {
                Ok(c) => match c.volume() {
                    None => refuse(501, "this PC has no sound output"),
                    Some(now) if request.method == "GET" => Reply::json(200, &now.describe().into()),
                    Some(now) => change_volume(request, now, &*c),
                },
                Err(no) => no,
            },
            ("GET" | "POST", "/apps") => match allowed(Part::Apps) {
                Ok(c) => {
                    let apps = c.installed_apps().await;
                    let apps: Vec<_> = apps.iter().map(|a| json!({"package": a.id, "label": a.name, "tv": false})).collect();
                    Reply::json(200, &json!({"apps": apps}))
                }
                Err(no) => no,
            },
            ("POST", "/launch") => match allowed(Part::Apps) {
                Ok(c) => launch(request, c).await,
                Err(no) => no,
            },
            ("POST", "/key") => {
                let name = request.query("key").unwrap_or("").to_ascii_lowercase();
                if name == "wakeup" {
                    match allowed(Part::Display) {
                        Ok(c) => wake_up(c).await,
                        Err(no) => no,
                    }
                } else if let Some((_, command)) = KEYS.into_iter().find(|(k, _)| *k == name) {
                    match allowed(Part::Playback) {
                        Ok(c) if c.send(command).await => refuse(200, format!("sent {name}")),
                        Ok(_) => refuse(500, format!("no player on this PC took {name}")),
                        Err(no) => no,
                    }
                } else {
                    refuse(400, format!("PiPup-desktop knows these keys: {}, wakeup", KEYS.map(|k| k.0).join(", ")))
                }
            }
            _ => return None,
        };
        Some(reply)
    }
}

async fn wake_up(controls: Rc<dyn Controls>) -> Reply {
    let was_on = controls.is_display_on();
    let on = controls.set_display(true).await;
    let message = match (was_on, on) {
        (true, _) => "already awake",
        (_, true) => "woke",
        _ => "the screen stayed off",
    };
    answer(200, message, object(json!({"woke": on && !was_on})))
}

async fn power(request: &Request, controls: Rc<dyn Controls>) -> Reply {
    let on = match request.query("state").unwrap_or("").to_ascii_lowercase().as_str() {
        "on" | "wake" | "true" | "1" => true,
        "off" | "sleep" | "false" | "0" => false,
        "toggle" => !controls.is_display_on(),
        _ => return Reply::invalid("state must be on, off or toggle"),
    };
    let reached = controls.set_display(on).await;
    let state = if on { "on" } else { "off" };
    Reply::json(200, &json!({"state": state, "ok": true, "method": "display", "reached": reached, "screenOn": controls.is_display_on()}))
}

fn change_volume(request: &Request, now: SystemVolume, controls: &dyn Controls) -> Reply {
    let given = |key| request.query(key).filter(|v| !v.is_empty()).map(str::to_ascii_lowercase);
    let done = match (given("level"), given("step"), given("mute")) {
        (Some(level), None, None) => match level.parse::<f64>() {
            Ok(percent) if (0.0..=100.0).contains(&percent) => controls.set_volume(percent / 100.0),
            _ => return refuse(400, "level must be 0-100"),
        },
        (None, Some(step), None) => {
            let direction = match step.as_str() {
                // a plain + in an address is a space
                "up" | "+" | " " | "raise" => 1.0,
                "down" | "-" | "lower" => -1.0,
                _ => return refuse(400, "step must be up or down"),
            };
            // 2%, like the Windows app
            controls.set_volume((now.level + direction / 50.0).clamp(0.0, 1.0))
        }
        (None, None, Some(mute)) => match if mute == "toggle" { Some(!now.muted) } else { switch(&mute) } {
            Some(muted) => controls.set_muted(muted),
            None => return refuse(400, "mute must be on, off or toggle"),
        },
        _ => return refuse(400, "give exactly one of level=0-100, step=up|down, mute=on|off|toggle"),
    };
    let after = controls.volume().unwrap_or(now).describe();
    if done { answer(200, "ok", after) } else { answer(501, "the sound output of this PC has no volume control", after) }
}

async fn launch(request: &Request, controls: Rc<dyn Controls>) -> Reply {
    let given = |key| request.query(key).filter(|v| !v.is_empty()).map(str::to_owned);
    let (app, uri) = (given("package"), given("uri"));
    if app.is_none() && uri.is_none() {
        return refuse(400, "give package=<app> and/or uri=<link>");
    }
    let link = match uri.as_deref().map(Url::parse) {
        None => None,
        // one letter is a drive on another system, not a scheme
        Some(Ok(link)) if link.scheme().len() > 1 => {
            if FILE_SCHEMES.contains(&link.scheme()) {
                return refuse(400, "files cannot be opened from Home Assistant");
            }
            Some(link)
        }
        Some(_) => return refuse(400, "uri is not a link"),
    };
    let mut woke = false;
    if controls.allows(Part::Display) && !controls.is_display_on() && request.query("wake").and_then(switch) != Some(false) {
        woke = controls.set_display(true).await;
    }
    if let Err(problem) = controls.open(app.clone(), link).await {
        return refuse(404, problem);
    }
    let on = controls.is_display_on();
    answer(200, "launched", object(json!({"package": app, "uri": uri, "woke": woke, "maybeBlocked": false, "screenOn": on})))
}
