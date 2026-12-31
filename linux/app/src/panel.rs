//! One popup in its window: where it is, how it moves, and dragging it.

use crate::{
    popup_time::Countdown,
    popup_view::PopupView,
    popup_window::{Kind, PopupWindow},
    screens::{Frame, Screen, Screens},
};
use gtk::{gdk, glib, prelude::*};
use pipup_desktop_core::{Placement, PopupEntry};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

const DRAG_THRESHOLD: f64 = 4.0;
/// Too little to see, but GTK stops drawing a window that is fully transparent, and its picture is still needed.
const UNSEEN: f64 = 0.005;

pub struct Panel {
    me: Weak<Self>,
    pub key: String,
    kind: Kind,
    screens: Rc<Screens>,
    window: PopupWindow,
    pub view: Rc<PopupView>,
    pub entry: RefCell<Option<PopupEntry>>,
    pub countdown: Cell<Option<Countdown>>,
    /// Set once someone has dragged this popup; it then no longer takes part in stacks.
    pub placement: RefCell<Option<Placement>>,
    pub screen: RefCell<String>,
    /// Where the popup is, or is gliding to.
    pub target: Cell<Option<Frame>>,
    frame: Cell<Frame>,
    alpha: Cell<f64>,
    shown: Cell<bool>,
    closed: Cell<bool>,
    /// Goes up with every motion, which ends the one before.
    motion: Cell<u32>,
    drag: RefCell<Option<Drag>>,
    on_drop: RefCell<Option<Rc<dyn Fn()>>>,
}

/// While a popup is dragged its window stays where it is, unseen, and a picture of it follows the pointer. Pointer
/// positions are relative to the window they happen in, so a window that moves along gets its own movement back and
/// shakes.
struct Drag {
    from: Frame,
    picture: Option<PopupWindow>,
}

impl Panel {
    pub fn new(key: &str, kind: Kind, screens: Rc<Screens>) -> Rc<Self> {
        let view = PopupView::new();
        let window = PopupWindow::new(kind, view.widget());
        let made = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            key: key.into(),
            kind,
            screens,
            window,
            view,
            entry: RefCell::default(),
            countdown: Cell::default(),
            placement: RefCell::default(),
            screen: RefCell::default(),
            target: Cell::default(),
            frame: Cell::default(),
            alpha: Cell::new(1.0),
            shown: Cell::default(),
            closed: Cell::default(),
            motion: Cell::default(),
            drag: RefCell::default(),
            on_drop: RefCell::default(),
        });
        made.listen();
        made
    }

    pub fn window(&self) -> &PopupWindow {
        &self.window
    }

    pub fn connect_dropped(&self, f: impl Fn() + 'static) {
        self.on_drop.replace(Some(Rc::new(f)));
    }

    /// Escape leaves popups without a time limit, such as an overlay that stays all day: they would keep the key from
    /// every other app for as long as they are there.
    pub fn answers_escape(&self) -> bool {
        self.entry.borrow().as_ref().is_some_and(|e| !e.props.indefinite()) && !self.window.is_click_through()
    }

    pub fn covers_screen(&self) -> bool {
        self.entry.borrow().as_ref().is_some_and(|e| e.props.covers_screen())
    }

    pub fn resting_alpha(&self) -> f64 {
        self.entry.borrow().as_ref().and_then(|e| e.props.opacity).unwrap_or(1.0).clamp(0.0, 1.0)
    }

    pub fn alpha(&self) -> f64 {
        self.alpha.get()
    }

    pub fn set_alpha(&self, alpha: f64) {
        self.alpha.set(alpha);
        let unseen = self.drag.borrow().as_ref().is_some_and(|d| d.picture.is_some());
        self.window.widget().set_opacity(if unseen { UNSEEN } else { alpha });
    }

    pub fn is_shown(&self) -> bool {
        self.shown.get()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.borrow().as_ref().is_some_and(|d| d.picture.is_some())
    }

    /// Where it was last put.
    pub fn frame(&self) -> Frame {
        self.frame.get()
    }

    fn display(&self) -> Option<Screen> {
        let id = self.screen.borrow();
        let all = self.screens.all();
        all.iter().find(|s| s.id == *id).or(all.first()).cloned()
    }

    pub fn set_frame(&self, frame: Frame) {
        self.frame.set(frame);
        if let Some(screen) = self.display() {
            self.window.place(frame, &screen, self.covers_screen() && self.placement.borrow().is_none());
        }
    }

    /// In front of the other popups, without taking the keyboard.
    pub fn reveal(&self) {
        self.shown.set(true);
        self.window.reveal();
    }

    pub fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        self.stop_moving();
        self.drop_picture();
        self.window.close();
        self.view.close();
    }

    pub fn stop_moving(&self) {
        self.motion.set(self.motion.get() + 1);
    }

    /// Calls `step` with 0 to 1 on every frame. A newer motion takes over from this one.
    pub fn animate(&self, seconds: f64, ease: fn(f64) -> f64, step: impl Fn(&Self, f64) + 'static, done: impl Fn(&Self) + 'static) {
        self.stop_moving();
        let (turn, start) = (self.motion.get(), Instant::now());
        let me = self.me.clone();
        let advance = Rc::new(move |now: f64| {
            let Some(me) = me.upgrade().filter(|me| me.motion.get() == turn) else { return glib::ControlFlow::Break };
            step(&me, ease(now));
            if now < 1.0 {
                return glib::ControlFlow::Continue;
            }
            me.stop_moving();
            done(&me);
            glib::ControlFlow::Break
        });
        let on_frame = advance.clone();
        self.window.widget().add_tick_callback(move |_, _| on_frame((start.elapsed().as_secs_f64() / seconds).min(1.0)));
        // a display that is off asks for no frames, and a popup that has run out still has to go
        glib::timeout_add_local_once(Duration::from_secs_f64(seconds + 0.25), move || _ = advance(1.0));
    }

    // Dragging works from anywhere on the popup, buttons and video included.

    fn listen(self: &Rc<Self>) {
        let gesture = gtk::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let me = self.me.clone();
        gesture.connect_drag_begin(move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.drop_picture();
                me.drag.replace(Some(Drag { from: me.window.frame(), picture: None }));
            }
        });
        let me = self.me.clone();
        gesture.connect_drag_update(move |gesture, dx, dy| {
            let Some(me) = me.upgrade() else { return };
            if !me.is_dragging() && dx.hypot(dy) > DRAG_THRESHOLD {
                // a button that loses the pointer does not count the press as a click
                gesture.set_state(gtk::EventSequenceState::Claimed);
                me.stop_moving();
                me.lift();
            }
            me.drag_to(dx, dy);
        });
        let me = self.me.clone();
        gesture.connect_drag_end(move |_, dx, dy| {
            if let Some(me) = me.upgrade() {
                me.drag_to(dx, dy);
                me.let_go();
            }
        });
        let me = self.me.clone();
        gesture.connect_cancel(move |_, _| _ = me.upgrade().inspect(|me| me.let_go()));
        self.view.widget().add_controller(gesture);
    }

    fn lift(&self) {
        let picture = gtk::Picture::for_paintable(&gtk::WidgetPaintable::new(Some(self.view.widget())));
        picture.set_can_shrink(false);
        let window = PopupWindow::new(self.kind, &picture);
        window.widget().set_opacity(self.resting_alpha());
        window.set_click_through(true);
        let Some(screen) = self.display() else { return };
        window.place(self.window.frame(), &screen, false);
        window.reveal();
        if let Some(drag) = &mut *self.drag.borrow_mut() {
            drag.picture = Some(window);
        }
        self.set_alpha(self.resting_alpha());
    }

    fn drag_to(&self, dx: f64, dy: f64) {
        let drag = self.drag.borrow();
        let Some(Drag { from, picture: Some(picture) }) = &*drag else { return };
        let to = from.moved(dx.round() as i32, dy.round() as i32);
        self.frame.set(to);
        let screens = self.screens.all();
        if let Some(screen) = screens.iter().max_by_key(|s| s.overlap(to)) {
            picture.place(to, screen, false);
        }
    }

    fn let_go(&self) {
        if !self.is_dragging() {
            self.drag.take();
            return;
        }
        self.target.set(None);
        // the picture stays until the window has arrived under it
        let picture = self.drag.borrow_mut().take().and_then(|d| d.picture);
        let on_drop = self.on_drop.borrow().clone();
        if let Some(f) = on_drop {
            f();
        }
        self.window.widget().set_opacity(UNSEEN);
        let me = self.me.clone();
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            if let Some(me) = me.upgrade().filter(|me| !me.is_dragging()) {
                me.set_alpha(me.alpha.get());
            }
            glib::timeout_add_local_once(Duration::from_millis(40), move || _ = picture.inspect(PopupWindow::close));
        });
    }

    fn drop_picture(&self) {
        if let Some(picture) = self.drag.take().and_then(|d| d.picture) {
            picture.close();
        }
    }
}
