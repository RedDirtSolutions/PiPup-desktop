//! The content of one popup. Sizes arrive in 1080p pixels and are multiplied by the scale.

use crate::{
    fitted::Fitted,
    media::MediaModel,
    pictures::Picture,
    popup_time::{ClockModel, Countdown},
    preferences::{Look, test_suite},
    style::Style,
};
use gtk::{gdk, glib, prelude::*};
use pipup_desktop_core::{Button, PopupProps, Size};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU32, Ordering},
};

/// How a popup is drawn, apart from what is in it.
#[derive(Clone, Copy)]
pub struct Canvas {
    pub scale: f64,
    pub look: Look,
    /// The most space there is on the screen.
    pub room: Size,
}

type Pressed = Box<dyn Fn(&Button)>;

pub struct PopupView {
    me: Weak<Self>,
    card: Fitted,
    /// The style sheet's class for this popup alone.
    name: String,
    sheet: gtk::CssProvider,
    media_place: gtk::Box,
    content_place: gtk::Box,
    controls: gtk::Box,
    mute: gtk::Button,
    drawn: RefCell<Option<(Rc<PopupProps>, Canvas)>>,
    media: RefCell<Option<Rc<MediaModel>>>,
    pub clock: Rc<ClockModel>,
    hovered: Cell<bool>,
    on_close: RefCell<Option<Box<dyn Fn()>>>,
    on_press: RefCell<Option<Pressed>>,
}

impl PopupView {
    pub fn new() -> Rc<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("popup-{}", COUNT.fetch_add(1, Ordering::Relaxed));
        let column = |spacing| gtk::Box::new(gtk::Orientation::Vertical, spacing);
        let (body, media_place, content_place) = (column(0), column(0), column(0));
        media_place.set_halign(gtk::Align::Center);
        body.append(&media_place);
        body.append(&content_place);
        let (mute, close) = (control("audio-volume-high-symbolic", "Mute"), control("window-close-symbolic", "Close"));
        let controls = gtk::Box::builder().spacing(6).halign(gtk::Align::End).valign(gtk::Align::Start).visible(false);
        let controls = controls.margin_top(6).margin_bottom(6).margin_start(6).margin_end(6).build();
        controls.append(&mute);
        controls.append(&close);
        let layers = gtk::Overlay::builder().child(&body).build();
        layers.add_overlay(&controls);
        let card = Fitted::new(&layers);
        card.set_css_classes(&["card", &name]);
        let sheet = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display(), &sheet, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);

        let made = Rc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            card,
            name,
            sheet,
            media_place,
            content_place,
            controls,
            mute,
            drawn: RefCell::default(),
            media: RefCell::default(),
            clock: Rc::default(),
            hovered: Cell::default(),
            on_close: RefCell::default(),
            on_press: RefCell::default(),
        });
        let me = made.me.clone();
        close.connect_clicked(move |_| {
            if let Some(me) = me.upgrade()
                && let Some(f) = &*me.on_close.borrow()
            {
                f();
            }
        });
        let me = made.me.clone();
        made.mute.connect_clicked(move |_| {
            if let Some(media) = me.upgrade().and_then(|me| me.media()) {
                media.toggle_mute();
            }
        });
        let pointer = gtk::EventControllerMotion::new();
        let me = made.me.clone();
        pointer.connect_enter(move |_, _, _| _ = me.upgrade().inspect(|me| me.set_hovered(true)));
        let me = made.me.clone();
        pointer.connect_leave(move |_| _ = me.upgrade().inspect(|me| me.set_hovered(false)));
        // the tests say themselves when the pointer is there
        if test_suite().is_none() {
            made.card.add_controller(pointer);
        }
        made
    }

    pub fn widget(&self) -> &Fitted {
        &self.card
    }

    pub fn connect_close(&self, f: impl Fn() + 'static) {
        self.on_close.replace(Some(Box::new(f)));
    }

    pub fn connect_pressed(&self, f: impl Fn(&Button) + 'static) {
        self.on_press.replace(Some(Box::new(f)));
    }

    pub fn media(&self) -> Option<Rc<MediaModel>> {
        self.media.borrow().clone()
    }

    pub fn set_media(&self, media: Option<Rc<MediaModel>>) {
        while let Some(old) = self.media_place.first_child() {
            self.media_place.remove(&old);
        }
        if let Some(media) = &media {
            self.media_place.append(media.widget());
            let me = self.me.clone();
            media.connect_changed(move || _ = me.upgrade().inspect(|me| me.media_changed()));
        }
        if let Some(old) = self.media.replace(media) {
            old.stop();
        }
    }

    /// The close and mute buttons are there while the pointer is.
    pub fn set_hovered(&self, on: bool) {
        self.hovered.set(on);
        self.controls.set_visible(on);
    }

    pub fn stop(&self) {
        if let Some(media) = self.media() {
            media.stop();
        }
        self.clock.stop();
    }

    /// Takes the popup's style sheet away with it.
    pub fn close(&self) {
        gtk::style_context_remove_provider_for_display(&display(), &self.sheet);
    }

    pub fn draw(&self, props: &Rc<PopupProps>, canvas: Canvas, countdown: Option<Countdown>) {
        self.drawn.replace(Some((props.clone(), canvas)));
        let style = Style::new(props, canvas.look);
        self.sheet.load_from_string(&style.sheet(&self.name, props, canvas.scale, canvas.look));
        self.clock.clear();
        while let Some(old) = self.content_place.first_child() {
            self.content_place.remove(&old);
        }
        let drawing = Drawing { view: self, props, canvas };
        if drawing.has_header() {
            self.content_place.append(&drawing.header());
        }
        if !props.buttons_inline && !props.buttons.is_empty() {
            self.content_place.append(&drawing.button_rows());
        }
        if let Some(countdown) = countdown {
            self.content_place.append(&countdown.bar((5.0 * canvas.scale).max(3.0).round() as i32));
        }
        self.content_place.set_spacing(whole(10.0 * canvas.scale));
        self.media_changed();
    }

    /// The parts that depend on what the stream or picture turned out to be.
    fn media_changed(&self) {
        let Some((props, canvas)) = self.drawn.borrow().clone() else { return };
        let drawing = Drawing { view: self, props: &props, canvas };
        let (scale, pad, full_bleed) = (canvas.scale, drawing.pad(), drawing.full_bleed());
        let has_content = self.content_place.first_child().is_some();
        self.content_place.set_visible(has_content);
        let side = if full_bleed { pad * 2.0 / 3.0 } else { pad };
        let (mut above, mut around) = (side, (0.0, 0.0));
        let media = self.media();
        self.media_place.set_visible(media.is_some());
        if let Some(media) = &media {
            let size = drawing.media_size(media);
            let radius = if props.covers_screen() {
                0.0
            } else {
                (Style::new(&props, canvas.look).corner_radius * scale - if full_bleed { 0.0 } else { pad }).max(0.0)
            };
            media.update(&props, size, (radius, if full_bleed && has_content { 0.0 } else { radius }));
            if !full_bleed {
                around = (pad, if has_content { 0.0 } else { pad });
                above = 10.0 * scale;
            }
        }
        set_margins(&self.media_place, around.0, around.0, around.1);
        set_margins(&self.content_place, pad, above, side);
        let (least, most) = drawing.width_range(media.as_deref());
        self.card.set_range(least, most);
        self.card.has_changed();
        self.mute.set_visible(media.as_ref().is_some_and(|m| m.has_sound()));
        let muted = media.is_some_and(|m| m.is_muted());
        self.mute.set_icon_name(if muted { "audio-volume-muted-symbolic" } else { "audio-volume-high-symbolic" });
        self.mute.update_property(&[gtk::accessible::Property::Label(if muted { "Unmute" } else { "Mute" })]);
    }
}

/// One drawing of a popup.
struct Drawing<'a> {
    view: &'a PopupView,
    props: &'a Rc<PopupProps>,
    canvas: Canvas,
}

impl Drawing<'_> {
    fn pad(&self) -> f64 {
        self.props.padding.unwrap_or(20.0).max(0.0) * self.canvas.scale
    }

    fn full_bleed(&self) -> bool {
        self.props.media_full_bleed && self.view.media.borrow().is_some()
    }

    fn has_text(&self) -> bool {
        [&self.props.title, &self.props.message].into_iter().flatten().any(|t| !t.is_empty())
    }

    fn icon_uri(&self) -> Option<&str> {
        self.props.icon.as_deref().filter(|i| !i.is_empty())
    }

    fn has_header(&self) -> bool {
        self.has_text() || self.icon_uri().is_some() || self.props.buttons_inline && !self.props.buttons.is_empty()
    }

    /// Small enough to leave room for the padding and the text.
    fn media_size(&self, media: &MediaModel) -> (i32, i32) {
        let Canvas { scale, room, .. } = self.canvas;
        let inset = if self.full_bleed() { 0.0 } else { 2.0 * self.pad() };
        let text = if self.has_header() || !self.props.buttons.is_empty() { 60.0 * scale } else { 0.0 };
        let most = Size::new((room.width - inset).max(1.0) / scale, (room.height - inset - text).max(1.0) / scale);
        let size = media.box_for(most);
        (whole(size.width * scale), whole(size.height * scale))
    }

    /// A width from the sender is exact. Otherwise text-only popups wrap at a comfortable line length, and text beside
    /// media wraps to the media's width.
    fn width_range(&self, media: Option<&MediaModel>) -> (i32, i32) {
        let Canvas { scale, room, .. } = self.canvas;
        if let Some(width) = self.props.width.filter(|w| *w > 0.0) {
            let exact = whole((width.clamp(120.0, 3840.0) * scale).min(room.width));
            return (exact, exact);
        }
        let inset = if self.full_bleed() { 0.0 } else { 2.0 * self.pad() };
        let wanted = media.map_or(640.0 * scale, |m| f64::from(self.media_size(m).0) + inset);
        let most = wanted.max(240.0 * scale).min(room.width);
        (whole((240.0 * scale).min(most)), whole(most))
    }

    fn header(&self) -> gtk::Widget {
        let header = gtk::Box::new(gtk::Orientation::Horizontal, whole(12.0 * self.canvas.scale));
        let icon = self.icon_uri().map(|uri| self.icon(uri));
        if let Some(icon) = icon.as_ref().filter(|_| !self.props.icon_on_right) {
            header.append(icon);
        }
        header.append(&self.texts());
        if let Some(icon) = icon.as_ref().filter(|_| self.props.icon_on_right) {
            header.append(icon);
        }
        if self.props.buttons_inline && !self.props.buttons.is_empty() {
            header.append(&self.button_row(&self.props.buttons));
        }
        header.upcast()
    }

    fn texts(&self) -> gtk::Box {
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).valign(gtk::Align::Center).build();
        for (text, class) in [(&self.props.title, "title"), (&self.props.message, "message")] {
            let Some(text) = text.as_deref().filter(|t| !t.is_empty()) else { continue };
            let label = gtk::Label::builder().wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).css_classes([class]).build();
            self.view.clock.fill(&label, text);
            texts.append(&label);
        }
        texts
    }

    fn icon(&self, uri: &str) -> gtk::Widget {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).accessible_role(gtk::AccessibleRole::Presentation).build();
        let place = Fitted::new(&picture);
        place.set_valign(gtk::Align::Center);
        let size = whole(self.props.icon_width * self.canvas.scale).max(1);
        // no height until it is there, like the text beside it had the popup to itself
        place.set_size(size, 0);
        let (uri, there) = (uri.to_owned(), place.downgrade());
        glib::spawn_future_local(async move {
            let Some(icon) = Picture::fetch(&uri).await else { return };
            let Some(place) = there.upgrade() else { return };
            picture.set_paintable(Some(&icon.texture));
            place.set_size(size, whole((f64::from(size) * icon.aspect).min(f64::from(size))));
        });
        place.upcast()
    }

    /// At most three to a row, spread evenly: 4 is 2 + 2, 5 is 3 + 2.
    fn button_rows(&self) -> gtk::Box {
        let column = gtk::Box::new(gtk::Orientation::Vertical, whole(8.0 * self.canvas.scale));
        let mut left = &self.props.buttons[..];
        for size in row_sizes(left.len()) {
            let (row, rest) = left.split_at(size);
            column.append(&self.button_row(row));
            left = rest;
        }
        column
    }

    fn button_row(&self, buttons: &[Button]) -> gtk::Box {
        let row = gtk::Box::builder().spacing(whole(8.0 * self.canvas.scale)).valign(gtk::Align::Center).build();
        for each in buttons {
            let label = gtk::Label::builder().label(&each.label).ellipsize(gtk::pango::EllipsizeMode::End).build();
            let button = gtk::Button::builder().child(&label).css_classes(["choice"]).focusable(false).build();
            let (me, each) = (self.view.me.clone(), each.clone());
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade()
                    && let Some(f) = &*me.on_press.borrow()
                {
                    f(&each);
                }
            });
            row.append(&button);
        }
        row
    }
}

fn row_sizes(count: usize) -> impl Iterator<Item = usize> {
    let rows = count.div_ceil(3);
    (0..rows).map(move |row| count / rows + usize::from(row < count % rows))
}

fn set_margins(widget: &impl IsA<gtk::Widget>, sides: f64, top: f64, bottom: f64) {
    widget.set_margin_start(whole(sides));
    widget.set_margin_end(whole(sides));
    widget.set_margin_top(whole(top));
    widget.set_margin_bottom(whole(bottom));
}

pub fn whole(size: f64) -> i32 {
    size.round() as i32
}

fn display() -> gdk::Display {
    gdk::Display::default().expect("GTK has started")
}

/// A round button that is legible on any picture.
fn control(icon: &str, name: &str) -> gtk::Button {
    let button = gtk::Button::builder().icon_name(icon).css_classes(["control"]).focusable(false).build();
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    button
}

#[cfg(test)]
mod tests {
    #[test]
    fn buttons_spread_evenly() {
        let rows = |n| super::row_sizes(n).collect::<Vec<_>>();
        assert_eq!((rows(1), rows(3), rows(4), rows(5), rows(7)), (vec![1], vec![3], vec![2, 2], vec![3, 2], vec![3, 2, 2]));
        assert!(rows(0).is_empty());
    }
}
