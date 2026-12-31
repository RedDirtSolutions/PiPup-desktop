//! RTSP, HLS and MP4. Reopens a live stream that breaks or stalls.

use super::{Backoff, Engine, Event, Events, stream};
use crate::web::Address;
use gstreamer::{self as gst, prelude::*};
use gtk::{glib, prelude::Cast};
use pipup_desktop_core::Stream;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

pub struct Player(Rc<Inner>);

struct Inner {
    me: Weak<Self>,
    address: Option<Address>,
    latency: u32,
    picture: gtk::Picture,
    events: Events,
    running: RefCell<Option<Running>>,
    backoff: Backoff,
    muted: Cell<bool>,
    /// Off after the sound output failed, so that the picture still plays.
    with_sound: Cell<bool>,
    missing: RefCell<Option<String>>,
    stopped: Cell<bool>,
    /// Goes up with every connection; what comes from an older one is ignored.
    turn: Cell<u32>,
}

struct Running {
    pipeline: gst::Element,
    volume: Option<gst::Element>,
    frames: Rc<Cell<u64>>,
    is_live: bool,
    _watch: gst::bus::BusWatchGuard,
}

impl Player {
    pub fn new(stream: &Stream, muted: bool, events: Events) -> Self {
        Self(Rc::new_cyclic(|me| Inner {
            me: me.clone(),
            address: Address::parse(&stream.uri, &["http", "https", "rtsp", "rtsps"]),
            latency: stream.buffer_ms.map_or(200, |ms| ms.clamp(0, 10_000) as u32),
            picture: gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).build(),
            events,
            running: RefCell::default(),
            backoff: Backoff::default(),
            muted: Cell::new(muted),
            with_sound: Cell::new(true),
            missing: RefCell::default(),
            stopped: Cell::default(),
            turn: Cell::default(),
        }))
    }
}

impl Engine for Player {
    fn widget(&self) -> gtk::Widget {
        self.0.picture.clone().upcast()
    }

    fn start(&self) {
        let me = self.0.clone();
        glib::spawn_future_local(async move {
            me.open();
            me.watch().await;
        });
    }

    fn stop(&self) {
        self.0.stopped.set(true);
        self.0.close();
    }

    fn set_muted(&self, muted: bool) {
        self.0.muted.set(muted);
        if let Some(volume) = self.0.running.borrow().as_ref().and_then(|r| r.volume.as_ref()) {
            volume.set_property("mute", muted);
        }
    }
}

impl Inner {
    fn is_camera(&self) -> bool {
        self.address.as_ref().is_some_and(|a| a.url.scheme().starts_with("rtsp"))
    }

    fn close(&self) {
        self.turn.set(self.turn.get() + 1);
        if let Some(old) = self.running.take() {
            stream::finish(old.pipeline);
        }
    }

    fn open(&self) {
        if self.stopped.get() {
            return;
        }
        let Some(address) = &self.address else { return (self.events)(Event::Failed("this address cannot be played".into())) };
        self.close();
        if let Err(problem) = self.connect(address) {
            (self.events)(Event::Failed(problem));
        }
    }

    fn connect(&self, address: &Address) -> Result<(), String> {
        stream::prepare()?;
        self.missing.replace(None);
        let turn = self.turn.get();
        let me = self.me.clone();
        let current = move || me.upgrade().filter(|me| me.turn.get() == turn && !me.stopped.get());

        let screen = {
            let current = current.clone();
            stream::Screen::new(move |paintable, size| {
                if let Some(me) = current() {
                    // the last picture of the connection before stays until now
                    me.picture.set_paintable(Some(paintable));
                    me.backoff.reset();
                    (me.events)(Event::Playing(Some(size)));
                }
            })?
        };
        let (sound, volume) = if self.with_sound.get() {
            let (sound, volume) = stream::sound(self.muted.get())?;
            (sound, Some(volume))
        } else {
            (stream::make("fakesink")?, None)
        };
        let pipeline = stream::make("playbin3")?;
        let (mut url, mut login) = (address.url.clone(), address.login.clone());
        if self.is_camera()
            && let Some((user, password)) = login.take()
        {
            // a login that is set on the source instead is offered eight times over, and that locks cameras
            let _ = url.set_username(&user);
            let _ = url.set_password(Some(&password));
        }
        pipeline.set_property("uri", url.as_str());
        pipeline.set_property("video-sink", &screen.sink);
        pipeline.set_property("audio-sink", &sound);
        let latency = self.latency;
        pipeline.connect("source-setup", false, move |values| {
            let source = values[1].get::<gst::Element>().ok()?;
            if let Some((user, password)) = login.as_ref().filter(|_| source.has_property("user-id")) {
                source.set_property("user-id", user);
                source.set_property("user-pw", password);
            }
            if source.has_property("protocols") {
                // UDP loses packets, and most firewalls keep it out
                source.set_property_from_str("protocols", "tcp");
                source.set_property("latency", latency);
            }
            None
        });

        let bus = pipeline.bus().ok_or("GStreamer has no bus")?;
        let watch = bus.add_watch_local(move |_, message| {
            let Some(me) = current() else { return glib::ControlFlow::Break };
            me.hear(message);
            glib::ControlFlow::Continue
        });
        let started = pipeline.set_state(gst::State::Playing);
        let is_live = self.is_camera() || matches!(started, Ok(gst::StateChangeSuccess::NoPreroll));
        let _watch = watch.map_err(|e| e.to_string())?;
        self.running.replace(Some(Running { pipeline, volume, frames: screen.frames, is_live, _watch }));
        Ok(())
    }

    fn hear(&self, message: &gst::Message) {
        match message.view() {
            gst::MessageView::Error(error) if stream::is_about_sound(error) && self.with_sound.replace(false) => {
                // not from inside the watch that is being replaced
                let me = self.me.clone();
                glib::idle_add_local_once(move || _ = me.upgrade().inspect(|me| me.open()));
            }
            gst::MessageView::Error(error) => {
                let mut trouble = stream::trouble(&error.error(), self.missing.borrow().as_deref());
                if trouble.is_login && self.is_camera() {
                    trouble.words = "the camera refused the login".into();
                }
                self.broke(trouble.words, !trouble.is_login);
            }
            // a file that has ended is left on its last picture
            gst::MessageView::Eos(_) if self.running.borrow().as_ref().is_some_and(|r| r.is_live) => {
                self.broke("the stream stopped".into(), true);
            }
            gst::MessageView::Element(element) => {
                if let Some(missing) = stream::missing_part(element) {
                    self.missing.replace(Some(missing));
                }
            }
            gst::MessageView::StreamCollection(found) => {
                if found.stream_collection().iter().any(|s| s.stream_type().contains(gst::StreamType::AUDIO)) {
                    (self.events)(Event::SoundFound);
                }
            }
            gst::MessageView::Buffering(buffering) => {
                if let Some(running) = self.running.borrow().as_ref().filter(|r| !r.is_live) {
                    let state = if buffering.percent() < 100 { gst::State::Paused } else { gst::State::Playing };
                    let _ = running.pipeline.set_state(state);
                }
            }
            _ => {}
        }
    }

    fn broke(&self, problem: String, again: bool) {
        // everything the old connection still says is of no use
        self.turn.set(self.turn.get() + 1);
        let turn = self.turn.get();
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) {
                me.close();
                if again {
                    let (turn, wait, me) = (me.turn.get(), me.backoff.next(), me.me.clone());
                    glib::timeout_add_local_once(wait, move || _ = me.upgrade().filter(|me| me.turn.get() == turn).inspect(|me| me.open()));
                }
            }
        });
        (self.events)(Event::Failed(problem));
    }

    /// A live stream can stop without an error.
    async fn watch(&self) {
        let (mut last, mut still) = ((0, 0), 0);
        while !self.stopped.get() {
            glib::timeout_future(Duration::from_secs(2)).await;
            let now = self.running.borrow().as_ref().map(|r| {
                let is_live = r.is_live || r.frames.get() > 0 && r.pipeline.query_duration::<gst::ClockTime>().is_none();
                (is_live, (self.turn.get(), r.frames.get()))
            });
            let Some((is_live, now)) = now else { continue };
            still = if is_live && now == last { still + 1 } else { 0 };
            last = now;
            if still >= 5 && !self.stopped.get() {
                still = 0;
                self.broke("the stream stopped".into(), true);
            }
        }
    }
}
