//! Popups from Home Assistant on a Linux desktop.

mod controls;
mod discovery;
mod display;
mod escape;
mod fitted;
mod media;
mod menu;
mod model;
mod open_at_login;
mod panel;
mod pictures;
mod popup_time;
mod popup_view;
mod popup_window;
mod popup_windows;
mod preferences;
mod screens;
mod session;
mod settings;
mod setup;
mod sounds;
mod style;
mod surroundings;
#[cfg(debug_assertions)]
mod test_hooks;
mod tray;
mod volume;
mod web;
mod web_engine;

use adw::prelude::*;
use gtk::{gio, glib};
use model::AppModel;
use std::{
    cell::{OnceCell, RefCell},
    env, fs,
    ops::ControlFlow,
    rc::Rc,
    time::Duration,
};
use tray::Tray;

pub const APP_ID: &str = "au.com.reddirtsolutions.pipupdesktop";

thread_local! {
    static MODEL: OnceCell<Rc<AppModel>> = const { OnceCell::new() };
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    /// The settings or the set-up window, whichever is open.
    static WINDOW: RefCell<Option<glib::WeakRef<adw::Window>>> = const { RefCell::new(None) };
}

fn main() -> glib::ExitCode {
    // SAFETY: this is the first thing the app does, so there are no other threads
    unsafe { web_engine::prepare() };
    let kind = popup_window::Kind::choose();
    #[cfg(debug_assertions)]
    if preferences::test_suite().is_some() {
        test_hooks::prepare(kind);
    }
    // opening the app again hands its command line to the copy that is running; a test must not reach a real one
    let id = preferences::test_suite().map_or(APP_ID.into(), |suite| format!("{APP_ID}.{}", suite.replace('-', "_")));
    let app = adw::Application::builder().application_id(id).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    glib::set_application_name("PiPup-desktop");
    let option = |name: &str, about: &str| app.add_main_option(name, 0.into(), glib::OptionFlags::NONE, glib::OptionArg::None, about, None);
    option("background", "Start without a window");
    option("dismiss", "Close all popups; useful for a keyboard shortcut");
    option("quit", "End the copy that is running");
    option("version", "Show the version");
    app.connect_handle_local_options(|app, options| {
        if options.contains("version") {
            println!("PiPup-desktop {}", model::VERSION);
            return ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        let is_for_another = options.contains("quit") || options.contains("dismiss");
        if is_for_another && !(app.register(gio::Cancellable::NONE).is_ok() && app.is_remote()) {
            // nothing is running, so there is nothing to do
            return ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        ControlFlow::Continue(())
    });
    app.connect_startup(move |app| {
        // this may be a copy that was only asked to end another
        if env::args().any(|a| a == "--quit" || a == "--dismiss") {
            return;
        }
        style::prepare();
        let model = AppModel::new(kind);
        // it lives in the tray, with or without a window
        std::mem::forget(app.hold());
        MODEL.with(|m| _ = m.set(model.clone()));
        TRAY.with(|t| t.replace(Some(Tray::new(&model))));
        open_at_login::refresh();
        glib::spawn_future_local(async move { model.start().await });
    });
    app.connect_command_line(|_, command| {
        let options = command.options_dict();
        let Some(model) = MODEL.with(|m| m.get().cloned()) else { return glib::ExitCode::SUCCESS };
        if options.contains("quit") {
            quit();
        } else if options.contains("dismiss") {
            model.dismiss_all();
        } else if !options.contains("background") && (command.is_remote() || preferences::test_suite().is_none()) {
            show_settings(&model, None);
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}

/// The settings, or set-up as long as that has not been done.
pub fn show_settings(model: &Rc<AppModel>, token: Option<&str>) {
    let open = WINDOW.with(|w| w.borrow().as_ref().and_then(glib::WeakRef::upgrade)).filter(|w| w.is_visible());
    let window = open.unwrap_or_else(|| {
        let made = if model.preferences.get(|p| p.did_set_up) { settings::window(model) } else { setup::window(model) };
        made.set_application(gio::Application::default().and_downcast::<gtk::Application>().as_ref());
        WINDOW.with(|w| w.replace(Some(made.downgrade())));
        made
    });
    if let Some(token) = token {
        window.set_startup_id(token);
    }
    window.present();
}

pub fn quit() {
    let Some(model) = MODEL.with(|m| m.get().cloned()) else { return };
    TRAY.with(|t| t.replace(None));
    model.dismiss_all();
    model.stop();
    if preferences::test_suite().is_some() {
        let _ = fs::remove_dir_all(model.preferences.folder());
    }
    // popups fade out first
    glib::timeout_add_local_once(Duration::from_millis(250), || _ = gio::Application::default().inspect(gio::Application::quit));
}
