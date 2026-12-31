//! Closing popups with Escape, without having the keyboard.
//!
//! Only X11 lets an app borrow a key. While it is borrowed no other app sees Escape, so that is only the case while
//! there is something to close. On Wayland people choose a shortcut of their own for `pipup-desktop --dismiss`.

use crate::popup_window::Kind;
use gtk::glib;
use std::{cell::Cell, env, rc::Rc, sync::Arc};
use tokio::sync::mpsc::unbounded_channel;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{ConnectionExt, GrabMode, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, ModMask},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

pub struct EscapeKey {
    keyboard: Option<Keyboard>,
    claimed: Cell<bool>,
}

struct Keyboard {
    connection: Arc<RustConnection>,
    root: u32,
    key: u8,
}

/// Caps Lock and Num Lock count as modifiers, and must not make a difference.
const LOCKS: [u16; 4] = [0, 2, 16, 18];

impl EscapeKey {
    pub fn new(kind: Kind, pressed: impl Fn() + 'static) -> Rc<Self> {
        let keyboard = Self::is_possible(kind).then(Keyboard::connect).flatten();
        if let Some(keyboard) = &keyboard {
            let (tell, mut heard) = unbounded_channel();
            let connection = keyboard.connection.clone();
            std::thread::spawn(move || {
                while let Ok(event) = connection.wait_for_event() {
                    if matches!(event, Event::KeyPress(_)) && tell.send(()).is_err() {
                        return;
                    }
                }
            });
            glib::spawn_future_local(async move {
                while heard.recv().await.is_some() {
                    pressed();
                }
            });
        }
        Rc::new(Self { keyboard, claimed: Cell::default() })
    }

    /// X11 apps under Wayland only get keys while one of them is in use.
    pub fn is_possible(kind: Kind) -> bool {
        kind == Kind::X11 && env::var_os("WAYLAND_DISPLAY").is_none()
    }

    pub fn is_claimed(&self) -> bool {
        self.claimed.get()
    }

    pub fn claim(&self, wanted: bool) {
        let Some(keyboard) = &self.keyboard else { return };
        if wanted != self.claimed.get() {
            self.claimed.set(if wanted { keyboard.grab() } else { !keyboard.release() });
        }
    }

    /// Presses the real key.
    pub fn simulate_press(&self) {
        if let Some(Keyboard { connection, root, key }) = &self.keyboard {
            for kind in [KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
                let _ = connection.xtest_fake_input(kind, *key, 0, *root, 0, 0, 0);
            }
            let _ = connection.flush();
        }
    }
}

impl Keyboard {
    fn connect() -> Option<Self> {
        const ESCAPE: u32 = 0xff1b;
        let (connection, screen) = RustConnection::connect(None).ok()?;
        let setup = connection.setup();
        let (root, first, last) = (setup.roots.get(screen)?.root, setup.min_keycode, setup.max_keycode);
        let map = connection.get_keyboard_mapping(first, last - first + 1).ok()?.reply().ok()?;
        let row = map.keysyms.chunks(map.keysyms_per_keycode.max(1).into()).position(|symbols| symbols.contains(&ESCAPE))?;
        Some(Self { key: first + u8::try_from(row).ok()?, connection: Arc::new(connection), root })
    }

    /// False when another app has the key already.
    fn grab(&self) -> bool {
        let asked = LOCKS.map(|locks| self.connection.grab_key(false, self.root, ModMask::from(locks), self.key, GrabMode::ASYNC, GrabMode::ASYNC));
        asked.into_iter().all(|a| a.is_ok_and(|a| a.check().is_ok()))
    }

    fn release(&self) -> bool {
        self.connection.ungrab_key(self.key, self.root, ModMask::ANY).is_ok_and(|a| a.check().is_ok())
    }
}
