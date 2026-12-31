//! Puts popups on screen, one floating window each, stacks them and lets people drag them.

use crate::{
    escape::EscapeKey,
    media::MediaModel,
    panel::Panel,
    popup_time::Countdown,
    popup_view::Canvas,
    popup_window::Kind,
    preferences::{Look, POINTER_SCREEN, Preferences, Settings},
    screens::{Frame, Screen, Screens},
    sounds::Sounds,
};
use gtk::{gdk, prelude::*};
use pipup_desktop_core::{Button, Item, Media, Placement, PopupEntry, Presenter, Rect, RemovalReason, Size, arrange, keep, scale};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

/// What popups want from the rest of the app.
pub enum Ask {
    Close(String),
    Press(Button, String),
    /// Key, milliseconds to the first picture, and what is wrong.
    Media(String, Option<i64>, Option<String>),
    /// A popup wants to be seen although the screen saver is running.
    Wake,
}

/// Room between a popup and the edge of the screen, in the sender's pixels.
const MARGIN: f64 = 20.0;

pub struct PopupWindows {
    me: Weak<Self>,
    kind: Kind,
    preferences: Rc<Preferences>,
    pub screens: Rc<Screens>,
    pub sounds: Rc<Sounds>,
    pub escape: Rc<EscapeKey>,
    /// Stacking order, oldest first.
    panels: RefCell<Vec<Rc<Panel>>>,
    /// New popups that stay unseen until the displays have been measured.
    waiting: RefCell<Vec<Rc<Panel>>>,
    is_measuring: Cell<bool>,
    /// The displays' work areas when popups were last drawn for them.
    room: RefCell<Vec<(String, Frame)>>,
    ask: Rc<dyn Fn(Ask)>,
}

impl PopupWindows {
    pub fn new(kind: Kind, preferences: Rc<Preferences>, sounds: Rc<Sounds>, ask: impl Fn(Ask) + 'static) -> Rc<Self> {
        let made = Rc::new_cyclic(|me: &Weak<Self>| {
            let pressed = me.clone();
            let escape = EscapeKey::new(kind, move || {
                let Some(me) = pressed.upgrade() else { return };
                for panel in me.panels().iter().filter(|p| p.answers_escape()) {
                    (me.ask)(Ask::Close(panel.key.clone()));
                }
            });
            Self {
                me: me.clone(),
                kind,
                preferences: preferences.clone(),
                screens: Screens::new(kind),
                sounds,
                escape,
                panels: RefCell::default(),
                waiting: RefCell::default(),
                is_measuring: Cell::default(),
                room: RefCell::default(),
                ask: Rc::new(ask),
            }
        });
        let me = made.me.clone();
        preferences.connect_changed(move |old, new| _ = me.upgrade().inspect(|me| me.preference_changed(old, new)));
        if let Some(display) = gdk::Display::default() {
            let me = made.me.clone();
            display.monitors().connect_items_changed(move |_, _, _, _| {
                if let Some(me) = me.upgrade().filter(|me| !me.panels.borrow().is_empty()) {
                    me.measure();
                }
            });
        }
        made
    }

    pub fn panels(&self) -> Vec<Rc<Panel>> {
        self.panels.borrow().clone()
    }

    fn find(&self, key: &str) -> Option<Rc<Panel>> {
        self.panels.borrow().iter().find(|p| p.key == key).cloned()
    }

    /// Looks at the displays, so that the first popup does not have to wait for that.
    pub fn measure(&self) {
        self.is_measuring.set(true);
        let me = self.me.clone();
        self.screens.measure(move || _ = me.upgrade().inspect(|me| me.measured()));
    }

    fn measured(&self) {
        self.is_measuring.set(false);
        let waiting = self.waiting.take();
        for panel in waiting.iter().filter(|p| p.placement.borrow().is_none()) {
            self.put_on_chosen_screen(panel);
        }
        // the size of a popup depends on the room there is
        self.redraw_if_room_changed();
        for panel in waiting.iter().filter(|w| self.panels.borrow().iter().any(|p| Rc::ptr_eq(p, w))) {
            self.enter(panel);
        }
    }

    fn adopt(popup: &PopupEntry, panel: &Panel) {
        panel.entry.replace(Some(popup.clone()));
        panel.countdown.set(Countdown::of(&popup.props));
        panel.view.clock.update(popup.props.clock);
    }

    /// Updates stay silent, except when there is something new to say.
    fn speak_if_new(&self, popup: &PopupEntry, panel: &Panel) {
        let before = panel.entry.borrow().as_ref().and_then(|e| e.props.tts.clone());
        if popup.props.tts != before {
            self.sounds.speak(popup.props.tts.as_deref(), popup.props.tts_language.as_deref(), &popup.key);
        }
    }

    fn claim_escape(&self) {
        let wanted = self.preferences.get(|p| p.escape_dismisses);
        self.escape.claim(wanted && self.panels.borrow().iter().any(|p| p.answers_escape()));
    }

    // Placing

    /// Forget where popups were dragged and line them up again.
    pub fn reset_placements(&self) {
        self.preferences.change(|p| p.placements.clear());
        for panel in self.panels() {
            if panel.placement.take().is_some() {
                self.put_on_chosen_screen(&panel);
            }
        }
        self.redraw_all();
    }

    fn dropped(&self, panel: &Panel) {
        let screens = self.screens.all();
        let frame = panel.frame();
        let Some(target) = screens.iter().max_by_key(|s| s.overlap(frame)).filter(|s| s.overlap(frame) > 0).or(screens.first()) else { return };
        let size = wanted(panel);
        let at = target.to_rect(frame);
        let place = Rect::new(at.x, at.max_y() - size.height, size.width, size.height);
        let placement = Placement::of(keep(place, target.area()), target.area(), target.id.clone());
        panel.placement.replace(Some(placement.clone()));
        // popups without an id share one slot, so there is nothing to remember them by
        if !panel.key.is_empty() {
            self.preferences.change(|p| {
                if p.remember_placements {
                    p.placements.insert(panel.key.clone(), placement);
                }
            });
        }
        if panel.screen.replace(target.id.clone()) != target.id {
            self.draw(panel);
        }
        self.arrange();
    }

    fn chosen_screen(&self) -> Option<Screen> {
        let wanted = self.preferences.get(|p| p.screen.clone());
        if wanted == POINTER_SCREEN
            && let Some(screen) = self.screens.with_pointer()
        {
            return Some(screen);
        }
        let mut screens = self.screens.all();
        let chosen = screens.iter().position(|s| s.id == wanted).unwrap_or(0);
        (!screens.is_empty()).then(|| screens.swap_remove(chosen))
    }

    fn put_on_chosen_screen(&self, panel: &Panel) {
        if let Some(screen) = self.chosen_screen() {
            panel.screen.replace(screen.id);
        }
    }

    fn screen_of(&self, panel: &Panel) -> Option<Screen> {
        let id = panel.screen.borrow().clone();
        self.screens.all().into_iter().find(|s| s.id == id).or_else(|| self.chosen_screen())
    }

    fn scale_on(&self, screen: &Screen) -> f64 {
        scale(screen.area().size()) * self.preferences.get(|p| p.size_factor)
    }

    fn arrange(&self) {
        self.claim_escape();
        let mut groups: Vec<(Screen, Vec<Rc<Panel>>)> = vec![];
        for panel in self.panels().into_iter().filter(|p| !p.is_dragging()) {
            let Some(screen) = self.screen_of(&panel) else { return };
            match groups.iter_mut().find(|(s, _)| s.id == screen.id) {
                Some((_, group)) => group.push(panel),
                None => groups.push((screen, vec![panel])),
            }
        }
        for (screen, group) in groups {
            let mut lined = vec![];
            for panel in &group {
                let Some(props) = panel.entry.borrow().as_ref().map(|e| e.props.clone()) else { continue };
                let size = wanted(panel);
                let placement = panel.placement.borrow().clone();
                if let Some(placement) = placement {
                    self.move_to(panel, screen.to_frame(placement.frame(size, screen.area())));
                } else if props.covers_screen() {
                    let full = screen.full();
                    let middle = Rect::new(full.mid_x() - size.width / 2.0, full.mid_y() - size.height / 2.0, size.width, size.height);
                    self.move_to(panel, screen.to_frame(middle));
                } else {
                    lined.push(Item { key: panel.key.clone(), size, position: props.position, axis: props.stack_axis() });
                }
            }
            let frames = arrange(&lined, screen.area(), self.scale_on(&screen));
            for panel in &group {
                if let Some(frame) = frames.get(&panel.key) {
                    self.move_to(panel, screen.to_frame(*frame));
                }
            }
        }
    }

    /// Popups already on screen glide to a new place; a changed size applies at once.
    fn move_to(&self, panel: &Panel, to: Frame) {
        if panel.target.get() == Some(to) {
            return;
        }
        let from = panel.frame();
        let glide = panel.is_shown() && (from.width, from.height) == (to.width, to.height) && from != to && animations();
        panel.target.set(Some(to));
        if glide {
            // takes over from a popup that is still fading in
            let (alpha, rest) = (panel.alpha(), panel.resting_alpha());
            let step = move |panel: &Panel, t| {
                panel.set_frame(between(from, to, t));
                panel.set_alpha(alpha + (rest - alpha) * t);
            };
            return panel.animate(0.2, ease_both, step, |_| {});
        }
        if panel.is_shown() {
            panel.stop_moving();
            panel.set_alpha(panel.resting_alpha());
        }
        panel.set_frame(to);
    }

    // Drawing

    /// Settings changes apply to popups already on screen.
    fn preference_changed(&self, old: &Settings, new: &Settings) {
        if old.mute_all != new.mute_all {
            if new.mute_all {
                self.sounds.stop_all();
            }
            for media in self.panels().iter().filter_map(|p| p.view.media()) {
                media.follow(new.mute_all);
            }
        }
        if old.screen != new.screen {
            for panel in self.panels().iter().filter(|p| p.placement.borrow().is_none()) {
                self.put_on_chosen_screen(panel);
            }
        }
        if (old.size_factor, old.look, &old.screen) != (new.size_factor, new.look, &new.screen) {
            self.redraw_all();
        }
        if old.escape_dismisses != new.escape_dismisses {
            self.claim_escape();
        }
    }

    fn redraw_if_room_changed(&self) {
        let now: Vec<_> = self.screens.all().into_iter().map(|s| (s.id, s.work)).collect();
        if self.room.replace(now.clone()) != now {
            self.redraw_all();
        } else {
            self.arrange();
        }
    }

    fn redraw_all(&self) {
        for panel in self.panels() {
            self.draw(&panel);
        }
        self.arrange();
    }

    fn draw(&self, panel: &Panel) {
        let Some(popup) = panel.entry.borrow().clone() else { return };
        let Some(screen) = self.screen_of(panel) else { return };
        let scale = self.scale_on(&screen);
        self.prepare_media(panel, popup.props.media.as_ref());
        panel.window().set_click_through(!popup.props.touch && popup.props.buttons.is_empty());
        let area = screen.area();
        let room = if popup.props.covers_screen() {
            screen.full().size()
        } else {
            Size::new(area.width - 2.0 * MARGIN * scale, area.height - 2.0 * MARGIN * scale)
        };
        let look = self.preferences.get(|p| p.look);
        panel.view.draw(&popup.props, Canvas { scale, look, room }, panel.countdown.get());
    }

    /// Keeps a stream that is already running when only the text around it changed.
    fn prepare_media(&self, panel: &Panel, media: Option<&Media>) {
        if panel.view.media().as_ref().map(|m| &m.media) == media {
            return;
        }
        let made = media.map(|media| {
            let (ask, key) = (self.ask.clone(), panel.key.clone());
            let report = move |first_frame, problem| ask(Ask::Media(key.clone(), first_frame, problem));
            MediaModel::new(media.clone(), self.preferences.get(|p| p.mute_all), report)
        });
        panel.view.set_media(made.clone());
        if let Some(media) = made {
            media.start();
        }
    }

    // Animation

    fn animation_for(&self, panel: &Panel) -> Animation {
        let asked = panel.entry.borrow().as_ref().and_then(|e| e.props.animation.as_deref().map(str::to_ascii_lowercase));
        let asked = match asked.as_deref() {
            Some("none") => Animation::None,
            Some("fade") => Animation::Fade,
            Some("slide_left") => Animation::Slide(-1, 0),
            Some("slide_right") => Animation::Slide(1, 0),
            Some("slide_top") => Animation::Slide(0, -1),
            Some("slide_bottom") => Animation::Slide(0, 1),
            _ => self.usual_animation(),
        };
        if animations() || asked == Animation::None { asked } else { Animation::Fade }
    }

    fn usual_animation(&self) -> Animation {
        if self.preferences.get(|p| p.look) == Look::Native { Animation::Fade } else { Animation::None }
    }

    fn enter(&self, panel: &Panel) {
        let animation = self.animation_for(panel);
        let rest = panel.frame();
        let away = animation.away(rest);
        let alpha = panel.resting_alpha();
        let first = match animation {
            Animation::None => alpha,
            Animation::Fade => 0.0,
            Animation::Slide(..) => 0.6 * alpha,
        };
        panel.set_alpha(first);
        panel.set_frame(away);
        panel.reveal();
        if animation != Animation::None {
            let step = move |panel: &Panel, t| {
                panel.set_alpha(first + (alpha - first) * t);
                panel.set_frame(between(away, rest, t));
            };
            panel.animate(0.22, ease_out, step, |_| {});
        }
    }

    fn leave(&self, panel: &Rc<Panel>, animation: Animation) {
        self.panels.borrow_mut().retain(|p| !Rc::ptr_eq(p, panel));
        panel.window().set_click_through(true);
        panel.view.stop();
        if animation == Animation::None || !panel.is_shown() {
            return panel.close();
        }
        let from = panel.frame();
        let to = animation.away(from);
        let alpha = panel.alpha();
        let step = move |panel: &Panel, t| {
            panel.set_alpha(alpha * (1.0 - t));
            panel.set_frame(between(from, to, t));
        };
        // the window lives on in this closure until it has faded out
        let last = panel.clone();
        panel.animate(0.18, |t| t * t, step, move |_| last.close());
    }
}

impl Presenter for PopupWindows {
    fn show(&self, popup: &PopupEntry) {
        if let Some(old) = self.find(&popup.key) {
            self.leave(&old, Animation::None);
        }
        if popup.props.dismiss_screensaver {
            (self.ask)(Ask::Wake);
        }
        let panel = Panel::new(&popup.key, self.kind, self.screens.clone());
        Self::adopt(popup, &panel);
        let (me, dropped) = (self.me.clone(), Rc::downgrade(&panel));
        panel.connect_dropped(move || {
            if let (Some(me), Some(panel)) = (me.upgrade(), dropped.upgrade()) {
                me.dropped(&panel);
            }
        });
        // the content changed size by itself, e.g. because a picture arrived
        let me = self.me.clone();
        panel.view.widget().connect_resized(move || _ = me.upgrade().inspect(|me| me.arrange()));
        let (ask, key) = (self.ask.clone(), popup.key.clone());
        panel.view.connect_close(move || ask(Ask::Close(key.clone())));
        let (ask, key) = (self.ask.clone(), popup.key.clone());
        panel.view.connect_pressed(move |button| ask(Ask::Press(button.clone(), key.clone())));
        let saved = self.preferences.get(|p| p.placements.get(&popup.key).filter(|_| p.remember_placements).cloned());
        let saved = saved.filter(|s| !popup.props.covers_screen() && self.screens.all().iter().any(|screen| screen.id == s.screen));
        match &saved {
            Some(saved) => _ = panel.screen.replace(saved.screen.clone()),
            None => self.put_on_chosen_screen(&panel),
        }
        panel.placement.replace(saved);
        let is_first = self.panels.borrow().is_empty();
        let by_pointer = self.preferences.get(|p| p.screen == POINTER_SCREEN);
        let must_wait = self.is_measuring.get() && !self.screens.is_measured(false) || is_first && !self.screens.is_measured(by_pointer);
        self.panels.borrow_mut().push(panel.clone());
        self.draw(&panel);
        self.arrange();
        self.sounds.announce(&popup.props, &popup.key);
        if must_wait {
            self.waiting.borrow_mut().push(panel);
        } else {
            self.enter(&panel);
        }
        if is_first {
            // the desktop's bars may have changed since the last popup
            self.measure();
        }
    }

    fn redraw(&self, popup: &PopupEntry) {
        let Some(panel) = self.find(&popup.key) else { return self.show(popup) };
        self.speak_if_new(popup, &panel);
        Self::adopt(popup, &panel);
        self.draw(&panel);
        panel.stop_moving();
        panel.target.set(None);
        panel.set_alpha(panel.resting_alpha());
        self.arrange();
    }

    fn refresh(&self, popup: &PopupEntry) {
        let Some(panel) = self.find(&popup.key) else { return };
        self.speak_if_new(popup, &panel);
        Self::adopt(popup, &panel);
        if panel.countdown.get().is_some() {
            self.draw(&panel);
        }
        self.claim_escape();
    }

    fn remove(&self, popup: &PopupEntry, reason: RemovalReason) {
        let Some(panel) = self.find(&popup.key) else { return };
        if matches!(reason, RemovalReason::Closed | RemovalReason::Button) {
            self.sounds.stop(&popup.key);
        }
        // the sender's animation belongs to a popup running out; anything else goes at once
        let animation = if reason == RemovalReason::Expired { self.animation_for(&panel) } else { self.usual_animation() };
        self.leave(&panel, animation);
        self.arrange();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Animation {
    None,
    Fade,
    /// Comes from, and leaves to, the named side.
    Slide(i32, i32),
}

impl Animation {
    fn away(self, frame: Frame) -> Frame {
        match self {
            Self::Slide(x, y) => frame.moved(x * frame.width, y * frame.height),
            _ => frame,
        }
    }
}

fn wanted(panel: &Panel) -> Size {
    let (width, height) = panel.view.widget().wanted();
    Size::new(width.into(), height.into())
}

fn animations() -> bool {
    gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations())
}

fn between(a: Frame, b: Frame, t: f64) -> Frame {
    let mix = |from: i32, to: i32| from + (f64::from(to - from) * t).round() as i32;
    Frame { x: mix(a.x, b.x), y: mix(a.y, b.y), ..b }
}

fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_both(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}
