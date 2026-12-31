//! The parts of a popup that change by themselves: its clock and its countdown.

use gtk::{glib, pango, prelude::*};
use pipup_desktop_core::{ClockReport, PopupClock, PopupProps, now};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

/// Counts the `{clock}` of one popup, waking only when the shown second changes.
#[derive(Default)]
pub struct ClockModel {
    clock: RefCell<Option<PopupClock>>,
    labels: RefCell<Vec<(gtk::Label, String)>>,
    /// Goes up with every report, which ends the counting for the one before.
    turn: Cell<u32>,
}

impl ClockModel {
    pub fn text(&self) -> Option<String> {
        self.clock.borrow().as_ref().map(|c| c.text(now()))
    }

    pub fn update(self: &Rc<Self>, report: Option<ClockReport>) {
        let mut clock = self.clock.borrow_mut();
        match (report, clock.as_mut()) {
            (None, _) => *clock = None,
            (Some(report), None) => *clock = Some(PopupClock::new(report, now())),
            (Some(report), Some(clock)) => clock.update(report, now()),
        }
        drop(clock);
        self.stop();
        self.show();
        self.tick();
    }

    fn tick(self: &Rc<Self>) {
        let Some(next) = self.clock.borrow().as_ref().and_then(|c| c.next_tick(now())) else { return };
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        glib::timeout_add_local_once(Duration::from_millis((next - now()).max(1) as u64), move || {
            if let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) {
                me.show();
                me.tick();
            }
        });
    }

    fn show(&self) {
        for (label, text) in &*self.labels.borrow() {
            label.set_text(&self.filled(text));
        }
    }

    pub fn stop(&self) {
        self.turn.set(self.turn.get() + 1);
    }

    pub fn clear(&self) {
        self.labels.borrow_mut().clear();
    }

    /// Puts the text in the label, and keeps the time in it up to date.
    pub fn fill(&self, label: &gtk::Label, text: &str) {
        label.set_text(&self.filled(text));
        if text.contains(PopupClock::PLACEHOLDER) {
            // keeps a counting clock from shifting the text beside it
            let even = pango::AttrList::new();
            even.insert(pango::AttrFontFeatures::new("tnum=1"));
            label.set_attributes(Some(&even));
            self.labels.borrow_mut().push((label.clone(), text.to_owned()));
        }
    }

    fn filled(&self, text: &str) -> String {
        self.text().map_or_else(|| text.to_owned(), |t| text.replace(PopupClock::PLACEHOLDER, &t))
    }
}

/// The time a popup has left, as a shrinking bar.
#[derive(Debug, Clone, Copy)]
pub struct Countdown {
    start: i64,
    seconds: f64,
}

impl Countdown {
    pub fn of(props: &PopupProps) -> Option<Self> {
        (props.show_progress && !props.indefinite()).then(|| Self { start: now(), seconds: f64::from(props.duration) })
    }

    fn left(self) -> f64 {
        (1.0 - (now() - self.start) as f64 / 1000.0 / self.seconds).clamp(0.0, 1.0)
    }

    /// Drawn in the colour of the text around it, and only as often as it gets a pixel shorter.
    pub fn bar(self, height: i32) -> gtk::Widget {
        let bar = gtk::DrawingArea::builder().content_height(height).css_classes(["countdown"]).accessible_role(gtk::AccessibleRole::Presentation);
        let bar = bar.build();
        bar.set_draw_func(move |bar, cairo, width, height| {
            let (width, height, color) = (f64::from(width), f64::from(height), bar.color());
            let (red, green, blue) = (color.red().into(), color.green().into(), color.blue().into());
            let line = |to: f64, alpha: f64| {
                cairo.set_source_rgba(red, green, blue, alpha);
                cairo.set_line_cap(gtk::cairo::LineCap::Round);
                cairo.set_line_width(height);
                cairo.move_to(height / 2.0, height / 2.0);
                cairo.line_to(to.max(height / 2.0), height / 2.0);
                let _ = cairo.stroke();
            };
            line(width - height / 2.0, 0.2);
            line(self.left() * width - height / 2.0, 1.0);
        });
        let shown = bar.downgrade();
        fn step(bar: glib::WeakRef<gtk::DrawingArea>, countdown: Countdown) {
            let Some(there) = bar.upgrade() else { return };
            there.queue_draw();
            if countdown.left() > 0.0 {
                let pixels = f64::from((there.width() * there.scale_factor()).max(100));
                let wait = Duration::from_secs_f64((countdown.seconds / pixels).clamp(0.033, 5.0));
                glib::timeout_add_local_once(wait, move || step(bar, countdown));
            }
        }
        step(shown, self);
        bar.upcast()
    }
}
