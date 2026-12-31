//! One or more WebRTC cameras (WHEP). A lost camera is tried again by itself, without disturbing the others.

use super::{Backoff, Engine, Event, Events, stream};
use crate::{
    pictures::Picture,
    web::{self, Address},
};
use gstreamer::{self as gst, prelude::*};
use gstreamer_sdp as sdp;
use gstreamer_webrtc as rtc;
use gtk::{glib, prelude::*};
use pipup_desktop_core::{Grid, Tile};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

pub struct Cameras {
    place: gtk::Grid,
    cameras: Vec<Rc<Camera>>,
}

impl Cameras {
    pub fn one(uri: &str, muted: bool, events: Events) -> Self {
        Self::new(&[Tile { uri: uri.into(), label: None, poster: None }], 1, 0, muted, events)
    }

    pub fn wall(grid: &Grid, muted: bool, events: Events) -> Self {
        let tiles: Vec<_> = grid.tiles.iter().map(|t| Tile { label: t.label.clone().filter(|_| grid.labels), ..t.clone() }).collect();
        Self::new(&tiles, grid.columns(), grid.gap.clamp(0.0, 64.0) as i32, muted, events)
    }

    fn new(tiles: &[Tile], columns: usize, gap: i32, muted: bool, events: Events) -> Self {
        let place = gtk::Grid::builder().row_homogeneous(true).column_homogeneous(true).row_spacing(gap).column_spacing(gap).build();
        let cameras = tiles.iter().enumerate().map(|(i, tile)| {
            let events = events.clone();
            let name = tile.label.clone().unwrap_or_else(|| format!("camera {}", i + 1));
            let is_wall = tiles.len() > 1;
            let camera = Camera::new(tile, muted, move |event| {
                events(match event {
                    Event::Failed(problem) if is_wall => Event::Failed(format!("{name}: {problem}")),
                    event => event,
                });
            });
            place.attach(&camera.place, (i % columns) as i32, (i / columns) as i32, 1, 1);
            camera
        });
        let cameras = cameras.collect();
        Self { place, cameras }
    }
}

impl Engine for Cameras {
    fn widget(&self) -> gtk::Widget {
        self.place.clone().upcast()
    }
    fn start(&self) {
        for camera in &self.cameras {
            let camera = camera.clone();
            glib::spawn_future_local(async move {
                camera.open();
                camera.watch().await;
            });
        }
    }
    fn stop(&self) {
        for camera in &self.cameras {
            camera.stopped.set(true);
            camera.close();
        }
    }
    fn set_muted(&self, muted: bool) {
        for camera in &self.cameras {
            camera.set_muted(muted);
        }
    }
}

struct Camera {
    me: Weak<Self>,
    address: Option<Address>,
    poster_uri: Option<String>,
    place: gtk::Overlay,
    picture: gtk::Picture,
    poster: gtk::Picture,
    tell: Box<dyn Fn(Event)>,
    running: RefCell<Option<Running>>,
    backoff: Backoff,
    muted: Cell<bool>,
    with_sound: Cell<bool>,
    stopped: Cell<bool>,
    /// Goes up with every connection; what comes from an older one is ignored.
    turn: Cell<u32>,
}

struct Running {
    pipeline: gst::Pipeline,
    /// None when this connection was made without sound.
    volume: Option<gst::Element>,
    frames: Rc<Cell<u64>>,
}

/// From GStreamer's threads to GTK's.
enum Signal {
    Described,
    Gathered,
    State(rtc::WebRTCPeerConnectionState),
    Problem(String),
    NoSound,
}

impl Camera {
    fn new(tile: &Tile, muted: bool, tell: impl Fn(Event) + 'static) -> Rc<Self> {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).hexpand(true).vexpand(true).build();
        let poster = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).visible(false).build();
        let place = gtk::Overlay::builder().child(&picture).build();
        place.add_overlay(&poster);
        if let Some(text) = tile.label.as_deref().filter(|l| !l.is_empty()) {
            let label = gtk::Label::builder().label(text).css_classes(["tile-label"]).ellipsize(gtk::pango::EllipsizeMode::End);
            place.add_overlay(&label.halign(gtk::Align::Start).valign(gtk::Align::End).build());
        }
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            address: Address::web(&tile.uri),
            poster_uri: tile.poster.clone().filter(|p| !p.is_empty()),
            place,
            picture,
            poster,
            tell: Box::new(tell),
            running: RefCell::default(),
            backoff: Backoff::default(),
            muted: Cell::new(muted),
            with_sound: Cell::new(true),
            stopped: Cell::default(),
            turn: Cell::default(),
        })
    }

    fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        let has_sound = self.running.borrow().as_ref().is_some_and(|r| {
            if let Some(volume) = &r.volume {
                volume.set_property("mute", muted);
            }
            r.volume.is_some()
        });
        // the sound was not asked for while nobody could hear it
        if !muted && !has_sound && self.with_sound.get() && self.running.borrow().is_some() {
            self.open();
        }
    }

    fn close(&self) {
        self.turn.set(self.turn.get() + 1);
        if let Some(old) = self.running.take() {
            // whatever still happens in the old connection is nobody's business any more
            if let Some(bus) = old.pipeline.bus() {
                bus.unset_sync_handler();
                bus.set_flushing(true);
            }
            stream::finish(old.pipeline.upcast());
        }
    }

    fn open(&self) {
        if self.stopped.get() {
            return;
        }
        let Some(address) = self.address.clone() else { return (self.tell)(Event::Failed("bad camera address".into())) };
        self.close();
        if let Some(poster) = self.poster_uri.clone().filter(|_| !self.poster.is_visible() && self.picture.paintable().is_none()) {
            let me = self.me.clone();
            glib::spawn_future_local(async move {
                let picture = Picture::fetch(&poster).await;
                if let (Some(me), Some(picture)) = (me.upgrade(), picture)
                    && me.picture.paintable().is_none()
                {
                    me.poster.set_paintable(Some(&picture.texture));
                    me.poster.set_visible(true);
                }
            });
        }
        if let Err(problem) = self.connect(address) {
            self.retry(&problem);
        }
    }

    fn connect(&self, address: Address) -> Result<(), String> {
        stream::prepare()?;
        let turn = self.turn.get();
        let me = self.me.clone();
        let current = move || me.upgrade().filter(|me| me.turn.get() == turn && !me.stopped.get());

        let shown = current.clone();
        let screen = stream::Screen::new(move |paintable, size| {
            if let Some(me) = shown() {
                me.picture.set_paintable(Some(paintable));
                me.poster.set_visible(false);
                me.backoff.reset();
                (me.tell)(Event::Playing(Some(size)));
            }
        })?;
        let sound = if self.muted.get() || !self.with_sound.get() { None } else { Some(stream::sound(false)?) };
        let volume = sound.as_ref().map(|(_, volume)| volume.clone());

        let pipeline = gst::Pipeline::new();
        let peer = stream::make("webrtcbin").map_err(|_| "GStreamer's WebRTC plugin is not installed")?;
        peer.set_property_from_str("bundle-policy", "max-bundle");
        peer.set_property("latency", 100_u32);
        let convert = stream::make("videoconvert")?;
        pipeline.add_many([&peer, &convert, &screen.sink]).map_err(|e| e.to_string())?;
        convert.link(&screen.sink).map_err(|e| e.to_string())?;

        let (signals, mut heard) = unbounded_channel();
        receive_tracks(&pipeline, &peer, &convert, sound.map(|(bin, _)| bin));
        ask_for(&peer, "video", &VIDEO);
        if volume.is_some() {
            ask_for(&peer, "audio", &AUDIO);
        }
        listen(&pipeline, &peer, &signals);
        let frames = screen.frames;
        self.running.replace(Some(Running { pipeline: pipeline.clone(), volume, frames }));
        pipeline.set_state(gst::State::Playing).map_err(|_| "GStreamer could not start")?;
        describe(&peer, signals);

        glib::spawn_future_local(async move {
            let mut asked = false;
            while let Some(signal) = heard.recv().await {
                let Some(me) = current() else { return };
                match signal {
                    // the camera's own address is enough to connect, so there is no need to wait long for all of ours
                    Signal::Described if !asked => {
                        let (me, peer) = (me.me.clone(), peer.clone());
                        let (address, current) = (address.clone(), current.clone());
                        asked = true;
                        glib::spawn_future_local(async move {
                            for _ in 0..25 {
                                if peer.property::<rtc::WebRTCICEGatheringState>("ice-gathering-state") == rtc::WebRTCICEGatheringState::Complete {
                                    break;
                                }
                                glib::timeout_future(Duration::from_millis(20)).await;
                            }
                            if current().is_none() {
                                return;
                            }
                            let answer = exchange(&peer, address).await;
                            if let (Err(problem), Some(_), Some(me)) = (answer, current(), me.upgrade()) {
                                me.retry(&problem);
                            }
                        });
                    }
                    Signal::Described | Signal::Gathered => {}
                    Signal::State(rtc::WebRTCPeerConnectionState::Failed | rtc::WebRTCPeerConnectionState::Disconnected) => {
                        me.retry("connection lost");
                    }
                    Signal::State(_) => {}
                    Signal::Problem(problem) => me.retry(&problem),
                    Signal::NoSound => {
                        if me.with_sound.replace(false) {
                            me.open();
                        }
                    }
                }
            }
        });
        Ok(())
    }

    fn retry(&self, problem: &str) {
        self.close();
        if self.stopped.get() {
            return;
        }
        let (me, turn) = (self.me.clone(), self.turn.get());
        glib::timeout_add_local_once(self.backoff.next(), move || {
            if let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) {
                me.open();
            }
        });
        (self.tell)(Event::Failed(problem.chars().take(120).collect()));
    }

    /// A camera can stop sending without closing the connection.
    async fn watch(&self) {
        let (mut last, mut still) = ((0, 0), 0);
        while !self.stopped.get() {
            glib::timeout_future(Duration::from_secs(2)).await;
            let Some(frames) = self.running.borrow().as_ref().map(|r| r.frames.get()) else { continue };
            let now = (self.turn.get(), frames);
            still = if now == last { still + 1 } else { 0 };
            last = now;
            if still >= 5 && !self.stopped.get() {
                still = 0;
                self.retry("no picture");
            }
        }
    }
}

/// Codec, payload number, clock rate and further details, in the order we like them.
type Codec = (&'static str, i32, i32, &'static [(&'static str, &'static str)]);

const VIDEO: [Codec; 4] = [
    ("H264", 96, 90_000, &[("packetization-mode", "1"), ("profile-level-id", "42e01f"), ("level-asymmetry-allowed", "1")]),
    ("H265", 98, 90_000, &[]),
    ("VP8", 100, 90_000, &[]),
    ("VP9", 102, 90_000, &[]),
];
const AUDIO: [Codec; 3] = [("OPUS", 111, 48_000, &[]), ("PCMU", 0, 8_000, &[]), ("PCMA", 8, 8_000, &[])];

fn ask_for(peer: &gst::Element, media: &str, codecs: &[Codec]) {
    let mut caps = gst::Caps::new_empty();
    for (name, payload, rate, details) in codecs {
        let mut one = gst::Structure::builder("application/x-rtp")
            .field("media", media)
            .field("encoding-name", *name)
            .field("payload", *payload)
            .field("clock-rate", *rate);
        for (key, value) in *details {
            one = one.field(*key, *value);
        }
        if media == "video" {
            // lets the player ask for a whole picture after a loss
            one = one.field("rtcp-fb-nack-pli", true).field("rtcp-fb-ccm-fir", true);
        }
        caps.get_mut().expect("nobody else has it yet").append_structure(one.build());
    }
    let receive = rtc::WebRTCRTPTransceiverDirection::Recvonly;
    peer.emit_by_name::<Option<rtc::WebRTCRTPTransceiver>>("add-transceiver", &[&receive, &caps]);
}

/// Decodes what arrives. Called on GStreamer's threads.
fn receive_tracks(pipeline: &gst::Pipeline, peer: &gst::Element, video: &gst::Element, sound: Option<gst::Element>) {
    let (pipeline, video) = (pipeline.downgrade(), video.downgrade());
    peer.connect_pad_added(move |_, pad| {
        let Some(pipeline) = pipeline.upgrade().filter(|_| pad.direction() == gst::PadDirection::Src) else { return };
        let Ok(decoder) = gst::ElementFactory::make("decodebin").build() else { return };
        decoder.connect("element-added", false, |values| {
            let part = values[1].get::<gst::Element>().ok()?;
            for wish in ["request-keyframe", "wait-for-keyframe"] {
                if part.has_property(wish) {
                    part.set_property(wish, true);
                }
            }
            None
        });
        let (video, sound, whole) = (video.clone(), sound.clone(), pipeline.downgrade());
        decoder.connect_pad_added(move |_, pad| {
            let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
            let is_video = caps.structure(0).is_some_and(|s| s.name().starts_with("video/"));
            let target = if is_video {
                video.upgrade()
            } else {
                sound
                    .clone()
                    .filter(|s| s.parent().is_some() || whole.upgrade().is_some_and(|w| w.add(s).is_ok() && s.sync_state_with_parent().is_ok()))
            };
            if let Some(entry) = target.and_then(|t| t.static_pad("sink").or_else(|| t.sink_pads().into_iter().next())).filter(|p| !p.is_linked()) {
                let _ = pad.link(&entry);
            }
        });
        if pipeline.add(&decoder).is_ok()
            && decoder.sync_state_with_parent().is_ok()
            && let Some(entry) = decoder.static_pad("sink")
        {
            let _ = pad.link(&entry);
        }
    });
}

fn listen(pipeline: &gst::Pipeline, peer: &gst::Element, signals: &UnboundedSender<Signal>) {
    let tell = signals.clone();
    peer.connect_notify(Some("ice-gathering-state"), move |_, _| _ = tell.send(Signal::Gathered));
    let tell = signals.clone();
    peer.connect_notify(Some("connection-state"), move |peer, _| {
        let _ = tell.send(Signal::State(peer.property("connection-state")));
    });
    let Some(bus) = pipeline.bus() else { return };
    let (tell, missing) = (signals.clone(), std::sync::Mutex::new(None));
    bus.set_sync_handler(move |_, message| {
        match message.view() {
            gst::MessageView::Error(error) if stream::is_about_sound(error) => _ = tell.send(Signal::NoSound),
            gst::MessageView::Error(error) => {
                let missing = missing.lock().ok().and_then(|m| m.clone());
                let _ = tell.send(Signal::Problem(stream::trouble(&error.error(), missing.as_deref()).words));
            }
            gst::MessageView::Element(element) => {
                if let (Some(part), Ok(mut missing)) = (stream::missing_part(element), missing.lock()) {
                    let _ = tell.send(Signal::Problem(format!("This PC has no {part}")));
                    *missing = Some(part);
                }
            }
            _ => {}
        }
        gst::BusSyncReply::Drop
    });
}

/// Makes the offer.
fn describe(peer: &gst::Element, signals: UnboundedSender<Signal>) {
    let there = peer.downgrade();
    let promise = gst::Promise::with_change_func(move |reply| {
        let offer = reply.ok().flatten().and_then(|r| r.get::<rtc::WebRTCSessionDescription>("offer").ok());
        let (Some(peer), Some(offer)) = (there.upgrade(), offer) else {
            let _ = signals.send(Signal::Problem("no offer could be made".into()));
            return;
        };
        let done = gst::Promise::with_change_func(move |_| _ = signals.send(Signal::Described));
        peer.emit_by_name::<()>("set-local-description", &[&offer, &done]);
    });
    peer.emit_by_name::<()>("create-offer", &[&None::<gst::Structure>, &promise]);
}

async fn exchange(peer: &gst::Element, address: Address) -> Result<(), String> {
    let offer = peer.property::<Option<rtc::WebRTCSessionDescription>>("local-description");
    let offer = offer.and_then(|o| o.sdp().as_text().ok()).ok_or("no offer could be made")?;
    let answer = web::exchange_offer(address, offer).await?;
    let answer = sdp::SDPMessage::parse_buffer(answer.as_bytes()).map_err(|_| "the camera's answer makes no sense")?;
    let answer = rtc::WebRTCSessionDescription::new(rtc::WebRTCSDPType::Answer, answer);
    peer.emit_by_name::<()>("set-remote-description", &[&answer, &None::<gst::Promise>]);
    Ok(())
}
