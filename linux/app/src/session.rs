//! Whether someone could see a popup: display on, session unlocked and in front.

use crate::{discovery::system_bus, display::Display, popup_window::Kind, preferences::test_suite};
use gtk::{gio, gio::prelude::*, glib};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

pub struct Session {
    me: Weak<Self>,
    display: OnceCell<Display>,
    login: RefCell<Option<gio::DBusProxy>>,
    savers: RefCell<Vec<gio::DBusProxy>>,
    is_dreaming: Cell<bool>,
    last: Cell<Option<(bool, bool)>>,
    on_change: Box<dyn Fn(bool, bool)>,
}

/// Desktops offer one of these, or none.
const SAVERS: [(&str, &str); 4] = [
    ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
    ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver"),
    ("org.cinnamon.ScreenSaver", "/org/cinnamon/ScreenSaver"),
    ("org.mate.ScreenSaver", "/org/mate/ScreenSaver"),
];

impl Session {
    /// `changed` gets: on, and showing a screen saver.
    pub fn new(kind: Kind, changed: impl Fn(bool, bool) + 'static) -> Rc<Self> {
        let made = Rc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            display: OnceCell::new(),
            login: RefCell::default(),
            savers: RefCell::default(),
            is_dreaming: Cell::default(),
            last: Cell::default(),
            on_change: Box::new(changed),
        });
        let me = made.me.clone();
        let _ = made.display.set(Display::new(kind, move || _ = me.upgrade().inspect(|me| me.report())));
        made
    }

    pub fn display(&self) -> &Display {
        self.display.get().expect("set right after it is made")
    }

    pub fn start(&self) {
        let Some(me) = self.me.upgrade() else { return };
        glib::spawn_future_local(async move {
            // a test has a desktop of its own, but the login is that of whoever runs it
            if test_suite().is_none() {
                _ = system_bus().await; // so that the app stays when that bus ends
                let login =
                    proxy(gio::BusType::System, "org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session");
                if let Some(login) = login.await {
                    let there = me.me.clone();
                    login.connect_local("g-properties-changed", false, move |_| {
                        _ = there.upgrade().inspect(|me| me.report());
                        None
                    });
                    me.login.replace(Some(login));
                }
            }
            for (name, path) in SAVERS {
                let Some(saver) = proxy(gio::BusType::Session, name, path, name).await else { continue };
                let there = me.me.clone();
                saver.connect_local("g-signal", false, move |values| {
                    let (signal, details) = (values[2].get::<String>().ok()?, values[3].get::<glib::Variant>().ok()?);
                    if let (Some(me), "ActiveChanged", Some((active,))) = (there.upgrade(), signal.as_str(), details.get::<(bool,)>()) {
                        me.is_dreaming.set(active);
                        me.report();
                    }
                    None
                });
                me.savers.borrow_mut().push(saver);
            }
            me.report();
        });
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.login.borrow().as_ref()?.cached_property(name)?.get()
    }

    /// Ends a running screen saver. It cannot get past a locked screen.
    pub fn end_screen_saver(&self) {
        if !self.is_dreaming.get() || self.flag("LockedHint") == Some(true) {
            return;
        }
        for saver in self.savers.borrow().iter() {
            saver.call("SetActive", Some(&(false,).to_variant()), gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE, |_| {});
        }
    }

    fn report(&self) {
        let on = self.display().is_on() && self.flag("LockedHint") != Some(true) && self.flag("Active") != Some(false);
        let now = (on, self.is_dreaming.get());
        if self.last.replace(Some(now)) != Some(now) {
            (self.on_change)(now.0, now.1);
        }
    }
}

/// None when nobody answers to that name. Never starts anything.
async fn proxy(bus: gio::BusType, name: &str, path: &str, interface: &str) -> Option<gio::DBusProxy> {
    let made = gio::DBusProxy::for_bus_future(bus, gio::DBusProxyFlags::DO_NOT_AUTO_START, None, name, path, interface).await;
    made.ok().filter(|p| p.name_owner().is_some())
}
