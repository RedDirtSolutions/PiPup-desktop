//! A window without a frame that floats over everything, on every workspace, and never becomes the active one: typing
//! always stays in the app in use.
//!
//! Linux has no single way to ask for that. Compositors with layer-shell have a layer for it. Everywhere else it is an
//! X11 window that manages itself, which on Wayland goes through XWayland.

use crate::screens::{Frame, Screen};
use gtk::{cairo, gdk, gdk::prelude::*, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{cell::Cell, cell::OnceCell, env, rc::Rc};
use wayland_client::{Connection as Wayland, Dispatch, QueueHandle, globals::GlobalListContents, protocol::wl_registry};
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt, PropMode, StackMode},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Layer,
    X11,
    /// Neither is there. Popups are ordinary windows, wherever the desktop puts them.
    Plain,
}

impl Kind {
    /// Has to be called before GTK starts, because it decides which display GTK connects to.
    pub fn choose() -> Self {
        let wanted = env::var("GDK_BACKEND").unwrap_or_default();
        let has = |name: &str| env::var_os(name).is_some_and(|v| !v.is_empty());
        if !wanted.starts_with("x11") && has("WAYLAND_DISPLAY") && offers_layers() {
            return Self::Layer;
        }
        if has("DISPLAY") && !wanted.starts_with("wayland") {
            gdk::set_allowed_backends("x11");
            return Self::X11;
        }
        Self::Plain
    }
}

struct Globals;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Globals {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Wayland, _: &QueueHandle<Self>) {}
}

fn offers_layers() -> bool {
    let Ok(connection) = Wayland::connect_to_env() else { return false };
    let Ok((globals, _queue)) = wayland_client::globals::registry_queue_init::<Globals>(&connection) else { return false };
    globals.contents().with_list(|list| list.iter().any(|g| g.interface == "zwlr_layer_shell_v1"))
}

thread_local! {
    static X11: OnceCell<Option<(Rc<RustConnection>, u32)>> = const { OnceCell::new() };
}

/// A connection beside GTK's, which has no way to move a window, and the root window.
pub fn x11() -> Option<(Rc<RustConnection>, u32)> {
    X11.with(|x| {
        x.get_or_init(|| {
            let (connection, screen) = RustConnection::connect(None).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            Some((Rc::new(connection), root))
        })
        .clone()
    })
}

/// Pixels in one of GTK's units.
pub fn x11_scale() -> i32 {
    let monitors = gdk::Display::default().map(|d| d.monitors());
    monitors.and_then(|m| m.item(0)?.downcast::<gdk::Monitor>().ok()).map_or(1, |m| m.scale_factor())
}

/// Where the pointer is, if the desktop tells. XWayland only knows where it last was over an X11 window.
pub fn pointer(kind: Kind) -> Option<(i32, i32)> {
    if kind != Kind::X11 {
        return None;
    }
    let (connection, root) = x11()?;
    let at = connection.query_pointer(root).ok()?.reply().ok()?;
    let scale = x11_scale();
    Some((i32::from(at.root_x) / scale, i32::from(at.root_y) / scale))
}

pub struct PopupWindow {
    kind: Kind,
    window: gtk::Window,
    click_through: Rc<Cell<bool>>,
    frame: Rc<Cell<Frame>>,
    monitor: Cell<Option<glib::WeakRef<gdk::Monitor>>>,
}

impl PopupWindow {
    /// Invisible until [`Self::reveal`]. It is always exactly as big as `child` wants to be.
    pub fn new(kind: Kind, child: &impl IsA<gtk::Widget>) -> Self {
        let window =
            gtk::Window::builder().decorated(false).resizable(false).focusable(false).title("PiPup-desktop popup").css_classes(["popup"]).build();
        window.set_child(Some(child));
        if kind == Kind::Layer {
            window.init_layer_shell();
            window.set_namespace(Some("pipup-desktop"));
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
        }
        WidgetExt::realize(&window);
        let made = Self { kind, window, click_through: Rc::default(), frame: Rc::default(), monitor: Cell::default() };
        if let Some(id) = made.x11_id() {
            made.manage_itself(id);
        }
        if let Some(surface) = made.window.surface() {
            // GTK starts over with the shape of the window whenever its size changes
            let (through, frame) = (made.click_through.clone(), made.frame.clone());
            let id = made.x11_id();
            surface.connect_layout(move |surface, _, _| {
                shape(surface, through.get());
                if let Some(id) = id {
                    move_x11(id, frame.get(), false);
                }
            });
        }
        made
    }

    pub fn widget(&self) -> &gtk::Window {
        &self.window
    }

    fn x11_id(&self) -> Option<u32> {
        Some(self.window.surface()?.downcast_ref::<gdk4_x11::X11Surface>()?.xid() as u32)
    }

    /// Keeps the window manager's hands off: no frame, no focus, no place in lists of windows.
    fn manage_itself(&self, id: u32) {
        let Some((connection, _)) = x11() else { return };
        // the window has to be known to the server before another connection can name it
        gdk::Display::default().inspect(gdk::Display::sync);
        let _ = connection.change_window_attributes(id, &ChangeWindowAttributesAux::new().override_redirect(1));
        let atom = |name: &str| connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        if let (Some(kind), Some(notification)) = (atom("_NET_WM_WINDOW_TYPE"), atom("_NET_WM_WINDOW_TYPE_NOTIFICATION")) {
            let _ = connection.change_property32(PropMode::REPLACE, id, kind, AtomEnum::ATOM, &[notification]);
        }
        let _ = connection.sync();
    }

    /// `covers_panels` is for popups that take the whole display.
    pub fn place(&self, frame: Frame, screen: &Screen, covers_panels: bool) {
        self.frame.set(frame);
        match self.kind {
            Kind::Layer => {
                let there = self.monitor.take();
                if there.as_ref().and_then(glib::WeakRef::upgrade).as_ref() != Some(&screen.monitor) {
                    self.window.set_monitor(Some(&screen.monitor));
                }
                self.monitor.set(Some(screen.monitor.downgrade()));
                let from = if covers_panels { screen.bounds } else { screen.work };
                self.window.set_exclusive_zone(if covers_panels { -1 } else { 0 });
                self.window.set_margin(Edge::Left, frame.x - from.x);
                self.window.set_margin(Edge::Top, frame.y - from.y);
            }
            Kind::X11 => {
                if let Some(id) = self.x11_id() {
                    move_x11(id, frame, false);
                }
            }
            Kind::Plain => {}
        }
    }

    /// In front of the other popups.
    pub fn reveal(&self) {
        self.window.set_visible(true);
        if let Some(id) = self.x11_id() {
            gdk::Display::default().inspect(gdk::Display::sync);
            // Luna only follows moves from here on, and the server tells nobody about a move to the same place
            let frame = self.frame.get();
            move_x11(id, Frame { y: frame.y + 1, ..frame }, false);
            move_x11(id, frame, true);
        }
    }

    pub fn set_click_through(&self, on: bool) {
        self.click_through.set(on);
        if let Some(surface) = self.window.surface() {
            shape(&surface, on);
        }
    }

    pub fn is_click_through(&self) -> bool {
        self.click_through.get()
    }

    /// Asked from the display server where it can be, so that tests see what is really there.
    pub fn is_on_top(&self) -> bool {
        match self.kind {
            Kind::Layer => self.window.is_layer_window() && self.window.layer() == Layer::Overlay,
            Kind::X11 => self.x11_id().is_some_and(|id| {
                let attributes = x11().and_then(|(c, _)| c.get_window_attributes(id).ok()?.reply().ok());
                attributes.is_some_and(|a| a.override_redirect)
            }),
            Kind::Plain => false,
        }
    }

    /// Where the window is now, with the size it has now.
    pub fn frame(&self) -> Frame {
        let asked = Frame { width: self.window.width(), height: self.window.height(), ..self.frame.get() };
        let measured = || {
            let (id, (connection, root)) = (self.x11_id()?, x11()?);
            let (size, at) = (connection.get_geometry(id).ok()?, connection.translate_coordinates(id, root, 0, 0).ok()?);
            let (size, at, scale) = (size.reply().ok()?, at.reply().ok()?, x11_scale());
            let units = |pixels: i32| (f64::from(pixels) / f64::from(scale)).round() as i32;
            Some(Frame::new(units(at.dst_x.into()), units(at.dst_y.into()), units(size.width.into()), units(size.height.into())))
        };
        measured().unwrap_or(asked)
    }

    pub fn close(&self) {
        self.window.destroy();
    }
}

fn shape(surface: &gdk::Surface, click_through: bool) {
    // without a shape of its own a window takes every click
    surface.set_input_region(click_through.then(cairo::Region::create).as_ref());
    surface.queue_render();
}

fn move_x11(id: u32, to: Frame, raise: bool) {
    let Some((connection, _)) = x11() else { return };
    let scale = x11_scale();
    let mut change = ConfigureWindowAux::new().x(to.x * scale).y(to.y * scale);
    if raise {
        change = change.stack_mode(StackMode::ABOVE);
    }
    let _ = connection.configure_window(id, &change);
    let _ = connection.flush();
}
