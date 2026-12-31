//! Extra requests for the window tests: where popups are, and clicks and drags on them. Only in debug builds started
//! with PIPUP_TEST_SUITE. Distances are in GTK's units and y grows upwards, as in the Mac app.

use crate::{
    model::AppModel,
    panel::Panel,
    popup_window::{Kind, x11, x11_scale},
    preferences::{Look, test_suite},
    screens::Frame,
};
use gtk::{glib, prelude::*};
use pipup_desktop_core::{Rect, Reply, Request, now, scale};
use serde_json::{Value, json};
use std::{
    cell::{OnceCell, RefCell},
    env,
    rc::Rc,
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_pointer::ButtonState, wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use x11rb::{
    protocol::{
        xproto::{BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, MOTION_NOTIFY_EVENT},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

pub async fn handle(request: &Request, model: &AppModel) -> Option<Reply> {
    let what = request.path.strip_prefix("/test/").filter(|_| test_suite().is_some())?;
    let number = |key| request.query(key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let on = |key| request.query(key).map(|v| v == "true");
    let (windows, preferences) = (&model.windows, &model.preferences);
    let panel = windows.panels().into_iter().find(|p| Some(p.key.as_str()) == request.query("key"));
    match what {
        "windows" => {
            let screens = windows.screens.all();
            let Some(first) = screens.first() else { return Some(Reply::text(500, "no display")) };
            let area = first.area();
            let scale = scale(area.size()) * preferences.get(|p| p.size_factor);
            let shown: Vec<_> = windows.panels().iter().map(|p| describe(p, model)).collect();
            return Some(Reply::json(200, &json!({"area": flat(area), "scale": scale, "windows": shown, "escape": windows.escape.is_claimed()})));
        }
        "drag" | "click" => {
            let Some(panel) = panel else { return Some(Reply::text(404, "no window")) };
            let (left, top) = hidden_origin(model.kind).await;
            let start = (panel.frame().x + left + number("x") as i32, panel.frame().y + top + number("y") as i32);
            if let Err(problem) = drag(start, number("dx") as i32, -number("dy") as i32).await {
                return Some(Reply::text(500, &problem));
            }
        }
        "escape" => {
            windows.escape.simulate_press();
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        "set" => preferences.change(|p| {
            p.escape_dismisses = on("escape").unwrap_or(p.escape_dismisses);
            p.mute_all = on("mute").unwrap_or(p.mute_all);
            if let Some(allowed) = on("control") {
                (p.allow_volume, p.allow_display, p.allow_apps, p.allow_playback) = (allowed, allowed, allowed, allowed);
            }
        }),
        "sounds" => return Some(Reply::json(200, &json!({"log": model.sounds.log(), "speaking": model.sounds.is_speaking()}))),
        "hover" => _ = panel.inspect(|p| p.view.set_hovered(on("inside") == Some(true))),
        "button" => {
            let label = request.query("label").unwrap_or_default();
            let found = gtk::Window::list_toplevels().into_iter().find_map(|w| find_button(&w, label));
            let Some(button) = found else { return Some(Reply::text(404, "no such button")) };
            if on("press") == Some(true) {
                button.emit_clicked();
            }
        }
        "reset" => model.reset_placements(),
        "size" => preferences.change(|p| p.size_factor = number("factor")),
        "look" => preferences.change(|p| p.look = if request.query("look") == Some("classic") { Look::Classic } else { Look::Native }),
        "quit" => {
            glib::timeout_add_local_once(Duration::from_millis(100), crate::quit); // after the answer has left
        }
        _ => return Some(Reply::text(404, "unknown test request")),
    }
    Some(Reply::text(200, "ok"))
}

/// Only one that someone could see.
fn find_button(within: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    let button = within.downcast_ref::<gtk::Button>().filter(|b| b.is_mapped() && b.label().is_some_and(|l| l == label));
    if let Some(button) = button {
        return Some(button.clone());
    }
    std::iter::successors(within.first_child(), gtk::Widget::next_sibling).find_map(|child| find_button(&child, label))
}

fn describe(panel: &Panel, model: &AppModel) -> Value {
    let id = panel.screen.borrow().clone();
    let screens = model.windows.screens.all();
    let frame = screens.iter().find(|s| s.id == id).or(screens.first()).map_or(Rect::default(), |s| s.to_rect(panel.frame()));
    let mut shown = json!({
        "key": panel.key, "frame": flat(frame), "alpha": panel.alpha(), "topmost": panel.window().is_on_top(), "visible": panel.is_shown(),
        "moved": panel.placement.borrow().is_some(), "clickThrough": panel.window().is_click_through(), "allSpaces": panel.window().is_on_top(),
        "clock": panel.view.clock.text(), "countdown": panel.countdown.get().is_some(), "handle": panel.window().widget().as_ptr() as u64,
    });
    if let Some(media) = panel.view.media() {
        let size = media.picture_size().unwrap_or_default();
        shown["media"] = json!({
            "playing": media.is_playing(), "problem": media.problem().unwrap_or_default(), "muted": media.is_muted(),
            "width": size.width, "height": size.height, "picture": media.has_picture(), "poster": media.has_poster(),
        });
    }
    shown
}

fn flat(r: Rect) -> [f64; 4] {
    [r.x, r.y, r.width, r.height]
}

/// A pointer for the tests, so only in a desktop made for them. Everything it could hit there is ours.
enum Pointer {
    Wayland {
        queue: RefCell<EventQueue<Ignore>>,
        device: ZwlrVirtualPointerV1,
    },
    /// X11 windows get theirs from the X server: sway takes the pointer away from them in the middle of a drag.
    X11(Rc<RustConnection>, u32),
}

struct Ignore;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Ignore {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Ignore: ignore WlSeat);
delegate_noop!(Ignore: ZwlrVirtualPointerManagerV1);
delegate_noop!(Ignore: ZwlrVirtualPointerV1);

thread_local! {
    static POINTER: OnceCell<Option<Rc<Pointer>>> = const { OnceCell::new() };
}

/// Plugs the pointer in, before anything looks for one.
pub fn prepare(kind: Kind) {
    if env::var_os("PIPUP_PRIVATE_DESKTOP").is_some() {
        let made = if kind == Kind::X11 { x11().map(|(connection, root)| Pointer::X11(connection, root)) } else { Pointer::wayland() };
        POINTER.with(|p| _ = p.set(made.map(Rc::new)));
    }
}

impl Pointer {
    fn wayland() -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Ignore>(&connection).ok()?;
        let handle = queue.handle();
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
        let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
        let device = manager.create_virtual_pointer(Some(&seat), &handle, ());
        queue.roundtrip(&mut Ignore).ok()?;
        Some(Self::Wayland { queue: RefCell::new(queue), device })
    }

    fn go(&self, (x, y): (i32, i32), (width, height): (i32, i32)) {
        match self {
            Self::Wayland { device, .. } => device.motion_absolute(now() as u32, x as u32, y as u32, width as u32, height as u32),
            Self::X11(connection, root) => {
                let scale = x11_scale();
                let _ = connection.xtest_fake_input(MOTION_NOTIFY_EVENT, 0, 0, *root, (x * scale) as i16, (y * scale) as i16, 0);
            }
        }
        self.done();
    }

    fn press(&self, down: bool) {
        match self {
            Self::Wayland { device, .. } => {
                const LEFT: u32 = 0x110;
                device.button(now() as u32, LEFT, if down { ButtonState::Pressed } else { ButtonState::Released });
            }
            Self::X11(connection, root) => {
                let kind = if down { BUTTON_PRESS_EVENT } else { BUTTON_RELEASE_EVENT };
                let _ = connection.xtest_fake_input(kind, 1, 0, *root, 0, 0, 0);
            }
        }
        self.done();
    }

    fn done(&self) {
        match self {
            Self::Wayland { queue, device } => {
                device.frame();
                let _ = queue.borrow_mut().roundtrip(&mut Ignore);
            }
            Self::X11(connection, _) => _ = connection.sync(),
        }
    }
}

/// Where the work area starts. Wayland keeps that to itself, and nothing but the tests' pointer has to know.
async fn hidden_origin(kind: Kind) -> (i32, i32) {
    if kind != Kind::Layer {
        return (0, 0);
    }
    let ask = async { tokio::process::Command::new("swaymsg").args(["-r", "-t", "get_workspaces"]).output().await };
    let answer = crate::web::on_network(ask).await.and_then(Result::ok);
    let spaces: Value = answer.and_then(|a| serde_json::from_slice(&a.stdout).ok()).unwrap_or_default();
    let at = |key| spaces[0]["rect"][key].as_i64().unwrap_or(0) as i32;
    (at("x"), at("y"))
}

async fn drag(start: (i32, i32), dx: i32, dy: i32) -> Result<(), String> {
    let pointer = POINTER.with(|p| p.get().cloned().flatten()).ok_or("the tests need contract-tests/linux-desktop.sh to click and drag")?;
    let all = gtk::gdk::Display::default().map(|d| d.monitors());
    let monitors = all.iter().flat_map(|m| m.iter::<gtk::gdk::Monitor>()).filter_map(Result::ok).map(|m| Frame::from(m.geometry()));
    let size = monitors.fold((1, 1), |(r, b), f| (r.max(f.x + f.width), b.max(f.y + f.height)));
    let to = |step: i32| ((start.0 + dx * step / 10).clamp(0, size.0 - 1), (start.1 + dy * step / 10).clamp(0, size.1 - 1));
    let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
    // no hand arrives without moving
    pointer.go((to(0).0 - 1, to(0).1), size);
    wait(16).await;
    pointer.go(to(0), size);
    wait(30).await;
    pointer.press(true);
    wait(40).await;
    if (dx, dy) != (0, 0) {
        for step in 1..=10 {
            pointer.go(to(step), size);
            wait(16).await;
        }
    }
    pointer.press(false);
    wait(80).await;
    Ok(())
}
