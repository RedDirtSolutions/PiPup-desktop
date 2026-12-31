use crate::{
    controls::{self, Controls},
    fields::switch,
    http::{MultipartForm, Reply, Request},
    now,
    props::{Button, PopupProps, ProtocolError},
    pusher::Pusher,
    store::{Notified, PopupEntry, PopupStore, RemovalReason},
    web_url,
};
use futures_util::future::LocalBoxFuture;
use serde_json::{Map, Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

/// What the app has to tell the device about the PC it runs on.
#[derive(Debug, Clone)]
pub struct HostInfo {
    pub model: String,
    pub manufacturer: String,
    /// Such as "Ubuntu 26.04.1 LTS".
    pub system: String,
}

/// Settings that survive a restart.
pub trait DeviceSettings {
    fn device_id(&self) -> String;
    fn device_name(&self) -> String;
    fn webhook(&self) -> Option<String>;
    fn set_webhook(&self, url: Option<String>);
    fn update_source(&self) -> Option<String>;
    fn set_update_source(&self, source: Option<String>);
    fn update_checks(&self) -> bool;
    fn set_update_checks(&self, on: bool);
    /// Addresses that may talk to this PC once it is paired.
    fn trusted_addresses(&self) -> Vec<String>;
    fn set_trusted_addresses(&self, addresses: Vec<String>);
    fn only_trusted(&self) -> bool;
}

/// Draws popups. The app implements this with windows; tests with a recorder.
pub trait Presenter {
    /// Open a window for a popup that was not on screen.
    fn show(&self, popup: &PopupEntry);
    /// Draw new content in the popup's existing window, at rest.
    fn redraw(&self, popup: &PopupEntry);
    /// Same content was sent again: only timers, clock and callback changed.
    fn refresh(&self, popup: &PopupEntry);
    fn remove(&self, popup: &PopupEntry, reason: RemovalReason);
}

/// Size of an uploaded picture without unpacking it; None when it is not one.
type Measure = dyn Fn(Arc<[u8]>) -> LocalBoxFuture<'static, Option<(u32, u32)>>;

/// The PiPup device: answers Home Assistant's requests and reports state changes. Lives on one thread.
pub struct Device {
    settings: Rc<dyn DeviceSettings>,
    host: HostInfo,
    version: String,
    pusher: Pusher,
    measure_picture: Box<Measure>,
    started_at: i64,
    store: RefCell<PopupStore>,
    presenter: RefCell<Option<Rc<dyn Presenter>>>,
    controls: RefCell<Option<Rc<dyn Controls>>>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
    status: RefCell<Status>,
    screen_on: Cell<bool>,
    dreaming: Cell<bool>,
}

#[derive(Default)]
struct Status {
    integration_version: Option<String>,
    last_contact: Option<Instant>,
    blocked_address: Option<String>,
    /// How the newest popup's stream is doing.
    first_frame_ms: Option<i64>,
    media_problem: Option<String>,
}

impl Device {
    /// The PiPup app version whose API this implements. The integration compares the x.y.z core to decide which features
    /// it may use; from 1.5.1 it also expects the TV app's own update source.
    pub const COMPATIBLE_VERSION: &str = "1.5.0";

    pub fn new(
        settings: Rc<dyn DeviceSettings>,
        host: HostInfo,
        app_version: &str,
        pusher: Pusher,
        measure_picture: impl Fn(Arc<[u8]>) -> LocalBoxFuture<'static, Option<(u32, u32)>> + 'static,
    ) -> Self {
        Self {
            settings,
            host,
            version: format!("{}+linux.{app_version}", Self::COMPATIBLE_VERSION),
            pusher,
            measure_picture: Box::new(measure_picture),
            started_at: now(),
            store: RefCell::default(),
            presenter: RefCell::default(),
            controls: RefCell::default(),
            on_change: RefCell::default(),
            status: RefCell::default(),
            screen_on: Cell::new(true),
            dreaming: Cell::new(false),
        }
    }

    pub fn set_presenter(&self, presenter: Rc<dyn Presenter>) {
        self.presenter.replace(Some(presenter));
    }

    pub fn set_controls(&self, controls: Rc<dyn Controls>) {
        self.controls.replace(Some(controls));
    }

    /// Called when a popup, the pairing or anything Home Assistant told us changes.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.on_change.replace(Some(Rc::new(f)));
    }

    pub(crate) fn controls(&self) -> Option<Rc<dyn Controls>> {
        self.controls.borrow().clone()
    }

    fn changed(&self) {
        let f = self.on_change.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    /// Never called while the store is borrowed: a window may well ask for something in return.
    fn present(&self, f: impl FnOnce(&dyn Presenter)) {
        let presenter = self.presenter.borrow().clone();
        if let Some(p) = presenter {
            f(&*p);
        }
    }

    pub fn is_paired(&self) -> bool {
        self.settings.webhook().is_some()
    }

    pub fn integration_version(&self) -> Option<String> {
        self.status.borrow().integration_version.clone()
    }

    pub fn last_contact(&self) -> Option<Instant> {
        self.status.borrow().last_contact
    }

    /// Latest address that was refused, so the app can offer to allow it.
    pub fn blocked_address(&self) -> Option<String> {
        self.status.borrow().blocked_address.clone()
    }

    pub fn set_screen(&self, on: bool, dreaming: bool) {
        self.dreaming.set(dreaming);
        if self.screen_on.replace(on) != on {
            self.push(if on { "screen_on" } else { "screen_off" }, json!({}));
        }
    }

    pub fn announce_start(&self) {
        self.push("started", json!({}));
    }

    // Popups

    pub fn entries(&self) -> Vec<PopupEntry> {
        self.store.borrow().entries().to_vec()
    }

    pub fn is_paused(&self) -> bool {
        self.store.borrow().paused
    }

    pub fn set_paused(&self, paused: bool) {
        self.store.borrow_mut().paused = paused;
        self.changed();
    }

    pub fn show(&self, props: PopupProps) {
        {
            let mut status = self.status.borrow_mut();
            status.first_frame_ms = None;
            status.media_problem = None;
        }
        let notified = self.store.borrow_mut().notify(props, now());
        let (entry, event) = match notified {
            Notified::Paused => return,
            Notified::Refreshed(entry) => return self.present(|p| p.refresh(&entry)),
            Notified::Redrawn(entry) => {
                self.present(|p| p.redraw(&entry));
                (entry, "popup_replaced")
            }
            Notified::Shown { entry, replaced } => {
                self.present(|p| {
                    if let Some(old) = &replaced {
                        p.remove(old, RemovalReason::Cancelled);
                    }
                    p.show(&entry);
                });
                (entry, if replaced.is_some() { "popup_replaced" } else { "popup_shown" })
            }
        };
        let id = &entry.props.id;
        self.push(event, if event == "popup_shown" { json!({"shownId": id}) } else { json!({"shownId": id, "replacedId": id}) });
        self.changed();
    }

    /// False when there was no such popup.
    pub fn remove(&self, key: &str, reason: RemovalReason) -> bool {
        let Some(entry) = self.store.borrow_mut().remove(key) else { return false };
        self.present(|p| p.remove(&entry, reason));
        let reason = match reason {
            RemovalReason::Expired => "expired",
            RemovalReason::Cancelled => "cancelled",
            RemovalReason::Button => "button",
            // the TV app's name for "closed by the person watching"
            RemovalReason::Closed => "back",
        };
        self.push("popup_removed", json!({"removedId": entry.props.id, "reason": reason}));
        self.changed();
        true
    }

    pub fn remove_all(&self, reason: RemovalReason) {
        for entry in self.entries() {
            self.remove(&entry.key, reason);
        }
    }

    /// Takes down what has been up long enough. Returns the time of the next one, on [`now`]'s clock.
    pub fn expire(&self) -> Option<i64> {
        let now = now();
        for entry in self.entries() {
            if entry.expires_at.is_some_and(|at| at <= now) {
                self.remove(&entry.key, RemovalReason::Expired);
            }
        }
        self.store.borrow().next_expiry()
    }

    /// A button press: tell Home Assistant, then close the popup unless it stays open.
    pub fn press(&self, button: &Button, key: &str) {
        let Some(props) = self.entries().into_iter().find(|e| e.key == key).map(|e| e.props) else { return };
        if let Some(url) = web_url(props.callback.as_deref()) {
            let (device, name) = (self.settings.device_id(), self.settings.device_name());
            let body = json!({"popup": props.id, "button": button.id, "label": button.label, "device": device, "name": name});
            self.pusher.send_once(url, body.to_string().into_bytes());
        }
        if !button.keep_open.unwrap_or(props.buttons_keep_open) {
            self.remove(key, RemovalReason::Button);
        }
    }

    pub fn note_media(&self, key: &str, first_frame_ms: Option<i64>, problem: Option<String>) {
        // only the newest popup is described in lastPopup
        if self.store.borrow().last().is_none_or(|(p, _)| p.id.as_deref().unwrap_or("") != key) {
            return;
        }
        let mut status = self.status.borrow_mut();
        status.first_frame_ms = first_frame_ms.or(status.first_frame_ms);
        status.media_problem = problem;
    }

    // Pairing

    pub fn trust(&self, address: &str) {
        self.add_trusted(address);
        self.status.borrow_mut().blocked_address = None;
        self.changed();
    }

    fn add_trusted(&self, address: &str) {
        let mut all = self.settings.trusted_addresses();
        if !all.iter().any(|a| a == address) {
            all.push(address.into());
            self.settings.set_trusted_addresses(all);
        }
    }

    pub fn forget_pairing(&self) {
        self.settings.set_webhook(None);
        self.settings.set_trusted_addresses(vec![]);
        {
            let mut status = self.status.borrow_mut();
            status.integration_version = None;
            status.last_contact = None;
            status.blocked_address = None;
        }
        self.changed();
    }

    // Requests

    pub async fn handle(&self, request: Request) -> Reply {
        // browsers put Origin on anything a page may change; controllers never send it
        if request.header("origin").is_some() {
            return Reply::text(403, "requests from a web page are not accepted");
        }
        if !self.is_allowed(&request.remote_address) {
            let new = Some(request.remote_address);
            if self.status.borrow().blocked_address != new {
                self.status.borrow_mut().blocked_address = new;
                self.changed();
            }
            return Reply::text(403, "this PC only accepts requests from its paired Home Assistant");
        }
        if let Some(version) = request.header("x-ha-pipup-version") {
            let version = Some(version.chars().take(40).collect::<String>());
            let first = {
                let mut status = self.status.borrow_mut();
                status.last_contact = Some(Instant::now());
                std::mem::replace(&mut status.integration_version, version.clone()) != version
            };
            if first {
                self.changed();
            }
        }
        if let Some(reply) = self.control(&request).await {
            return reply;
        }
        match (request.method.as_str(), request.path.as_str()) {
            ("GET" | "POST", "/state") => Reply::json(200, &self.state().into()),
            ("GET", "/settings") => self.settings_reply(),
            ("POST", "/settings") => self.change_settings(&request),
            ("POST", "/notify") => match self.notify(&request).await {
                Ok(()) if self.is_paused() => Reply::text(200, "accepted; popups are paused on this PC"),
                Ok(()) => Reply::text(200, "ok"),
                Err(e) => Reply::invalid(&e.0),
            },
            ("POST", "/cancel") => {
                if request.query("all").and_then(switch) == Some(true) {
                    self.remove_all(RemovalReason::Cancelled);
                    return Reply::text(200, "");
                }
                let found = self.remove(request.query("id").unwrap_or(""), RemovalReason::Cancelled);
                Reply::text(200, if found { "" } else { "no such popup" })
            }
            ("POST", "/update") => Reply::text(501, "the Linux app is not updated through Home Assistant"),
            ("POST", "/permissions/fix") => Reply::json(501, &json!({"ok": false, "reason": "Linux needs no such permissions"})),
            (_, "/click" | "/media" | "/media/art" | "/media/seek" | "/screen.jpg") => {
                Reply::json(501, &json!({"ok": false, "message": "not supported by PiPup-desktop on this PC"}))
            }
            _ => Reply::invalid(&format!("unknown uri: {}", request.path)),
        }
    }

    fn is_allowed(&self, address: &str) -> bool {
        let trusted = self.settings.trusted_addresses();
        !self.settings.only_trusted()
            || !self.is_paired()
            || trusted.is_empty()
            || matches!(address, "127.0.0.1" | "::1")
            || trusted.iter().any(|a| a == address)
    }

    async fn notify(&self, request: &Request) -> Result<(), ProtocolError> {
        let kind = request.header("content-type").unwrap_or("application/json");
        let is = |name: &str| kind.get(..name.len()).is_some_and(|k| k.eq_ignore_ascii_case(name));
        let popup = if is("application/json") {
            PopupProps::from_json(&request.body)?
        } else if is("multipart/form-data") {
            let form = MultipartForm::parse(&request.body, kind)?;
            let image = form.files.get("image").cloned();
            if let Some(data) = &image {
                self.check_picture(data.clone()).await?;
            }
            PopupProps::from_form(&form.fields, image)?
        } else {
            return Err(ProtocolError("invalid content-type".into()));
        };
        self.show(popup);
        Ok(())
    }

    /// Home Assistant should hear about a broken snapshot, and a few bytes can claim to be a picture that fills all memory.
    async fn check_picture(&self, data: Arc<[u8]>) -> Result<(), ProtocolError> {
        match (self.measure_picture)(data).await {
            None | Some((0, _) | (_, 0)) => Err(ProtocolError("could not decode the uploaded image".into())),
            Some((w, h)) if u64::from(w) * u64::from(h) > 64_000_000 || w.max(h) > 32_767 => Err(ProtocolError(format!("image too large ({w}x{h})"))),
            _ => Ok(()),
        }
    }

    fn change_settings(&self, request: &Request) -> Reply {
        let checks = request.query("updateChecks").map(switch);
        if checks == Some(None) {
            return Reply::invalid("updateChecks must be true or false");
        }
        let (webhook, source) = (request.query("webhook"), request.query("updateSource"));
        if webhook.is_some_and(|w| !w.is_empty() && web_url(Some(w)).is_none()) {
            return Reply::invalid("webhook must be an http(s) URL or empty");
        }
        if source.is_some_and(|s| !s.is_empty() && !s.starts_with("github:") && web_url(Some(s)).is_none()) {
            return Reply::invalid("updateSource must be github:<owner>/<repo> or an http(s) URL");
        }
        let given = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        if let Some(on) = checks.flatten() {
            self.settings.set_update_checks(on);
        }
        if let Some(source) = source {
            self.settings.set_update_source(given(source));
        }
        if let Some(webhook) = webhook {
            self.settings.set_webhook(given(webhook));
            if webhook.is_empty() {
                self.settings.set_trusted_addresses(vec![]);
            } else {
                self.add_trusted(&request.remote_address);
            }
            self.changed();
            self.push("settings", json!({}));
        }
        self.settings_reply()
    }

    fn settings_reply(&self) -> Reply {
        // the webhook's address is Home Assistant's secret, so only say whether there is one
        let (checks, source) = (self.settings.update_checks(), self.settings.update_source());
        Reply::json(200, &json!({"updateChecks": checks, "updateSource": source, "webhook": self.is_paired()}))
    }

    // State

    /// The `/state` document. `permissions` is left out on purpose: its presence makes the integration create entities
    /// this PC cannot back.
    pub fn state(&self) -> Map<String, Value> {
        let now = now();
        let store = self.store.borrow();
        let status = self.status.borrow();
        let summary = |e: &PopupEntry| {
            let p = &e.props;
            json!({"id": p.id, "duration": p.duration, "indefinite": p.indefinite(), "elapsed": (now - e.shown_at) / 1000})
        };
        let popups: Vec<_> = store
            .entries()
            .iter()
            .map(|e| {
                let mut popup = summary(e);
                popup["position"] = e.props.position.name().into();
                popup["media"] = e.props.media.as_ref().map(|m| m.type_name()).into();
                popup
            })
            .collect();
        let push = self.pusher.last();
        let mut state = Map::new();
        let mut set = |key: &str, value: Value| _ = state.insert(key.into(), value);
        // the integration only accepts a device that says exactly this
        set("app", "PiPup".into());
        set("version", self.version.clone().into());
        set("id", self.settings.device_id().into());
        set("name", self.settings.device_name().into());
        set("visible", (!store.entries().is_empty()).into());
        set("screenOn", self.screen_on.get().into());
        set("dreaming", self.dreaming.get().into());
        set("popupsShown", store.shown_count().into());
        set("uptime", ((now - self.started_at) / 1000).into());
        set("device", json!({"model": self.host.model, "manufacturer": self.host.manufacturer, "linux": self.host.system}));
        set("popups", popups.into());
        let (checks, source) = (self.settings.update_checks(), self.settings.update_source());
        set("update", json!({"checksEnabled": checks, "source": source, "available": false, "installing": false}));
        set("haPipup", json!({"connected": status.integration_version}));
        set(
            "push",
            json!({
                "supported": true, "webhook": self.is_paired(), "lastEvent": push.as_ref().map(|p| p.event),
                "lastStatus": push.as_ref().and_then(|p| p.status), "lastError": push.as_ref().and_then(|p| p.error.clone()),
                "lastSecondsAgo": push.as_ref().map(|p| p.at.elapsed().as_secs()),
            }),
        );
        if let Some(newest) = store.entries().last() {
            set("popup", summary(newest));
        }
        if let Some((p, at)) = store.last() {
            let given = |text: &Option<String>| text.as_ref().is_some_and(|t| !t.is_empty());
            set(
                "lastPopup",
                json!({
                    "id": p.id, "position": p.position.name(), "duration": p.duration, "indefinite": p.indefinite(),
                    "muted": p.media.as_ref().and_then(|m| m.muted()), "media": p.media.as_ref().map(|m| json!({"type": m.type_name()})),
                    "firstFrameMs": status.first_frame_ms, "mediaError": status.media_problem,
                    "tts": given(&p.tts), "sound": given(&p.sound), "buttons": p.buttons.len(), "secondsAgo": at.elapsed().as_secs(),
                }),
            );
        }
        drop((store, status));
        if let Some(c) = self.controls() {
            controls::add_to_state(&*c, &mut state);
        }
        state
    }

    fn push(&self, event: &'static str, extra: Value) {
        let Some(url) = web_url(self.settings.webhook().as_deref()) else { return };
        let mut body = self.state();
        body.insert("event".into(), event.into());
        if let Value::Object(extra) = extra {
            body.extend(extra);
        }
        self.pusher.push(url, event, Value::Object(body).to_string().into_bytes());
    }
}
