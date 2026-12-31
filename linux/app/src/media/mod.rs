//! The picture area of one popup: which stream, its poster, and how it is doing.

mod cameras;
mod mjpeg;
mod player;
pub mod stream;
mod webpage;

use crate::{fitted::Fitted, pictures::Picture};
use gtk::{glib, prelude::*};
use pipup_desktop_core::{Media, PopupProps, Size, Stream};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

/// What an engine has to say. Always on GTK's thread, and never before it has been made.
pub enum Event {
    /// A picture is showing; its size when known.
    Playing(Option<Size>),
    Failed(String),
    SoundFound,
}

pub type Events = Rc<dyn Fn(Event)>;

/// Plays one kind of stream into a widget.
pub trait Engine {
    fn widget(&self) -> gtk::Widget;
    fn start(&self);
    fn stop(&self);
    fn set_muted(&self, muted: bool);
}

/// Waits longer after each failure: 1, 2, 4, then every 8 seconds.
#[derive(Default)]
pub struct Backoff(Cell<u32>);

impl Backoff {
    pub fn next(&self) -> Duration {
        let attempt = self.0.get();
        self.0.set(attempt + 1);
        Duration::from_secs(1 << attempt.min(3))
    }

    pub fn reset(&self) {
        self.0.set(0);
    }
}

pub struct MediaModel {
    me: Weak<Self>,
    pub media: Media,
    engine: Option<Box<dyn Engine>>,
    created: Instant,
    picture: RefCell<Option<Picture>>,
    poster: RefCell<Option<Picture>>,
    picture_size: Cell<Option<Size>>,
    playing: Cell<bool>,
    problem: RefCell<Option<String>>,
    has_sound: Cell<bool>,
    muted: Cell<bool>,
    stopped: Cell<bool>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
    report: Box<dyn Fn(Option<i64>, Option<String>)>,
    view: View,
}

/// Stream, poster until the first picture, live badge, and what went wrong.
struct View {
    place: Fitted,
    corners: gtk::CssProvider,
    name: String,
    picture: gtk::Picture,
    poster: gtk::Picture,
    busy: gtk::Spinner,
    trouble: gtk::Box,
    words: gtk::Label,
    badge: gtk::Label,
}

impl MediaModel {
    /// `report` hears the milliseconds to the first picture, and every problem.
    pub fn new(media: Media, mute_all: bool, report: impl Fn(Option<i64>, Option<String>) + 'static) -> Rc<Self> {
        let muted = mute_all || media.muted().unwrap_or(true);
        Rc::new_cyclic(|me: &Weak<Self>| {
            let model = me.clone();
            let events: Events = Rc::new(move |event| {
                if let Some(model) = model.upgrade().filter(|m| !m.stopped.get()) {
                    model.hear(event);
                }
            });
            let engine: Option<Box<dyn Engine>> = match &media {
                Media::Whep(s) => Some(Box::new(cameras::Cameras::one(&s.uri, muted, events))),
                Media::Grid(g) if !g.tiles.is_empty() => Some(Box::new(cameras::Cameras::wall(g, muted, events))),
                Media::Web(s) => Some(Box::new(webpage::WebStream::new(s, muted, events))),
                Media::Video(s) => Some(Box::new(player::Player::new(s, muted, events))),
                _ => None,
            };
            Self {
                me: me.clone(),
                view: View::new(&media, engine.as_deref()),
                has_sound: Cell::new(matches!(media, Media::Whep(_))),
                media,
                engine,
                created: Instant::now(),
                picture: RefCell::default(),
                poster: RefCell::default(),
                picture_size: Cell::default(),
                playing: Cell::default(),
                problem: RefCell::default(),
                muted: Cell::new(muted),
                stopped: Cell::default(),
                on_change: RefCell::default(),
                report: Box::new(report),
            }
        })
    }

    pub fn widget(&self) -> &Fitted {
        &self.view.place
    }
    pub fn picture_size(&self) -> Option<Size> {
        self.picture_size.get()
    }
    pub fn has_picture(&self) -> bool {
        self.picture.borrow().is_some()
    }
    pub fn has_poster(&self) -> bool {
        self.poster.borrow().is_some()
    }
    pub fn is_playing(&self) -> bool {
        self.playing.get()
    }
    pub fn problem(&self) -> Option<String> {
        self.problem.borrow().clone()
    }
    pub fn has_sound(&self) -> bool {
        self.has_sound.get()
    }
    pub fn is_muted(&self) -> bool {
        self.muted.get()
    }

    /// Anything above changed.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.on_change.replace(Some(Rc::new(f)));
    }

    fn changed(&self) {
        let f = self.on_change.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn start(&self) {
        if let Some(engine) = &self.engine {
            engine.start();
        }
        let Some(me) = self.me.upgrade() else { return };
        glib::spawn_future_local(async move {
            match &me.media {
                Media::Image { uri, .. } => me.load(&me.picture, || Picture::fetch(uri), Some("the picture could not be loaded")).await,
                Media::Upload { data, .. } => {
                    me.load(&me.picture, || Picture::decode(data.clone()), Some("the picture could not be read")).await;
                }
                Media::Video(s) | Media::Web(s) | Media::Whep(s) => {
                    if let Some(poster) = s.poster.as_deref().filter(|p| !p.is_empty()) {
                        me.load(&me.poster, || Picture::fetch(poster), None).await;
                    }
                }
                Media::Grid(_) => {}
            }
        });
    }

    async fn load<F: Future<Output = Option<Picture>>>(&self, place: &RefCell<Option<Picture>>, load: impl Fn() -> F, failure: Option<&str>) {
        // a camera that is waking up often answers the second time
        for delay in [0, 1, 3] {
            if delay > 0 {
                glib::timeout_future_seconds(delay).await;
            }
            if self.stopped.get() {
                return;
            }
            let Some(picture) = load().await else { continue };
            if !self.stopped.get() {
                place.replace(Some(picture));
                self.changed();
            }
            return;
        }
        if let Some(failure) = failure.filter(|_| !self.stopped.get()) {
            self.hear(Event::Failed(failure.into()));
        }
    }

    pub fn stop(&self) {
        if self.stopped.replace(true) {
            return;
        }
        if let Some(engine) = &self.engine {
            engine.stop();
        }
        self.on_change.replace(None);
        gtk::style_context_remove_provider_for_display(&self.view.place.display(), &self.view.corners);
    }

    pub fn toggle_mute(&self) {
        self.muted.set(!self.muted.get());
        if let Some(engine) = &self.engine {
            engine.set_muted(self.muted.get());
        }
        self.changed();
    }

    /// What the sender asked for, unless everything is muted.
    pub fn follow(&self, mute_all: bool) {
        if (mute_all || self.media.muted().unwrap_or(true)) != self.muted.get() {
            self.toggle_mute();
        }
    }

    fn hear(&self, event: Event) {
        match event {
            Event::Playing(size) => {
                if let Some(size) = size.filter(|s| s.width > 0.0 && s.height > 0.0) {
                    self.picture_size.set(Some(size));
                }
                self.problem.replace(None);
                let first = !self.playing.replace(true);
                self.changed();
                if first {
                    (self.report)(Some(self.created.elapsed().as_millis() as i64), None);
                }
            }
            Event::Failed(problem) => {
                self.problem.replace(Some(problem.clone()));
                self.changed();
                (self.report)(None, Some(problem));
            }
            Event::SoundFound => {
                self.has_sound.set(true);
                self.changed();
            }
        }
    }

    /// The picture area in the sender's pixels. `room` is the most there is.
    pub fn box_for(&self, room: Size) -> Size {
        let picture = |width: f64| Size::new(width, width * self.picture.borrow().as_ref().map_or(9.0 / 16.0, |p| p.aspect));
        // without a fit mode the poster gives the area its shape, as on the TV
        let poster_height = |s: &Stream| if s.poster_mode.is_none() { self.poster.borrow().as_ref().map(|p| s.width * p.aspect) } else { None };
        let size = match &self.media {
            Media::Image { width, .. } | Media::Upload { width, .. } => picture(*width),
            Media::Grid(g) if g.fullscreen => room,
            Media::Grid(g) => Size::new(g.width, g.height),
            Media::Video(s) => match self.picture_size.get() {
                Some(known) => Size::new(s.width, s.width * known.height / known.width),
                None => Size::new(s.width, s.height.or_else(|| poster_height(s)).unwrap_or(s.width * 9.0 / 16.0)),
            },
            Media::Web(s) | Media::Whep(s) => Size::new(s.width, poster_height(s).or(s.height).unwrap_or(s.width * 9.0 / 16.0)),
        };
        let fit = (room.width / size.width.max(1.0)).min(room.height / size.height.max(1.0)).min(1.0);
        Size::new(size.width * fit, size.height * fit)
    }

    /// `corners` are the radius above and below.
    pub fn update(&self, props: &PopupProps, size: (i32, i32), corners: (f64, f64)) {
        let view = &self.view;
        view.place.set_size(size.0.max(1), size.1.max(1));
        let (above, below) = corners;
        view.corners.load_from_string(&format!(".{} {{ border-radius: {above:.2}px {above:.2}px {below:.2}px {below:.2}px; }}", view.name));
        view.picture.set_paintable(self.picture.borrow().as_ref().map(|p| &p.texture));
        let playing = self.playing.get();
        view.poster.set_paintable(self.poster.borrow().as_ref().map(|p| &p.texture));
        view.poster.set_visible(!playing && self.has_poster());
        let waiting = !playing && !self.has_picture();
        let problem = self.problem.borrow();
        view.trouble.set_visible(waiting && problem.is_some());
        // most problems are the camera's, but what is missing here the person can install
        view.words.set_label(problem.as_deref().filter(|p| p.starts_with("This PC")).unwrap_or("No picture"));
        let busy = waiting && problem.is_none() && !self.has_poster() && self.engine.is_some();
        view.busy.set_visible(busy);
        view.busy.set_spinning(busy);
        view.badge.set_visible(props.live_badge && playing);
        let place = props.live_badge_position.as_deref().unwrap_or("");
        view.badge.set_halign(if place.ends_with("left") { gtk::Align::Start } else { gtk::Align::End });
        view.badge.set_valign(if place.starts_with("top") { gtk::Align::Start } else { gtk::Align::End });
    }
}

impl View {
    fn new(media: &Media, engine: Option<&dyn Engine>) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("media-{}", COUNT.fetch_add(1, Ordering::Relaxed));
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).build();
        let layers = gtk::Overlay::builder().child(&picture).build();
        if let Some(engine) = engine {
            let widget = engine.widget();
            // pages get the clicks meant for them; everything else is only looked at
            widget.set_can_target(matches!(media, Media::Web(_)));
            layers.add_overlay(&widget);
        }
        let stream = match media {
            Media::Video(s) | Media::Web(s) | Media::Whep(s) => Some(s),
            _ => None,
        };
        let poster = gtk::Picture::builder().visible(false).can_target(false).build();
        poster.set_content_fit(match stream.and_then(|s| s.poster_mode.as_deref()) {
            Some("fit") => gtk::ContentFit::Contain,
            Some("fill") => gtk::ContentFit::Cover,
            Some("center") => gtk::ContentFit::ScaleDown,
            _ => gtk::ContentFit::Fill,
        });
        let middle = gtk::Align::Center;
        let busy = gtk::Spinner::builder().halign(middle).valign(middle).width_request(20).height_request(20).can_target(false).build();
        let trouble = gtk::Box::builder().spacing(6).halign(middle).valign(middle).css_classes(["trouble"]).visible(false).build();
        trouble.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        let words = gtk::Label::builder().wrap(true).max_width_chars(30).build();
        trouble.append(&words);
        let badge = gtk::Label::builder().label("Live").css_classes(["badge"]).visible(false).can_target(false).build();
        for part in [poster.upcast_ref::<gtk::Widget>(), busy.upcast_ref(), trouble.upcast_ref(), badge.upcast_ref()] {
            layers.add_overlay(part);
        }
        let place = Fitted::new(&layers);
        place.set_css_classes(if stream.is_some_and(|s| s.transparent) { &["media", "transparent"] } else { &["media"] });
        place.add_css_class(&name);
        let corners = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&place.display(), &corners, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        Self { place, corners, name, picture, poster, busy, trouble, words, badge }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_get_longer_until_something_works() {
        let backoff = Backoff::default();
        let waits: Vec<_> = (0..5).map(|_| backoff.next().as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 8]);
        backoff.reset();
        assert_eq!(backoff.next().as_secs(), 1);
    }
}
