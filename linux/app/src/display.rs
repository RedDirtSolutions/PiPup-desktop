//! Turning the display off and on. Every kind of desktop has its own way, and some have none.

use crate::popup_window::Kind;
use gtk::{gio, gio::prelude::*, glib};
use std::{
    env,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output::WlOutput, wl_registry},
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
};
use x11rb::{
    connection::Connection as _,
    protocol::dpms::{ConnectionExt as _, DPMSMode},
    rust_connection::RustConnection,
};

pub struct Display(Way);

enum Way {
    /// Sway, Hyprland, labwc and others.
    Outputs(Outputs),
    Gnome(gio::DBusProxy),
    /// KDE has a protocol of its own, and a program that speaks it.
    Kde(Rc<std::cell::Cell<bool>>),
    X11(Box<RustConnection>),
    None,
}

const MUTTER: &str = "org.gnome.Mutter.DisplayConfig";

impl Display {
    /// `changed` is called when the display went off or came on, where the desktop says so.
    pub fn new(kind: Kind, changed: impl Fn() + 'static) -> Self {
        let changed: Rc<dyn Fn()> = Rc::new(changed);
        let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_lowercase();
        Self(if env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(outputs) = Outputs::connect(changed.clone()) {
                Way::Outputs(outputs)
            } else if desktop.contains("kde") && glib::find_program_in_path("kscreen-doctor").is_some() {
                Way::Kde(Rc::new(true.into()))
            } else {
                Self::gnome(changed).map_or(Way::None, Way::Gnome)
            }
        } else if let Some(proxy) = Self::gnome(changed) {
            Way::Gnome(proxy)
        } else if kind == Kind::X11 {
            Self::x11().map_or(Way::None, |c| Way::X11(Box::new(c)))
        } else {
            Way::None
        })
    }

    fn gnome(changed: Rc<dyn Fn()>) -> Option<gio::DBusProxy> {
        let flags = gio::DBusProxyFlags::DO_NOT_AUTO_START;
        let proxy = gio::DBusProxy::for_bus_sync(
            gio::BusType::Session,
            flags,
            None,
            MUTTER,
            "/org/gnome/Mutter/DisplayConfig",
            MUTTER,
            gio::Cancellable::NONE,
        );
        let proxy = proxy.ok().filter(|p| p.name_owner().is_some() && p.cached_property("PowerSaveMode").is_some())?;
        proxy.connect_local("g-properties-changed", false, move |_| {
            changed();
            None
        });
        Some(proxy)
    }

    fn x11() -> Option<RustConnection> {
        let (connection, _) = RustConnection::connect(None).ok()?;
        let able = connection.dpms_capable().ok()?.reply().ok()?.capable;
        able.then_some(connection)
    }

    pub fn is_possible(&self) -> bool {
        !matches!(self.0, Way::None)
    }

    pub fn is_on(&self) -> bool {
        match &self.0 {
            Way::Outputs(outputs) => outputs.is_on(),
            // 0 is on, -1 is unknown
            Way::Gnome(proxy) => proxy.cached_property("PowerSaveMode").and_then(|v| v.get::<i32>()).is_none_or(|mode| mode <= 0),
            Way::Kde(on) => on.get(),
            Way::X11(connection) => {
                let info = connection.dpms_info().ok().and_then(|i| i.reply().ok());
                info.is_none_or(|i| !i.state || i.power_level == DPMSMode::ON)
            }
            Way::None => true,
        }
    }

    /// Returns whether the display got there.
    pub async fn set(&self, on: bool) -> bool {
        match &self.0 {
            Way::Outputs(outputs) => outputs.set(on),
            Way::Gnome(proxy) => {
                let mode = glib::Variant::from_variant(&(if on { 0_i32 } else { 3 }).to_variant());
                let ask = (MUTTER, "PowerSaveMode", mode).to_variant();
                let _ = proxy.call_future("org.freedesktop.DBus.Properties.Set", Some(&ask), gio::DBusCallFlags::NONE, 3000).await;
            }
            Way::Kde(is_on) => {
                let command = ["kscreen-doctor", "--dpms", if on { "on" } else { "off" }].map(std::ffi::OsStr::new);
                let done = gio::Subprocess::newv(&command, gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE);
                if let Ok(done) = done
                    && done.wait_check_future().await.is_ok()
                {
                    is_on.set(on);
                }
            }
            Way::X11(connection) => {
                let _ = connection.dpms_enable();
                let _ = connection.dpms_force_level(if on { DPMSMode::ON } else { DPMSMode::OFF });
                let _ = connection.flush();
            }
            Way::None => return on,
        }
        for _ in 0..30 {
            if self.is_on() == on {
                return true;
            }
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        false
    }
}

/// A connection of its own, because GTK's does not know this protocol.
struct Outputs {
    connection: Connection,
    known: Arc<Mutex<Vec<Output>>>,
}

struct Output {
    name: u32,
    power: ZwlrOutputPowerV1,
    is_on: Option<bool>,
}

struct Listener {
    manager: ZwlrOutputPowerManagerV1,
    known: Arc<Mutex<Vec<Output>>>,
    changed: UnboundedSender<()>,
}

fn lock(known: &Mutex<Vec<Output>>) -> MutexGuard<'_, Vec<Output>> {
    known.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Outputs {
    fn connect(changed: Rc<dyn Fn()>) -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Listener>(&connection).ok()?;
        let handle = queue.handle();
        let manager = globals.bind(&handle, 1..=1, ()).ok()?;
        let known = Arc::new(Mutex::new(vec![]));
        let (tell, mut heard) = unbounded_channel();
        let mut listener = Listener { manager, known: known.clone(), changed: tell };
        for global in globals.contents().clone_list().iter().filter(|g| g.interface == "wl_output") {
            listener.add(globals.registry(), global.name, &handle);
        }
        queue.roundtrip(&mut listener).ok()?;
        std::thread::spawn(move || while queue.blocking_dispatch(&mut listener).is_ok() {});
        glib::spawn_future_local(async move {
            while heard.recv().await.is_some() {
                changed();
            }
        });
        Some(Self { connection, known })
    }

    /// One display that is on is enough to see a popup.
    fn is_on(&self) -> bool {
        let known = lock(&self.known);
        known.is_empty() || known.iter().any(|o| o.is_on != Some(false))
    }

    fn set(&self, on: bool) {
        for output in lock(&self.known).iter().filter(|o| o.is_on != Some(on)) {
            output.power.set_mode(if on { Mode::On } else { Mode::Off });
        }
        let _ = self.connection.flush();
    }
}

impl Listener {
    fn add(&self, registry: &wl_registry::WlRegistry, name: u32, handle: &QueueHandle<Self>) {
        let output: WlOutput = registry.bind(name, 1, handle, ());
        let power = self.manager.get_output_power(&output, handle, ());
        lock(&self.known).push(Output { name, power, is_on: None });
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Listener {
    fn event(
        me: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, .. } if interface == "wl_output" => me.add(registry, name, handle),
            wl_registry::Event::GlobalRemove { name } => lock(&me.known).retain(|o| o.name != name),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for Listener {
    fn event(me: &mut Self, power: &ZwlrOutputPowerV1, event: zwlr_output_power_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        let mut known = lock(&me.known);
        match event {
            zwlr_output_power_v1::Event::Mode { mode } => {
                if let Some(output) = known.iter_mut().find(|o| o.power.id() == power.id()) {
                    output.is_on = Some(mode.into_result().is_ok_and(|m| m == Mode::On));
                }
            }
            // another program has taken over this display
            zwlr_output_power_v1::Event::Failed => known.retain(|o| o.power.id() != power.id()),
            _ => return,
        }
        let _ = me.changed.send(());
    }
}

delegate_noop!(Listener: ignore ZwlrOutputPowerManagerV1);
delegate_noop!(Listener: ignore WlOutput);
