//! Owns the device, its server and the popups, and tells the tray and the settings about them.

use crate::{
    controls::PcControls,
    discovery::{Announcement, Announcer},
    pictures::Picture,
    popup_window::Kind,
    popup_windows::{Ask, PopupWindows},
    preferences::{Preferences, test_port, test_suite},
    session::Session,
    sounds::Sounds,
    web::{RUNTIME, on_network},
};
use gtk::{gio, glib, prelude::*};
use pipup_desktop_core::{Device, HostInfo, HttpServer, PopupProps, Pusher, RemovalReason, Reply, Request, now};
use std::{
    cell::{Cell, RefCell},
    fs,
    rc::{Rc, Weak},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Starting,
    Waiting,
    Connected,
    Failed,
}

pub struct AppModel {
    me: Weak<Self>,
    pub kind: Kind,
    pub preferences: Rc<Preferences>,
    pub device: Rc<Device>,
    pub sounds: Rc<Sounds>,
    pub windows: Rc<PopupWindows>,
    pub session: Rc<Session>,
    /// None in tests, where a real Home Assistant must not see this PC.
    announcer: Option<Rc<Announcer>>,
    server: RefCell<Option<HttpServer>>,
    failure: RefCell<Option<String>>,
    paused_until: RefCell<Option<glib::DateTime>>,
    recent: RefCell<Vec<Rc<PopupProps>>>,
    listeners: RefCell<Vec<Weak<dyn Fn()>>>,
    expiry: RefCell<Option<glib::SourceId>>,
    is_telling: Cell<bool>,
}

type Question = (Request, oneshot::Sender<Reply>);

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MOST_RECENT: usize = 8;

impl AppModel {
    pub fn new(kind: Kind) -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let preferences = Preferences::load();
            let measure = |data| -> futures_util::future::LocalBoxFuture<'static, _> { Box::pin(Picture::measure(data)) };
            let device = Rc::new(Device::new(preferences.clone(), this_pc(), VERSION, Pusher::new(RUNTIME.handle().clone()), measure));
            let sounds = Sounds::new(preferences.clone());
            let (there, quiet) = (Rc::downgrade(&device), Rc::downgrade(&sounds));
            let session = Session::new(kind, move |on, dreaming| {
                _ = quiet.upgrade().inspect(|s| s.set_quiet(!on));
                _ = there.upgrade().inspect(|d| d.set_screen(on, dreaming));
            });
            device.set_controls(Rc::new(PcControls::new(preferences.clone(), session.clone())));
            let (there, awake) = (Rc::downgrade(&device), Rc::downgrade(&session));
            let windows = PopupWindows::new(kind, preferences.clone(), sounds.clone(), move |ask| {
                let Some(device) = there.upgrade() else { return };
                match ask {
                    Ask::Close(key) => _ = device.remove(&key, RemovalReason::Closed),
                    Ask::Press(button, key) => device.press(&button, &key),
                    Ask::Media(key, first_frame, problem) => device.note_media(&key, first_frame, problem),
                    Ask::Wake => _ = awake.upgrade().inspect(|s| s.end_screen_saver()),
                }
            });
            device.set_presenter(windows.clone());
            let there = me.clone();
            device.connect_changed(move || _ = there.upgrade().inspect(|me| me.refresh()));
            Self {
                me: me.clone(),
                kind,
                preferences,
                device,
                sounds,
                windows,
                session,
                announcer: may_announce().then(Announcer::new),
                server: RefCell::default(),
                failure: RefCell::default(),
                paused_until: RefCell::default(),
                recent: RefCell::default(),
                listeners: RefCell::default(),
                expiry: RefCell::default(),
                is_telling: Cell::default(),
            }
        })
    }

    pub async fn start(&self) {
        self.session.start();
        self.windows.measure();
        let (ask, questions) = mpsc::unbounded_channel::<Question>();
        let me = self.me.clone();
        glib::spawn_future_local(answer(me, questions));
        let started = on_network(HttpServer::start(test_port().unwrap_or(HttpServer::DEFAULT_PORT), test_suite().is_some(), move |request| {
            let (reply, answered) = oneshot::channel();
            let asked = ask.send((request, reply));
            Box::pin(async move {
                match (asked, answered.await) {
                    (Ok(()), Ok(reply)) => reply,
                    _ => Reply::text(503, "PiPup-desktop is closing"),
                }
            })
        }));
        match started.await {
            Some(Ok(server)) => _ = self.server.replace(Some(server)),
            Some(Err(e)) => _ = self.failure.replace(Some(format!("The server could not start: {e}"))),
            None => _ = self.failure.replace(Some("The server could not start.".into())),
        }
        if self.kind == Kind::Plain && self.failure.borrow().is_none() {
            self.failure.replace(Some("This desktop does not let apps show popups over other windows. Installing XWayland usually helps.".into()));
        }
        self.announce();
        let me = self.me.clone();
        self.preferences.connect_changed(move |old, new| {
            let Some(me) = me.upgrade() else { return };
            if old.device_name != new.device_name {
                me.announce();
            }
            me.changed();
        });
        let me = self.me.clone();
        gio::NetworkMonitor::default().connect_network_changed(move |_, _| _ = me.upgrade().inspect(|me| me.changed()));
        self.device.announce_start();
        self.changed();
    }

    fn announce(&self) {
        if let (Some(announcer), Some(port)) = (&self.announcer, self.port()) {
            let (id, name) = self.preferences.get(|p| (p.device_id.clone(), p.device_name.clone()));
            announcer.announce(Announcement { id, name, version: VERSION.into(), port });
        }
    }

    /// Ends the server; whatever Home Assistant asks from now on gets no answer.
    pub fn stop(&self) {
        self.server.replace(None);
        _ = self.announcer.as_ref().inspect(|a| a.stop());
        self.sounds.stop_all();
    }

    pub fn port(&self) -> Option<u16> {
        self.server.borrow().as_ref().map(HttpServer::port)
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.borrow().clone()
    }

    pub fn connection(&self) -> Connection {
        if self.failure.borrow().is_some() {
            Connection::Failed
        } else if self.server.borrow().is_none() {
            Connection::Starting
        } else if self.device.is_paired() {
            Connection::Connected
        } else {
            Connection::Waiting
        }
    }

    pub fn status(&self) -> &'static str {
        match self.connection() {
            Connection::Starting => "Starting…",
            Connection::Waiting => "Waiting for Home Assistant",
            Connection::Connected => "Connected to Home Assistant",
            Connection::Failed => "Not running: see Settings",
        }
    }

    /// Called after anything here changes, for as long as the listener is kept.
    pub fn connect_changed(&self, listener: &Rc<dyn Fn()>) {
        self.listeners.borrow_mut().push(Rc::downgrade(listener));
    }

    fn changed(&self) {
        // several changes often come together
        if self.is_telling.replace(true) {
            return;
        }
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            let Some(me) = me.upgrade() else { return };
            me.is_telling.set(false);
            let listeners: Vec<_> = {
                let mut all = me.listeners.borrow_mut();
                all.retain(|l| l.strong_count() > 0);
                all.iter().filter_map(Weak::upgrade).collect()
            };
            for listener in listeners {
                listener();
            }
        });
    }

    fn refresh(&self) {
        if let Some(last) = self.device.entries().last().map(|e| e.props.clone()) {
            let mut recent = self.recent.borrow_mut();
            if recent.first() != Some(&last) {
                recent.retain(|p| p.id.is_none() || p.id != last.id);
                recent.insert(0, last);
                recent.truncate(MOST_RECENT);
            }
        }
        self.wait_for_expiry();
        self.changed();
    }

    /// Takes popups down when their time is up.
    fn wait_for_expiry(&self) {
        if let Some(old) = self.expiry.take() {
            old.remove();
        }
        let next = self.device.entries().iter().filter_map(|e| e.expires_at).min();
        let Some(next) = next else { return };
        // looked at again now and then, because GTK's clock stands still while the PC sleeps
        let wait = Duration::from_millis((next - now()).clamp(0, 15_000) as u64);
        let me = self.me.clone();
        let source = glib::timeout_add_local_once(wait, move || {
            let Some(me) = me.upgrade() else { return };
            me.expiry.replace(None);
            me.device.expire();
            me.wait_for_expiry();
        });
        self.expiry.replace(Some(source));
    }

    // Actions

    pub fn rename(&self, name: &str) {
        let name = name.trim();
        if !name.is_empty() {
            self.preferences.change(|p| p.device_name = name.into());
        }
    }

    pub fn popup_count(&self) -> usize {
        self.device.entries().len()
    }

    /// Popups that were sent lately, newest first.
    pub fn recent(&self) -> Vec<Rc<PopupProps>> {
        self.recent.borrow().clone()
    }

    pub fn dismiss_all(&self) {
        self.device.remove_all(RemovalReason::Closed);
    }

    pub fn reset_placements(&self) {
        self.windows.reset_placements();
        self.changed();
    }

    pub fn paused_until(&self) -> Option<glib::DateTime> {
        self.paused_until.borrow().clone()
    }

    pub fn pause_until(&self, end: glib::DateTime) {
        self.dismiss_all();
        self.device.set_paused(true);
        self.paused_until.replace(Some(end.clone()));
        self.changed();
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            // checked each minute so a PC that slept through the end resumes when it wakes
            loop {
                let left = glib::DateTime::now_local().map_or(0, |now| end.difference(&now).as_seconds());
                if left <= 0 {
                    break;
                }
                glib::timeout_future_seconds(left.clamp(1, 60) as u32).await;
                if me.upgrade().is_none_or(|me| me.paused_until.borrow().as_ref() != Some(&end)) {
                    return;
                }
            }
            _ = me.upgrade().inspect(|me| me.end_pause());
        });
    }

    pub fn end_pause(&self) {
        self.paused_until.replace(None);
        self.device.set_paused(false);
        self.changed();
    }

    /// Shows a popup from the menu, even while popups are paused.
    pub fn show_locally(&self, popup: PopupProps) {
        let paused = self.device.is_paused();
        self.device.set_paused(false);
        self.device.show(popup);
        self.device.set_paused(paused);
    }

    pub fn show_test(&self) {
        let popup = r#"{"id": "pipup-test", "title": "PiPup-desktop is working", "message": "Popups from Home Assistant will appear like this.", "duration": 10}"#;
        if let Ok(popup) = PopupProps::from_json(popup.as_bytes()) {
            self.show_locally(popup);
        }
    }
}

fn may_announce() -> bool {
    test_suite().is_none() || std::env::var_os("PIPUP_TEST_ANNOUNCE").is_some()
}

/// Requests arrive on other threads; everything else lives on this one.
async fn answer(me: Weak<AppModel>, mut questions: mpsc::UnboundedReceiver<Question>) {
    while let Some((request, reply)) = questions.recv().await {
        let Some(me) = me.upgrade() else { return };
        // one that takes long, such as a page of apps, must not hold up the others
        glib::spawn_future_local(async move {
            #[cfg(debug_assertions)]
            if let Some(answer) = crate::test_hooks::handle(&request, &me).await {
                let _ = reply.send(answer);
                return;
            }
            let _ = reply.send(me.device.handle(request).await);
        });
    }
}

fn this_pc() -> HostInfo {
    // home-built PCs have placeholders there
    let read = |name: &str| {
        let text = fs::read_to_string(format!("/sys/class/dmi/id/{name}")).ok()?;
        let text = text.trim();
        let lower = text.to_lowercase();
        let is_filler = text.is_empty() || lower.contains("o.e.m.") || lower.starts_with("system ") || lower.starts_with("default string");
        (!is_filler).then(|| text.to_owned())
    };
    let board = || fs::read_to_string("/proc/device-tree/model").ok().map(|t| t.trim_end_matches('\0').trim().to_owned());
    let release = fs::read_to_string("/etc/os-release").or_else(|_| fs::read_to_string("/usr/lib/os-release")).unwrap_or_default();
    let system = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches(['"', '\'']).to_owned());
    HostInfo {
        model: read("product_name").or_else(board).unwrap_or_else(|| "PC".into()),
        manufacturer: read("sys_vendor").unwrap_or_else(|| "Unknown".into()),
        system: system.filter(|s| !s.is_empty()).unwrap_or_else(|| "Linux".into()),
    }
}
