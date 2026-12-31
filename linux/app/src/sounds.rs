//! Chimes, sound files and speech for popups. Sent sounds replace each other, as on the TV.

use crate::{
    media::stream,
    preferences::{Preferences, test_suite},
    surroundings::command,
    web::{Address, RUNTIME},
};
use gstreamer::{self as gst, prelude::*};
use gtk::glib;
use pipup_desktop_core::PopupProps;
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    env, fs,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};
use tokio::{sync::oneshot, task::AbortHandle};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
    pub name: String,
    pub language: String,
}

pub struct Sounds {
    me: Weak<Self>,
    preferences: Rc<Preferences>,
    /// Nobody hears a popup they cannot see: set while the screen is off or locked.
    quiet: Cell<bool>,
    /// Test runs use the real engines at zero volume.
    silent: bool,
    owner: RefCell<Option<String>>,
    chiming: RefCell<Option<Chime>>,
    speaking: RefCell<Option<AbortHandle>>,
    log: RefCell<Vec<String>>,
}

struct Chime {
    player: gst::Element,
    _watch: gst::bus::BusWatchGuard,
}

impl Sounds {
    pub fn new(preferences: Rc<Preferences>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            preferences,
            quiet: Cell::default(),
            silent: test_suite().is_some(),
            owner: RefCell::default(),
            chiming: RefCell::default(),
            speaking: RefCell::default(),
            log: RefCell::default(),
        })
    }

    pub fn set_quiet(&self, quiet: bool) {
        self.quiet.set(quiet);
    }

    fn is_allowed(&self) -> bool {
        !self.quiet.get() && !self.preferences.get(|p| p.mute_all)
    }

    /// Everything a newly shown popup should be heard with.
    pub fn announce(&self, props: &PopupProps, key: &str) {
        let chimed = props.sound.as_deref().filter(|s| !s.is_empty()).and_then(|s| self.play(s, props.sound_volume, key));
        self.speak_after(props.tts.as_deref(), props.tts_language.as_deref(), key, chimed);
    }

    pub fn play_chime(&self) {
        let _ = self.play("default", None, "");
    }

    /// Returns something that says when it is time to speak over it.
    fn play(&self, sound: &str, volume: Option<f64>, key: &str) -> Option<oneshot::Receiver<()>> {
        if !self.is_allowed() {
            return None;
        }
        self.end_chime();
        self.owner.replace(Some(key.into()));
        self.note(|| format!("sound {sound}"));
        let volume = if self.silent { 0.0 } else { volume.unwrap_or(1.0).clamp(0.0, 1.0) * self.preferences.get(|p| p.sound_volume) };
        let is_default = sound.eq_ignore_ascii_case("default");
        let (uri, login) = if is_default {
            (self.chime_file().and_then(|f| glib::filename_to_uri(f, None).ok())?.to_string(), None)
        } else {
            match Address::web(sound) {
                Some(address) => (address.url.into(), address.login),
                None => {
                    self.note(|| "error not a sound address".into());
                    return None;
                }
            }
        };
        let (tell, ended) = oneshot::channel();
        match self.start(&uri, login, volume, tell) {
            Ok(chime) => _ = self.chiming.replace(Some(chime)),
            Err(e) => self.note(|| format!("error {e}")),
        }
        is_default.then_some(ended)
    }

    fn start(&self, uri: &str, login: Option<(String, String)>, volume: f64, ended: oneshot::Sender<()>) -> Result<Chime, String> {
        stream::prepare()?;
        let (sink, control) = stream::sound(false)?;
        control.set_property("volume", volume);
        let player = stream::make("playbin3")?;
        player.set_property("uri", uri);
        player.set_property("audio-sink", &sink);
        player.set_property("video-sink", &stream::make("fakesink")?);
        player.connect("source-setup", false, move |values| {
            let source = values[1].get::<gst::Element>().ok()?;
            if let Some((user, password)) = login.as_ref().filter(|_| source.has_property("user-id")) {
                source.set_property("user-id", user);
                source.set_property("user-pw", password);
            }
            None
        });
        let (me, ended) = (self.me.clone(), Cell::new(Some(ended)));
        let watch = player.bus().ok_or("GStreamer has no bus")?.add_watch_local(move |_, message| {
            let problem = match message.view() {
                gst::MessageView::Eos(_) => None,
                gst::MessageView::Error(error) => Some(error.error().to_string()),
                _ => return glib::ControlFlow::Continue,
            };
            if let Some(ended) = ended.take() {
                let _ = ended.send(());
            }
            if let (Some(me), Some(problem)) = (me.upgrade(), problem) {
                me.note(|| format!("error {problem}"));
            }
            glib::ControlFlow::Break
        });
        let _watch = watch.map_err(|e| e.to_string())?;
        let _ = player.set_state(gst::State::Playing);
        Ok(Chime { player, _watch })
    }

    fn end_chime(&self) {
        if let Some(chime) = self.chiming.take() {
            stream::finish(chime.player);
        }
    }

    pub fn speak(&self, text: Option<&str>, language: Option<&str>, key: &str) {
        self.speak_after(text, language, key, None);
    }

    fn speak_after(&self, text: Option<&str>, language: Option<&str>, key: &str, after: Option<oneshot::Receiver<()>>) {
        let Some(text) = text.map(str::trim).filter(|t| !t.is_empty() && self.is_allowed()) else { return };
        self.hush();
        self.owner.replace(Some(key.into()));
        let language = language.map(|l| l.replace('_', "-")).filter(|l| !l.is_empty());
        // the chosen voice, unless the sender asks for a language it does not speak
        let voice = self.preferences.get(|p| p.voice.clone()).filter(|v| language.as_deref().is_none_or(|l| speaks(v, l)));
        let named = voice.as_ref().map(|v| v.language.clone()).or(language).unwrap_or_default();
        self.note(|| format!("speech {named} {text}"));
        let volume = if self.silent { 0.0 } else { self.preferences.get(|p| p.speech_volume) };
        let mut say = command("spd-say");
        say.args(["--wait", "--application-name", "PiPup-desktop", "--volume", &format!("{:.0}", volume.clamp(0.0, 1.0) * 200.0 - 100.0)]);
        if let Some(voice) = voice {
            say.args(["--synthesis-voice", &voice.name]);
        }
        if !named.is_empty() {
            say.args(["--language", &named]);
        }
        say.arg("--").arg(text).kill_on_drop(true);
        say.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let task = RUNTIME.spawn(async move {
            if let Some(after) = after {
                let _ = tokio::time::timeout(Duration::from_millis(1500), after).await;
            }
            // without speech-dispatcher this PC is silent, and the popup still says it all
            let _ = say.status().await;
        });
        self.speaking.replace(Some(task.abort_handle()));
    }

    fn hush(&self) {
        let Some(speaking) = self.speaking.take() else { return };
        if !speaking.is_finished() {
            speaking.abort();
            RUNTIME.spawn(async { _ = command("spd-say").arg("--stop").status().await });
        }
    }

    /// The person closed this popup, so they have heard enough of it.
    pub fn stop(&self, key: &str) {
        if self.owner.borrow().as_deref() == Some(key) {
            self.stop_all();
        }
    }

    pub fn stop_all(&self) {
        if self.owner.take().is_none() {
            return;
        }
        self.hush();
        self.end_chime();
        self.note(|| "stopped".into());
    }

    fn chime_file(&self) -> Option<PathBuf> {
        let chosen = self.preferences.get(|p| p.chime.clone()).map(PathBuf::from).filter(|f| f.is_file());
        chosen.or_else(|| {
            let file = self.preferences.folder().join("chime.wav");
            if !file.is_file() {
                fs::write(&file, own_chime()).ok()?;
            }
            Some(file)
        })
    }

    /// For tests.
    pub fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    /// For tests.
    pub fn is_speaking(&self) -> bool {
        self.speaking.borrow().is_some()
    }

    fn note(&self, what: impl Fn() -> String) {
        if self.silent {
            self.log.borrow_mut().push(what());
        }
    }
}

fn speaks(voice: &Voice, language: &str) -> bool {
    let first = |l: &str| l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    first(&voice.language) == first(language)
}

/// The voices speech-dispatcher offers. Empty when it is not installed.
pub async fn voices() -> Vec<Voice> {
    let list = crate::web::on_network(async {
        let mut ask = command("spd-say");
        ask.arg("--list-synthesis-voices").kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(5), ask.output()).await.ok()?.ok()
    });
    let Some(Some(answer)) = list.await else { return vec![] };
    parse_voices(&String::from_utf8_lossy(&answer.stdout))
}

/// A table with a heading: name, language, variant. Names can have spaces in them.
fn parse_voices(table: &str) -> Vec<Voice> {
    let rows = table.lines().skip(1).filter_map(|line| {
        let parts: Vec<_> = line.split_whitespace().collect();
        let (name, rest) = parts.split_at_checked(parts.len().checked_sub(2)?)?;
        (!name.is_empty()).then(|| Voice { name: name.join(" "), language: rest[0].into() })
    });
    rows.collect()
}

/// The sound files of the desktop's sound themes: name and path.
pub fn chimes() -> Vec<(String, String)> {
    let shared = env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    let mut found = vec![];
    for folder in shared.split(':').map(PathBuf::from).chain([glib::user_data_dir()]) {
        let themes = fs::read_dir(folder.join("sounds")).into_iter().flatten().flatten();
        for theme in themes.map(|t| t.path()) {
            for place in ["stereo", "."] {
                let files = fs::read_dir(theme.join(place)).into_iter().flatten().flatten().map(|f| f.path());
                found.extend(files.filter(|f| f.is_file() && is_sound(f)).filter_map(|f| {
                    let name = f.file_stem()?.to_str()?.replace(['-', '_'], " ");
                    Some((name, f.to_str()?.to_owned()))
                }));
            }
        }
    }
    found.sort();
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

fn is_sound(file: &Path) -> bool {
    file.extension().and_then(|e| e.to_str()).is_some_and(|e| ["oga", "ogg", "wav", "flac"].contains(&e))
}

/// Two soft bell notes. Desktops do not all come with sounds, so the app brings its own.
fn own_chime() -> Vec<u8> {
    const RATE: u32 = 44_100;
    let length = (RATE as f32 * 1.4) as usize;
    let bell = |frequency: f32, t: f32| {
        if t < 0.0 {
            return 0.0;
        }
        let partial = |ratio: f32, level: f32, fade: f32| (std::f32::consts::TAU * frequency * ratio * t).sin() * level * (-t * fade).exp();
        (partial(1.0, 0.6, 4.0) + partial(2.0, 0.2, 7.0) + partial(3.01, 0.08, 11.0)) * (t * 200.0).min(1.0)
    };
    let samples = (0..length).flat_map(|i| {
        let t = i as f32 / RATE as f32;
        // nothing may be left to click at the end
        let end = ((length - i) as f32 / 2000.0).min(1.0);
        (((bell(880.0, t) + bell(1174.66, t - 0.16)) * 0.45 * end * f32::from(i16::MAX)) as i16).to_le_bytes()
    });
    let size = length as u32 * 2;
    let mut file = Vec::with_capacity(size as usize + 44);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(size + 36).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend_from_slice(&RATE.to_le_bytes());
    file.extend_from_slice(&(RATE * 2).to_le_bytes());
    file.extend_from_slice(b"\x02\0\x10\0data");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend(samples);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_may_have_spaces_in_their_names() {
        let table = "                 NAME LANGUAGE VARIANT\n        English+male1    en-GB    none\n   Annie van Dam       nl     none\n";
        let voices = parse_voices(table);
        assert_eq!(voices[1], Voice { name: "Annie van Dam".into(), language: "nl".into() });
        assert!(speaks(&voices[0], "en_AU") && !speaks(&voices[1], "en"));
    }

    #[test]
    fn the_chime_is_a_sound_file_that_ends_quietly() {
        let file = own_chime();
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(file[40..44].try_into().unwrap()) as usize, file.len() - 44);
        let samples: Vec<_> = file[44..].chunks(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).collect();
        assert!(samples.iter().max() > Some(&8000) && samples.last() < Some(&10));
    }
}
