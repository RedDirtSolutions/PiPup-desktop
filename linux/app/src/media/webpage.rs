//! Any web address. The integration also sends the MJPEG stream of a camera entity as one, and those are drawn here
//! without a browser.

use super::{Backoff, Engine, Event, Events, mjpeg::Parts};
use crate::{
    pictures::Picture,
    preferences, surroundings,
    web::{self, Address, RUNTIME},
    web_engine,
};
use bytes::Bytes;
use gtk::{gdk, gio, glib, prelude::*};
use pipup_desktop_core::Stream;
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};
use tokio::{sync::watch, task::AbortHandle};
use webkit6::prelude::*;

pub struct WebStream(Rc<Inner>);

struct Inner {
    me: Weak<Self>,
    address: Option<Address>,
    transparent: bool,
    place: gtk::Box,
    events: Events,
    muted: Cell<bool>,
    stopped: Cell<bool>,
    backoff: Backoff,
    reading: RefCell<Option<AbortHandle>>,
    page: RefCell<Option<webkit6::WebView>>,
    has_video: Cell<bool>,
    tried_login: Cell<bool>,
    crashes: Cell<u32>,
    settling: Cell<u32>,
}

/// What was behind the address.
enum Found {
    /// The newest picture; the older ones are skipped when drawing cannot keep up.
    Pictures(watch::Receiver<Bytes>),
    Picture(Bytes),
    Page,
    /// The flag is false when trying again is no use.
    Problem(String, bool),
}

impl WebStream {
    pub fn new(stream: &Stream, muted: bool, events: Events) -> Self {
        let place = gtk::Box::new(gtk::Orientation::Vertical, 0);
        Self(Rc::new_cyclic(|me| Inner {
            me: me.clone(),
            address: Address::web(&stream.uri),
            transparent: stream.transparent,
            place,
            events,
            muted: Cell::new(muted),
            stopped: Cell::default(),
            backoff: Backoff::default(),
            reading: RefCell::default(),
            page: RefCell::default(),
            has_video: Cell::default(),
            tried_login: Cell::default(),
            crashes: Cell::default(),
            settling: Cell::default(),
        }))
    }
}

impl Engine for WebStream {
    fn widget(&self) -> gtk::Widget {
        self.0.place.clone().upcast()
    }

    fn start(&self) {
        let me = self.0.clone();
        glib::spawn_future_local(async move { me.run().await });
    }

    fn stop(&self) {
        let me = &self.0;
        me.stopped.set(true);
        me.settling.set(me.settling.get() + 1);
        if let Some(reading) = me.reading.take() {
            reading.abort();
        }
        if let Some(page) = me.page.take() {
            page.stop_loading();
            page.terminate_web_process();
            me.place.remove(&page);
        }
    }

    fn set_muted(&self, muted: bool) {
        self.0.muted.set(muted);
        if let Some(page) = &*self.0.page.borrow() {
            page.set_is_muted(muted);
        }
    }
}

impl Inner {
    fn tell(&self, event: Event) {
        if !self.stopped.get() {
            (self.events)(event);
        }
    }

    async fn run(&self) {
        let Some(address) = &self.address else { return self.tell(Event::Failed("not a web address".into())) };
        while !self.stopped.get() {
            let mut again = true;
            match self.look(address).await {
                _ if self.stopped.get() => return,
                Found::Page => return self.open_page(address),
                Found::Picture(data) => match Picture::decode(data).await {
                    Some(picture) => return self.draw(&picture.texture),
                    None => self.tell(Event::Failed("the picture could not be read".into())),
                },
                Found::Pictures(pictures) => {
                    self.play(pictures).await;
                    self.tell(Event::Failed("the camera picture stopped".into()));
                }
                Found::Problem(problem, worth_it) => {
                    again = worth_it;
                    self.tell(Event::Failed(problem));
                }
            }
            if !again {
                return;
            }
            glib::timeout_future(self.backoff.next()).await;
        }
    }

    async fn look(&self, address: &Address) -> Found {
        let request = address.request(reqwest::Method::GET);
        let task = RUNTIME.spawn(async move {
            let mut reply = match tokio::time::timeout(Duration::from_secs(15), request.send()).await {
                Ok(Ok(reply)) => reply,
                Ok(Err(e)) => return Found::Problem(web::words(&e), true),
                Err(_) => return Found::Problem("no answer".into(), true),
            };
            let status = reply.status();
            let kind = reply.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Found::Problem("the login was refused".into(), false);
            }
            if !status.is_success() {
                return Found::Problem(format!("HTTP {}", status.as_u16()), true);
            }
            let Some(mut parts) = Parts::of(&kind) else {
                if !kind.starts_with("image/") || kind.starts_with("image/svg") {
                    return Found::Page;
                }
                return match reply.bytes().await {
                    Ok(data) => Found::Picture(data),
                    Err(e) => Found::Problem(web::words(&e), true),
                };
            };
            let (newest, pictures) = watch::channel(Bytes::new());
            tokio::spawn(async move {
                // a camera that says nothing for this long is gone
                while let Ok(Ok(Some(data))) = tokio::time::timeout(Duration::from_secs(20), reply.chunk()).await {
                    let Some(picture) = parts.push(&data).map(|mut p| p.pop()) else { return };
                    if picture.is_some_and(|p| newest.send(p).is_err()) {
                        return;
                    }
                    if newest.is_closed() {
                        return;
                    }
                }
            });
            Found::Pictures(pictures)
        });
        self.reading.replace(Some(task.abort_handle()));
        task.await.unwrap_or(Found::Problem("closed".into(), false))
    }

    /// Until the camera stops or the popup closes. Dropping the receiver closes the connection.
    async fn play(&self, mut pictures: watch::Receiver<Bytes>) {
        loop {
            let news = glib::future_with_timeout(Duration::from_millis(500), pictures.changed()).await;
            match news {
                _ if self.stopped.get() => return,
                Ok(Err(_)) => return,
                Err(_) => continue,
                Ok(Ok(())) => {}
            }
            let data = pictures.borrow_and_update().clone();
            let texture = gio::spawn_blocking(move || gdk::Texture::from_bytes(&glib::Bytes::from_owned(data)).ok()).await;
            if let Ok(Some(texture)) = texture
                && !self.stopped.get()
            {
                self.backoff.reset();
                self.draw(&texture);
            }
        }
    }

    fn draw(&self, texture: &gdk::Texture) {
        if let Some(picture) = self.place.first_child().and_downcast::<gtk::Picture>() {
            return picture.set_paintable(Some(texture));
        }
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).hexpand(true).vexpand(true).can_target(false).build();
        picture.set_paintable(Some(texture));
        self.place.append(&picture);
        self.tell(Event::Playing(None));
    }

    /// A web view. Its content never gets the keyboard, a camera or a microphone.
    fn open_page(&self, address: &Address) {
        let context = match web_engine::context() {
            Ok(context) => context,
            Err(problem) => return self.tell(Event::Failed(problem)),
        };
        let content = webkit6::UserContentManager::new();
        content.add_script(&webkit6::UserScript::new(
            include_str!("page.js"),
            webkit6::UserContentInjectedFrames::AllFrames,
            webkit6::UserScriptInjectionTime::Start,
            &[],
            &[],
        ));
        content.register_script_message_handler("pipup", None);
        let me = self.me.clone();
        content.connect_script_message_received(Some("pipup"), move |_, message| {
            let Some(me) = me.upgrade() else { return };
            match message.to_str().as_str() {
                "playing" => me.tell(Event::Playing(None)),
                "video" => me.has_video.set(true),
                "sound" => me.tell(Event::SoundFound),
                _ => {}
            }
        });
        let settings = webkit6::Settings::new();
        settings.set_media_playback_requires_user_gesture(false);
        settings.set_javascript_can_open_windows_automatically(false);
        settings.set_enable_developer_extras(false);
        let policies = webkit6::WebsitePolicies::builder().autoplay(webkit6::AutoplayPolicy::Allow).build();
        let page = webkit6::WebView::builder()
            .web_context(&context)
            .user_content_manager(&content)
            .settings(&settings)
            .website_policies(&policies)
            .network_session(&session())
            .is_muted(self.muted.get())
            .hexpand(true)
            .vexpand(true)
            .focusable(false)
            .build();
        page.set_background_color(&if self.transparent { gdk::RGBA::TRANSPARENT } else { gdk::RGBA::BLACK });
        self.guard(&page, address);
        self.place.append(&page);
        page.load_uri(address.url.as_str());
        self.page.replace(Some(page));
    }

    fn guard(&self, page: &webkit6::WebView, address: &Address) {
        page.connect_permission_request(|_, request| {
            request.deny();
            true
        });
        page.connect_context_menu(|_, _, _| true);
        page.connect_script_dialog(|_, _| true);
        page.connect_run_file_chooser(|_, request| {
            request.cancel();
            true
        });
        let (me, login, host) = (self.me.clone(), address.login.clone(), address.url.host_str().map(str::to_owned));
        page.connect_authenticate(move |_, request| {
            // offered once, and to nobody else: cameras lock an address out after a few failed logins
            let is_ours = request.host().map(|h| h.to_string()) == host && !request.is_for_proxy();
            match (&login, me.upgrade()) {
                (Some((user, password)), Some(me)) if is_ours && !me.tried_login.replace(true) => {
                    request.authenticate(Some(&webkit6::Credential::new(user, password, webkit6::CredentialPersistence::ForSession)));
                }
                _ => request.cancel(),
            }
            true
        });
        let me = self.me.clone();
        page.connect_decide_policy(move |_, decision, kind| {
            if let Some(answer) = decision.downcast_ref::<webkit6::ResponsePolicyDecision>() {
                let status = answer.response().map_or(0, |r| r.status_code());
                if answer.is_main_frame_main_resource() && status >= 400 {
                    _ = me.upgrade().inspect(|me| me.tell(Event::Failed(format!("HTTP {status}"))));
                }
                return false;
            }
            let Some(action) = decision.downcast_ref::<webkit6::NavigationPolicyDecision>().and_then(|d| d.navigation_action()) else {
                return false;
            };
            let uri = action.request().and_then(|r| r.uri()).unwrap_or_default();
            if kind == webkit6::PolicyDecisionType::NewWindowAction {
                // links meant for a new window open in the browser
                if action.is_user_gesture()
                    && let Some(link) = Address::web(&uri)
                {
                    glib::spawn_future_local(async move { surroundings::open_link(&link.url).await });
                }
                decision.ignore();
                return true;
            }
            if !["http:", "https:", "about:", "data:", "blob:"].iter().any(|s| uri.starts_with(s)) {
                decision.ignore();
                return true;
            }
            false
        });
        let me = self.me.clone();
        page.connect_load_changed(move |_, event| {
            if event == webkit6::LoadEvent::Committed {
                _ = me.upgrade().inspect(|me| me.settle());
            }
        });
        let me = self.me.clone();
        page.connect_load_failed(move |_, _, _, error| {
            if !error.matches(webkit6::NetworkError::Cancelled) && !error.matches(webkit6::PolicyError::FrameLoadInterruptedByPolicyChange) {
                _ = me.upgrade().inspect(|me| me.tell(Event::Failed("the page did not load".into())));
            }
            true
        });
        let me = self.me.clone();
        page.connect_web_process_terminated(move |page, _| {
            let Some(me) = me.upgrade().filter(|me| !me.stopped.get()) else { return };
            me.tell(Event::Failed("the page crashed".into()));
            me.crashes.set(me.crashes.get() + 1);
            if me.crashes.get() <= 2 {
                page.reload();
            }
        });
    }

    /// The page has painted. Unless it holds a video, that is its first picture.
    fn settle(&self) {
        let turn = self.settling.get() + 1;
        self.settling.set(turn);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let there = || me.upgrade().filter(|me| me.settling.get() == turn);
            glib::timeout_future(Duration::from_millis(700)).await;
            let Some(now) = there() else { return };
            if !now.has_video.get() {
                return now.tell(Event::Playing(None));
            }
            drop(now);
            // a page whose video never starts still beats a poster that never leaves
            glib::timeout_future(Duration::from_secs(20)).await;
            _ = there().inspect(|me| me.tell(Event::Playing(None)));
        });
    }
}

/// Cookies and the like, shared by all popups so that a page only asks for a login once.
fn session() -> webkit6::NetworkSession {
    thread_local! {
        static SESSION: OnceCell<webkit6::NetworkSession> = const { OnceCell::new() };
    }
    SESSION.with(|s| {
        s.get_or_init(|| {
            if preferences::test_suite().is_some() {
                return webkit6::NetworkSession::new_ephemeral();
            }
            let folder = |base: std::path::PathBuf| base.join("pipup-desktop/web").to_string_lossy().into_owned();
            let made = webkit6::NetworkSession::new(Some(&folder(glib::user_data_dir())), Some(&folder(glib::user_cache_dir())));
            made.connect_download_started(|_, download| download.cancel());
            made
        })
        .clone()
    })
}
