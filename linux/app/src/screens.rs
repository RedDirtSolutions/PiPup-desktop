//! The displays, and how the core's boxes land on them.
//!
//! Popups are laid out in boxes whose origin is the bottom left of the work area and whose y grows upwards. Frames are on
//! the whole desktop with y growing downwards, both in the desktop's scaled units.

use crate::popup_window::{self, Kind};
use gtk::{gdk, gdk::prelude::*, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use pipup_desktop_core::{Rect, Size};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Frame {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }
    pub fn moved(self, dx: i32, dy: i32) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }
    fn overlap(self, o: Self) -> i64 {
        let side = |a: i32, al: i32, b: i32, bl: i32| i64::from(((a + al).min(b + bl) - a.max(b)).max(0));
        side(self.x, self.width, o.x, o.width) * side(self.y, self.height, o.y, o.height)
    }
}

impl From<gdk::Rectangle> for Frame {
    fn from(r: gdk::Rectangle) -> Self {
        Self::new(r.x(), r.y(), r.width(), r.height())
    }
}

#[derive(Debug, Clone)]
pub struct Screen {
    /// Survives restarts and reconnecting the display.
    pub id: String,
    pub name: String,
    pub monitor: gdk::Monitor,
    pub bounds: Frame,
    /// Without the desktop's panels.
    pub work: Frame,
}

impl Screen {
    pub fn area(&self) -> Rect {
        Rect::new(0.0, 0.0, f64::from(self.work.width), f64::from(self.work.height))
    }

    /// The whole display, panels included.
    pub fn full(&self) -> Rect {
        self.to_rect(self.bounds)
    }

    /// The top edge is exact, so that a popup which changes its height stays where it is.
    pub fn to_frame(&self, r: Rect) -> Frame {
        let whole = |v: f64| v.round() as i32;
        Frame::new(self.work.x + whole(r.x), self.work.y + self.work.height - whole(r.max_y()), whole(r.width), whole(r.height))
    }

    pub fn to_rect(&self, f: Frame) -> Rect {
        let bottom = self.work.y + self.work.height - f.y - f.height;
        Rect::new(f64::from(f.x - self.work.x), f64::from(bottom), f64::from(f.width), f64::from(f.height))
    }

    pub fn overlap(&self, frame: Frame) -> i64 {
        self.bounds.overlap(frame)
    }
}

pub struct Screens {
    kind: Kind,
    /// Sizes of the work areas, which Wayland only tells to a window that fills one.
    known: RefCell<HashMap<String, Size>>,
    /// The display the compositor puts new things on, normally the one with the pointer.
    active: RefCell<Option<String>>,
    measuring: Cell<u32>,
}

impl Screens {
    pub fn new(kind: Kind) -> Rc<Self> {
        Rc::new(Self { kind, known: RefCell::default(), active: RefCell::default(), measuring: Cell::new(0) })
    }

    /// The connected displays, main one first. Never empty while the desktop is there.
    pub fn all(&self) -> Vec<Screen> {
        let display = gdk::Display::default().expect("GTK has started");
        let monitors = display.monitors();
        let mut found: Vec<_> = (0..monitors.n_items())
            .filter_map(|i| monitors.item(i)?.downcast::<gdk::Monitor>().ok())
            .filter(|m| m.is_valid() && m.geometry().width() > 0)
            .map(|m| self.describe(m))
            .collect();
        match display.downcast_ref::<gdk4_x11::X11Display>() {
            Some(x11) => {
                let main = x11.primary_monitor();
                found.sort_by_key(|s| s.monitor != main);
            }
            // Wayland does not say which one is the main display; it normally starts the desktop's coordinates
            None => found.sort_by_key(|s| (s.bounds.x != 0 || s.bounds.y != 0, s.bounds.x, s.bounds.y)),
        }
        found
    }

    fn describe(&self, monitor: gdk::Monitor) -> Screen {
        let bounds = Frame::from(monitor.geometry());
        let text = |t: Option<glib::GString>| t.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty() && t != "Unknown" && t != "(null)");
        let connector = text(monitor.connector()).unwrap_or_default();
        let (maker, model) = (text(monitor.manufacturer()), text(monitor.model()));
        // two displays of the same model are only told apart by where they are plugged in
        let id = [maker.clone(), model.clone(), Some(connector.clone())].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let name = match model {
            Some(model) => [maker, Some(model)].into_iter().flatten().collect::<Vec<_>>().join(" "),
            None if connector.is_empty() => "Display".into(),
            None => connector,
        };
        let work = match (monitor.downcast_ref::<gdk4_x11::X11Monitor>(), self.known.borrow().get(&id)) {
            (Some(x11), _) => Frame::from(x11.workarea()),
            // where in the display it is stays unknown, but popups are placed inside it anyway
            (None, Some(size)) => Frame::new(bounds.x, bounds.y, size.width as i32, size.height as i32),
            _ => bounds,
        };
        Screen { id, name, monitor, bounds, work: if work.width > 0 && work.height > 0 { work } else { bounds } }
    }

    pub fn with_pointer(&self) -> Option<Screen> {
        let screens = self.all();
        if let Some((x, y)) = popup_window::pointer(self.kind) {
            return screens.into_iter().find(|s| s.overlap(Frame::new(x, y, 1, 1)) > 0);
        }
        let active = self.active.borrow().clone()?;
        screens.into_iter().find(|s| s.id == active)
    }

    /// Whether [`Self::measure`] has told enough to place a popup, on the display with the pointer if `by_pointer`.
    pub fn is_measured(&self, by_pointer: bool) -> bool {
        let all = self.all();
        let known = self.known.borrow();
        self.kind != Kind::Layer || all.iter().all(|s| known.contains_key(&s.id)) && !(by_pointer && all.len() > 1)
    }

    /// Learns the work areas and the active display, then calls `done`. Takes a moment on Wayland.
    pub fn measure(self: &Rc<Self>, done: impl Fn() + 'static) {
        if self.kind != Kind::Layer {
            return done();
        }
        let turn = self.measuring.get() + 1;
        self.measuring.set(turn);
        let probes: Rc<RefCell<Vec<gtk::Window>>> = Rc::default();
        let left = Rc::new(Cell::new(0_usize));
        let done = Rc::new(done);
        let finish = {
            let (me, probes, done) = (self.clone(), probes.clone(), done.clone());
            Rc::new(move || {
                let probes = std::mem::take(&mut *probes.borrow_mut());
                if probes.is_empty() {
                    return;
                }
                probes.iter().for_each(gtk::Window::destroy);
                if me.measuring.get() == turn {
                    done();
                }
            })
        };
        let answered = {
            let (left, finish) = (left.clone(), finish.clone());
            move || {
                left.set(left.get().saturating_sub(1));
                if left.get() == 0 {
                    // not from inside the window's own signal
                    let finish = finish.clone();
                    glib::idle_add_local_once(move || finish());
                }
            }
        };
        for screen in self.all() {
            let probe = probe(Some(&screen.monitor));
            let (me, answered, told) = (self.clone(), answered.clone(), Cell::new(false));
            if let Some(surface) = probe.surface() {
                surface.connect_layout(move |_, width, height| {
                    if width > 1 && height > 1 && !told.replace(true) {
                        me.known.borrow_mut().insert(screen.id.clone(), Size::new(f64::from(width), f64::from(height)));
                        answered();
                    }
                });
            }
            probes.borrow_mut().push(probe);
        }
        let anywhere = probe(None);
        if let Some(surface) = anywhere.surface() {
            let (me, answered, told) = (self.clone(), answered, Cell::new(false));
            surface.connect_enter_monitor(move |_, monitor| {
                if !told.replace(true) {
                    me.active.replace(Some(me.describe(monitor.clone()).id));
                    answered();
                }
            });
        }
        probes.borrow_mut().push(anywhere);
        left.set(probes.borrow().len());
        let probes: Vec<_> = probes.borrow().clone();
        probes.iter().for_each(gtk::Window::present);
        // a compositor that does not answer must not keep a popup from showing
        glib::timeout_add_local_once(Duration::from_millis(200), move || finish());
    }
}

/// An invisible window that fills the work area.
fn probe(monitor: Option<&gdk::Monitor>) -> gtk::Window {
    let window = gtk::Window::builder().decorated(false).title("PiPup-desktop").can_target(false).css_classes(["popup"]).build();
    window.init_layer_shell();
    window.set_namespace(Some("pipup-desktop-measure"));
    window.set_layer(Layer::Background);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_monitor(monitor);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    WidgetExt::realize(&window);
    window
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_counts_shared_ground_only() {
        let screen = Frame::new(0, 0, 100, 100);
        assert_eq!(screen.overlap(Frame::new(90, 90, 20, 20)), 100);
        assert_eq!(screen.overlap(Frame::new(100, 0, 20, 20)), 0);
        assert_eq!(screen.overlap(Frame::new(-500, -500, 20, 20)), 0);
    }
}
