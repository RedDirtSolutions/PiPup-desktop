//! The device as Home Assistant sees it, and its server and webhook.

use futures_util::future::LocalBoxFuture;
use pipup_desktop_core::*;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{runtime::Handle, time::sleep};
use url::Url;

#[derive(Default)]
struct Recorder(RefCell<Vec<String>>);

impl Presenter for Recorder {
    fn show(&self, p: &PopupEntry) {
        self.0.borrow_mut().push(format!("show {}", p.key));
    }
    fn redraw(&self, p: &PopupEntry) {
        self.0.borrow_mut().push(format!("redraw {}", p.key));
    }
    fn refresh(&self, p: &PopupEntry) {
        self.0.borrow_mut().push(format!("refresh {}", p.key));
    }
    fn remove(&self, p: &PopupEntry, reason: RemovalReason) {
        self.0.borrow_mut().push(format!("remove {} {reason:?}", p.key));
    }
}

#[derive(Default)]
struct Settings {
    webhook: RefCell<Option<String>>,
    trusted: RefCell<Vec<String>>,
}

impl DeviceSettings for Settings {
    fn device_id(&self) -> String {
        "id-1".into()
    }
    fn device_name(&self) -> String {
        "Test PC".into()
    }
    fn webhook(&self) -> Option<String> {
        self.webhook.borrow().clone()
    }
    fn set_webhook(&self, url: Option<String>) {
        self.webhook.replace(url);
    }
    fn update_source(&self) -> Option<String> {
        None
    }
    fn set_update_source(&self, _: Option<String>) {}
    fn update_checks(&self) -> bool {
        true
    }
    fn set_update_checks(&self, _: bool) {}
    fn trusted_addresses(&self) -> Vec<String> {
        self.trusted.borrow().clone()
    }
    fn set_trusted_addresses(&self, addresses: Vec<String>) {
        self.trusted.replace(addresses);
    }
    fn only_trusted(&self) -> bool {
        true
    }
}

#[derive(Default, Clone)]
struct Inbox {
    replies: Arc<Mutex<VecDeque<u16>>>,
    posts: Arc<Mutex<Vec<Value>>>,
}

impl Inbox {
    fn pusher(&self) -> Pusher {
        let inbox = self.clone();
        let take: Transport = Arc::new(move |_: Url, body: Vec<u8>| {
            inbox.posts.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
            let status = inbox.replies.lock().unwrap().pop_front().unwrap_or(200);
            Box::pin(async move { Ok(status) })
        });
        Pusher::with_transport(Handle::current(), take, Duration::from_millis(20))
    }

    fn all(&self, key: &str) -> Vec<String> {
        self.posts.lock().unwrap().iter().map(|p| p[key].as_str().unwrap_or("").to_owned()).collect()
    }
}

struct FakeControls {
    allowed: Cell<bool>,
    volume: Cell<SystemVolume>,
    display: Cell<bool>,
    done: RefCell<Vec<String>>,
}

impl Controls for FakeControls {
    fn allows(&self, _: Part) -> bool {
        self.allowed.get()
    }
    fn volume(&self) -> Option<SystemVolume> {
        Some(self.volume.get())
    }
    fn set_volume(&self, level: f64) -> bool {
        let v = self.volume.get();
        if v.adjustable {
            self.volume.set(SystemVolume { level, ..v });
        }
        v.adjustable
    }
    fn set_muted(&self, muted: bool) -> bool {
        self.volume.set(SystemVolume { muted, ..self.volume.get() });
        true
    }
    fn is_display_on(&self) -> bool {
        self.display.get()
    }
    fn set_display(&self, on: bool) -> LocalBoxFuture<'_, bool> {
        self.display.set(on);
        Box::pin(async { true })
    }
    fn installed_apps(&self) -> LocalBoxFuture<'_, Vec<InstalledApp>> {
        Box::pin(async { vec![InstalledApp { id: "com.x".into(), name: "X".into() }] })
    }
    fn open(&self, app: Option<String>, link: Option<Url>) -> LocalBoxFuture<'_, Result<(), String>> {
        let link = link.map(|l| l.to_string());
        self.done.borrow_mut().push(format!("{} {}", app.as_deref().unwrap_or("-"), link.as_deref().unwrap_or("-")));
        Box::pin(async { Ok(()) })
    }
    fn send(&self, command: PlaybackCommand) -> LocalBoxFuture<'_, bool> {
        self.done.borrow_mut().push(format!("{command:?}"));
        Box::pin(async { true })
    }
}

struct Bench {
    device: Device,
    settings: Rc<Settings>,
    recorder: Rc<Recorder>,
    controls: Rc<FakeControls>,
    inbox: Inbox,
}

impl Bench {
    fn new() -> Self {
        let (settings, recorder, inbox) = (Rc::new(Settings::default()), Rc::new(Recorder::default()), Inbox::default());
        let controls = Rc::new(FakeControls {
            allowed: Cell::new(true),
            volume: Cell::new(SystemVolume { level: 0.5, muted: false, adjustable: true }),
            display: Cell::new(true),
            done: RefCell::default(),
        });
        let host = HostInfo { model: "Model".into(), manufacturer: "Maker".into(), system: "Linux 1".into() };
        let device = Device::new(settings.clone(), host, "0.1.0", inbox.pusher(), |d| {
            Box::pin(async move { d.first().map(|b| (u32::from(*b) * 1000, 1000)) })
        });
        device.set_presenter(recorder.clone());
        device.set_controls(controls.clone());
        Self { device, settings, recorder, controls, inbox }
    }

    async fn send(&self, path: &str, query: &str, json: Option<&str>, from: &str) -> Reply {
        let query = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        let body = json.unwrap_or("").to_owned().into();
        self.device
            .handle(Request { method: "POST".into(), path: path.into(), query, body, remote_address: from.into(), headers: HashMap::new() })
            .await
    }

    async fn notify(&self, json: &str) -> u16 {
        self.send("/notify", "", Some(json), "192.168.1.90").await.status
    }

    async fn ask(&self, path: &str, query: &str) -> (u16, Value) {
        let r = self.send(path, query, None, "192.168.1.90").await;
        (r.status, serde_json::from_slice(&r.body).unwrap_or_default())
    }

    fn keys(&self) -> Vec<String> {
        self.device.entries().into_iter().map(|e| e.key).collect()
    }
}

async fn eventually(condition: impl Fn() -> bool) -> bool {
    for _ in 0..300 {
        if condition() {
            return true;
        }
        sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn updates_in_place_redraws_and_replaces() {
    let b = Bench::new();
    for json in [
        r#"{"id":"a","title":"1"}"#,
        r#"{"id":"b"}"#,
        r#"{"id":"a","title":"1","duration":60}"#,
        r#"{"id":"a","title":"2"}"#,
        r#"{"id":"a","title":"3","bringToFront":true}"#,
        r#"{"title":"x"}"#,
        r#"{"title":"x"}"#,
    ] {
        assert_eq!(b.notify(json).await, 200);
    }
    let calls = b.recorder.0.borrow().join(", ");
    assert_eq!(calls, "show a, show b, refresh a, redraw a, remove a Cancelled, show a, show , redraw ");
    assert_eq!(b.keys(), ["b", "a", ""]);
}

#[tokio::test]
async fn popup_expires_and_a_resend_extends_it() {
    let b = Bench::new();
    b.notify(r#"{"id":"a","duration":1}"#).await;
    b.notify(r#"{"id":"stays","duration":0}"#).await;
    sleep(Duration::from_millis(600)).await;
    b.notify(r#"{"id":"a","duration":1}"#).await;
    sleep(Duration::from_millis(700)).await;
    let next = b.device.expire().unwrap() - now();
    assert!((1..=300).contains(&next), "{next}");
    assert_eq!(b.keys(), ["a", "stays"]);
    sleep(Duration::from_millis(400)).await;
    assert_eq!(b.device.expire(), None);
    assert_eq!(b.recorder.0.borrow().last().unwrap(), "remove a Expired");
    assert_eq!(b.keys(), ["stays"]);
}

#[tokio::test]
async fn cancel_by_id_without_id_and_all() {
    let b = Bench::new();
    for id in ["\"a\"", "\"b\"", "null"] {
        b.notify(&format!(r#"{{"id":{id},"duration":0}}"#)).await;
    }
    assert_eq!(b.ask("/cancel", "id=nope").await.0, 200);
    assert_eq!(b.keys().len(), 3);
    b.ask("/cancel", "").await;
    assert_eq!(b.keys(), ["a", "b"]);
    b.ask("/cancel", "all=true").await;
    assert!(b.keys().is_empty());
}

#[tokio::test]
async fn pairing_pushes_state_in_order() {
    let b = Bench::new();
    assert_eq!(b.ask("/settings", "webhook=http://ha:8123/api/webhook/x").await.0, 200);
    b.notify(r#"{"id":"a"}"#).await;
    b.notify(r#"{"id":"a","title":"new"}"#).await;
    b.ask("/cancel", "id=a").await;
    assert!(eventually(|| b.device.state()["push"]["lastEvent"] == "popup_removed").await);
    assert_eq!(b.inbox.all("event"), ["settings", "popup_shown", "popup_replaced", "popup_removed"]);
    let last = b.inbox.posts.lock().unwrap().last().unwrap().clone();
    assert_eq!((&last["app"], &last["reason"], &last["removedId"]), (&"PiPup".into(), &"cancelled".into(), &"a".into()));
    assert_eq!((&last["visible"], &last["version"]), (&false.into(), &"1.5.0+linux.0.1.0".into()));
}

#[tokio::test]
async fn only_the_paired_address_may_talk_to_a_paired_pc() {
    let b = Bench::new();
    let notify = async |from| b.send("/notify", "", Some("{}"), from).await.status;
    assert_eq!(notify("192.168.1.7").await, 200);
    b.ask("/settings", "webhook=http://ha:8123/x").await;
    assert_eq!(notify("192.168.1.7").await, 403);
    assert_eq!(b.device.blocked_address().as_deref(), Some("192.168.1.7"));
    assert_eq!((notify("192.168.1.90").await, notify("127.0.0.1").await), (200, 200));
    b.device.trust("192.168.1.7");
    assert_eq!(notify("192.168.1.7").await, 200);
    b.ask("/settings", "webhook=").await;
    assert!(b.settings.trusted.borrow().is_empty() && !b.device.is_paired());
}

#[tokio::test]
async fn web_pages_are_refused() {
    let b = Bench::new();
    let headers = [("origin".to_owned(), "http://evil.example".to_owned())].into();
    let request = Request { method: "POST".into(), path: "/notify".into(), headers, body: "{}".into(), ..Request::default() };
    assert_eq!(b.device.handle(request).await.status, 403);
    assert!(b.keys().is_empty());
}

#[tokio::test]
async fn settings_never_reveal_the_webhook() {
    let b = Bench::new();
    assert_eq!(b.ask("/settings", "webhook=ftp://x").await.0, 400);
    let (_, reply) = b.ask("/settings", "webhook=http://ha/secret").await;
    assert_eq!(reply["webhook"], true);
    assert!(!format!("{reply}{:?}", b.device.state()).contains("secret"));
}

#[tokio::test]
async fn button_reports_once_and_closes() {
    let b = Bench::new();
    b.notify(r#"{"id":"a","callback":"http://ha/cb?token=1","buttons":[{"id":"y","label":"Yes"},{"id":"n","label":"No","keepOpen":true}]}"#).await;
    let buttons = b.device.entries()[0].props.buttons.clone();
    b.device.press(&buttons[1], "a");
    assert_eq!(b.keys(), ["a"]);
    b.device.press(&buttons[0], "a");
    assert!(b.keys().is_empty());
    b.device.press(&buttons[0], "a");
    assert_eq!(b.recorder.0.borrow().last().unwrap(), "remove a Button");
    assert!(eventually(|| b.inbox.all("button").len() == 2).await);
    let mut pressed = b.inbox.all("button");
    pressed.sort();
    assert_eq!(pressed, ["n", "y"]);
}

#[tokio::test]
async fn paused_popups_are_accepted_but_not_drawn() {
    let b = Bench::new();
    b.device.set_paused(true);
    assert_eq!(b.notify(r#"{"id":"a"}"#).await, 200);
    assert!(b.recorder.0.borrow().is_empty());
    assert_eq!(b.device.state()["lastPopup"]["id"], "a");
}

#[tokio::test]
async fn pictures_are_measured_before_they_are_shown() {
    let b = Bench::new();
    for (thousands, status) in [(1, 200), (70, 400), (0, 400)] {
        let body = [b"--B\r\nContent-Disposition: form-data; name=\"image\"; filename=\"s\"\r\n\r\n".as_slice(), &[thousands], b"\r\n--B--"].concat();
        let headers = [("content-type".to_owned(), "multipart/form-data; boundary=B".to_owned())].into();
        let request = Request { method: "POST".into(), path: "/notify".into(), headers, body: body.into(), ..Request::default() };
        assert_eq!(b.device.handle(request).await.status, status, "{thousands}");
    }
}

#[tokio::test]
async fn volume() {
    let b = Bench::new();
    assert_eq!(b.ask("/volume", "level=30").await.1["level"], 30);
    assert_eq!(b.ask("/volume", "step=up").await.1["level"], 32);
    assert_eq!(b.ask("/volume", "mute=toggle").await.1["muted"], true);
    for bad in ["", "level=101", "level=nan", "step=sideways", "level=1&mute=on"] {
        assert_eq!(b.ask("/volume", bad).await.0, 400, "{bad}");
    }
    b.controls.volume.set(SystemVolume { adjustable: false, ..b.controls.volume.get() });
    assert_eq!(b.ask("/volume", "level=30").await.0, 501);
    assert_eq!(b.device.state()["volume"]["fixed"], true);
}

#[tokio::test]
async fn display_apps_and_keys() {
    let b = Bench::new();
    assert_eq!(b.ask("/power", "state=off").await.1["reached"], true);
    assert_eq!(b.ask("/launch", "package=com.x&uri=https://a.b/c").await.1["woke"], true);
    for bad in [
        "uri=FILE:///usr/bin/x",
        "uri=/usr/bin/x",
        "uri=smb://server/x.desktop",
        r"uri=C:\Windows\x.exe",
        r"uri=\\server\x.exe",
        "uri=javascript:1",
        "uri=nolink",
        "",
    ] {
        assert_eq!(b.ask("/launch", bad).await.0, 400, "{bad}");
    }
    assert_eq!(b.ask("/key", "key=pause").await.0, 200);
    assert_eq!(b.ask("/key", "key=home").await.0, 400);
    assert_eq!(*b.controls.done.borrow(), ["com.x https://a.b/c", "Pause"]);
}

#[tokio::test]
async fn nothing_without_permission() {
    let b = Bench::new();
    b.controls.allowed.set(false);
    for path in ["/volume", "/power", "/apps", "/launch", "/key"] {
        assert_eq!(b.ask(path, "state=off&level=0&package=x&key=play").await.0, 501, "{path}");
    }
    let state = b.device.state();
    assert!(["power", "control", "volume"].iter().all(|k| !state.contains_key(*k)));
    assert!(b.controls.display.get() && b.controls.volume.get().level == 0.5 && b.controls.done.borrow().is_empty());
}

#[tokio::test]
async fn retries_server_errors_once_but_not_refusals() {
    for (status, expected) in [(500, 2), (404, 1), (200, 1)] {
        let inbox = Inbox::default();
        inbox.replies.lock().unwrap().extend([status; 3]);
        inbox.pusher().push("http://ha/x".parse().unwrap(), "e", b"{}".to_vec());
        sleep(Duration::from_millis(300)).await;
        assert_eq!(inbox.posts.lock().unwrap().len(), expected, "{status}");
    }
}

#[tokio::test]
async fn serves_over_a_real_socket_and_falls_back_when_the_port_is_taken() {
    let echo = |r: Request| -> futures_util::future::BoxFuture<'static, Reply> {
        let mut query: Vec<_> = r.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        query.sort();
        let text = format!("{} {} {} {}", r.remote_address, r.body.len(), r.path, query.join(","));
        Box::pin(async move { Reply::text(200, &text) })
    };
    let a = HttpServer::start(47979, true, echo).await.unwrap();
    let b = HttpServer::start(47979, true, echo).await.unwrap();
    assert!(a.port() != b.port() && b.port() != 0);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = |path: &str| format!("http://127.0.0.1:{}{path}", b.port());
    for _ in 0..3 {
        let reply = client.post(url("/cancel?id=front%20door&x=a+b&hook=http%3A%2F%2Fha%2Fx")).body(vec![0; 200_000]).send().await.unwrap();
        assert_eq!(reply.text().await.unwrap(), "127.0.0.1 200000 /cancel hook=http://ha/x,id=front door,x=a b");
    }
    assert_eq!(client.post(url("/notify")).body(vec![0; 300_000]).send().await.unwrap().status(), 413);
    let form = reqwest::multipart::Form::new().part("image", reqwest::multipart::Part::bytes(vec![0; 300_000]).file_name("s.jpg"));
    assert_eq!(client.post(url("/notify")).multipart(form).send().await.unwrap().status(), 200);
}
