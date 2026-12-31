//! The settings window.

use crate::{
    APP_ID, discovery,
    escape::EscapeKey,
    menu,
    model::{AppModel, Connection, VERSION},
    open_at_login,
    preferences::{Look, MAIN_SCREEN, POINTER_SCREEN, Settings},
    sounds::{self, Voice},
};
use adw::prelude::*;
use gtk::{glib, pango};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

type Read = fn(&Settings) -> bool;

struct Rows {
    model: Rc<AppModel>,
    /// Set while the rows take over a setting, so that they do not write it back.
    is_filling: Cell<bool>,
    switches: Vec<(adw::SwitchRow, Read)>,
    name: adw::EntryRow,
    screen: adw::ComboRow,
    screens: RefCell<Vec<String>>,
    look: adw::ComboRow,
    size: gtk::Scale,
    reset: gtk::Button,
    chime: adw::ComboRow,
    chimes: Vec<(String, String)>,
    chime_volume: gtk::Scale,
    voice: adw::ComboRow,
    voices: RefCell<Vec<Voice>>,
    voice_volume: gtk::Scale,
    heard: Vec<gtk::Widget>,
    status: Status,
    address: adw::ActionRow,
    forget: gtk::Button,
}

pub fn window(model: &Rc<AppModel>) -> adw::Window {
    let page = adw::PreferencesPage::new();
    let mut switches: Vec<(adw::SwitchRow, Read)> = vec![];
    let mut switch = |title: &str, about: &str, read: Read, write: fn(&mut Settings, bool)| {
        let row = switch_row(title, about);
        let preferences = model.preferences.clone();
        row.connect_active_notify(move |row| preferences.change(|p| write(p, row.is_active())));
        switches.push((row.clone(), read));
        row
    };

    let general = group(&page, "General", None);
    let name = name_row(model);
    general.add(&name);
    general.add(&login_row(open_at_login::is_on(), true));

    let popups = group(&page, "Popups", None);
    let screen = combo_row("Show popups on", "", &[]);
    popups.add(&screen);
    let look = combo_row("Style", "Classic looks like the TV app.", &["System", "Classic"]);
    popups.add(&look);
    let size = scale(50.0, 200.0, 10.0);
    size.set_draw_value(true);
    size.set_value_pos(gtk::PositionType::Left);
    size.set_format_value_func(|_, value| format!("{value:.0}%"));
    popups.add(&scale_row("Size", &size));
    popups.add(&switch(
        "Remember where I move popups",
        "Drag a popup to move it. The next popup of the same kind opens where you left it.",
        |p| p.remember_placements,
        |p, on| p.remember_placements = on,
    ));
    let reset = gtk::Button::with_label("Return to their places");
    popups.add(&button_row("Moved popups", "", &reset));
    if EscapeKey::is_possible(model.kind) {
        popups.add(&switch(
            "Close popups with Escape",
            "While a popup is showing, Escape closes it instead of reaching the app you are using. Popups without a time limit stay.",
            |p| p.escape_dismisses,
            |p, on| p.escape_dismisses = on,
        ));
    } else {
        let row = adw::ActionRow::builder().title("Close popups with a key").subtitle_selectable(true).build();
        let program = open_at_login::program();
        let program = if program.starts_with("/usr/bin") { "pipup-desktop".into() } else { format!("\"{}\"", program.display()) };
        row.set_use_markup(false);
        row.set_subtitle(&format!("Add a shortcut in your desktop’s keyboard settings that runs: {program} --dismiss"));
        popups.add(&row);
    }
    let test = gtk::Button::with_label("Show test popup");
    popups.add(&button_row("Try it out", "", &test));

    let sound = group(&page, "Sound", None);
    sound.add(&switch("Mute all popups", "", |p| p.mute_all, |p, on| p.mute_all = on));
    let chimes = sounds::chimes();
    let names: Vec<_> = ["PiPup-desktop"].into_iter().chain(chimes.iter().map(|c| c.0.as_str())).collect();
    let chime = combo_row("Chime", "", &names);
    chime.set_enable_search(true);
    chime.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string")));
    let chime_volume = scale(0.0, 100.0, 5.0);
    let voice = combo_row("Voice", "", &["System voice"]);
    voice.set_enable_search(true);
    voice.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string")));
    let voice_volume = scale(0.0, 100.0, 5.0);
    let (chime_row, voice_row) = (scale_row("Chime volume", &chime_volume), scale_row("Voice volume", &voice_volume));
    let heard: Vec<gtk::Widget> = vec![chime.clone().upcast(), chime_row.upcast(), voice.clone().upcast(), voice_row.upcast()];
    for row in &heard {
        sound.add(row);
    }

    let note = "After a change, reload this PC in Home Assistant’s PiPup integration so its controls appear or disappear there.";
    let control = group(&page, "Home Assistant may control", Some(note));
    control.add(&switch("Volume", "", |p| p.allow_volume, |p, on| p.allow_volume = on));
    control.add(&switch("Playback in other apps", "", |p| p.allow_playback, |p, on| p.allow_playback = on));
    let can_display = model.session.display().is_possible();
    let about = if can_display {
        "Turn it off and on. Some laptops go to sleep when their display is off, and then cannot be reached."
    } else {
        "This desktop does not let apps turn the display off and on."
    };
    let display = switch("Display", about, |p| p.allow_display, |p, on| p.allow_display = on);
    display.set_sensitive(can_display);
    control.add(&display);
    control.add(&switch("Apps and links", "", |p| p.allow_apps, |p, on| p.allow_apps = on));

    let connection = group(&page, "Connection", None);
    let status = Status::new();
    connection.add(&status.row);
    let address = adw::ActionRow::builder().title("Address of this PC").subtitle_selectable(true).css_classes(["property"]).build();
    connection.add(&address);
    connection.add(&switch(
        "Only accept popups from Home Assistant",
        "When off, any device on your network can show popups on this PC.",
        |p| p.only_trusted,
        |p, on| p.only_trusted = on,
    ));
    let forget = gtk::Button::with_label("Forget");
    let about = "If this PC is still set up there, it reconnects within a minute. To disconnect it for good, remove it there.";
    connection.add(&button_row("Forget Home Assistant", about, &forget));

    let about = group(&page, "About", None);
    about.add(&adw::ActionRow::builder().title("PiPup-desktop").subtitle("MIT licence, © 2026 Red Dirt Solutions").build());
    about.add(&adw::ActionRow::builder().title("Version").subtitle(VERSION).css_classes(["property"]).build());

    let rows = Rc::new(Rows {
        model: model.clone(),
        is_filling: Cell::new(true),
        switches,
        name,
        screen,
        screens: RefCell::default(),
        look,
        size,
        reset,
        chime,
        chimes,
        chime_volume,
        voice,
        voices: RefCell::default(),
        voice_volume,
        heard,
        status,
        address,
        forget,
    });
    rows.fill_screens();
    rows.fill();
    rows.is_filling.set(false);
    rows.connect(&test);

    let window = shell("PiPup-desktop settings", &page, 620, 760);
    window.1.pack_end(&menu::button(model));
    let window = window.0;
    let there = rows.clone();
    let listener: Rc<dyn Fn()> = Rc::new(move || there.fill());
    model.connect_changed(&listener);
    let there = Rc::downgrade(&rows);
    let id = model.preferences.connect_changed(move |_, _| _ = there.upgrade().inspect(|rows| rows.fill()));
    // the listeners live as long as the window
    let kept = RefCell::new(Some((rows, listener)));
    window.connect_close_request(move |_| {
        if let Some((rows, _)) = kept.take() {
            rows.model.preferences.disconnect(id);
        }
        glib::Propagation::Proceed
    });
    window
}

impl Rows {
    /// Runs `act` when the person changes something, not when the window does.
    fn when_changed(self: &Rc<Self>, act: impl Fn(&Self) + 'static) -> impl Fn() + 'static {
        let me = Rc::downgrade(self);
        move || _ = me.upgrade().filter(|me| !me.is_filling.get()).inspect(|me| act(me))
    }

    fn connect(self: &Rc<Self>, test: &gtk::Button) {
        let changed = self.when_changed(|me| {
            if let Some(id) = me.screens.borrow().get(me.screen.selected() as usize).cloned() {
                me.model.preferences.change(|p| p.screen = id);
            }
        });
        self.screen.connect_selected_notify(move |_| changed());
        let changed = self.when_changed(|me| {
            let look = if me.look.selected() == 1 { Look::Classic } else { Look::Native };
            me.model.preferences.change(|p| p.look = look);
        });
        self.look.connect_selected_notify(move |_| changed());
        let changed = self.when_changed(|me| me.model.preferences.change(|p| p.size_factor = (me.size.value() / 10.0).round() / 10.0));
        self.size.connect_value_changed(move |_| changed());

        let changed = self.when_changed(|me| {
            let chosen = (me.chime.selected() as usize).checked_sub(1).and_then(|i| me.chimes.get(i)).map(|c| c.1.clone());
            me.model.preferences.change(|p| p.chime = chosen);
            me.model.sounds.play_chime();
        });
        self.chime.connect_selected_notify(move |_| changed());
        let changed = self.when_changed(|me| {
            let chosen = (me.voice.selected() as usize).checked_sub(1).and_then(|i| me.voices.borrow().get(i).cloned());
            me.model.preferences.change(|p| p.voice = chosen);
            me.speak_sample();
        });
        self.voice.connect_selected_notify(move |_| changed());
        self.connect_volume(&self.chime_volume, |p, v| p.sound_volume = v, |me| me.model.sounds.play_chime());
        self.connect_volume(&self.voice_volume, |p, v| p.speech_volume = v, Self::speak_sample);

        let model = self.model.clone();
        self.reset.connect_clicked(move |_| model.reset_placements());
        let model = self.model.clone();
        test.connect_clicked(move |_| model.show_test());
        let device = self.model.device.clone();
        self.forget.connect_clicked(move |button| {
            let ask = adw::AlertDialog::new(Some("Forget Home Assistant?"), Some("Popups stop until it connects again."));
            ask.add_responses(&[("cancel", "Cancel"), ("forget", "Forget")]);
            ask.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
            ask.set_default_response(Some("cancel"));
            ask.set_close_response("cancel");
            let device = device.clone();
            ask.connect_response(Some("forget"), move |_, _| device.forget_pairing());
            ask.present(Some(button));
        });

        // plugging in a display while the window is open
        if let Some(display) = gtk::gdk::Display::default() {
            let me = Rc::downgrade(self);
            display.monitors().connect_items_changed(move |_, _, _, _| {
                let me = me.clone();
                glib::idle_add_local_once(move || _ = me.upgrade().inspect(|me| me.fill_screens()));
            });
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = sounds::voices().await;
            _ = me.upgrade().inspect(|me| me.fill_voices(found));
        });
    }

    /// Lets the person hear the volume once they leave the slider alone.
    fn connect_volume(self: &Rc<Self>, slider: &gtk::Scale, write: fn(&mut Settings, f64), sample: fn(&Self)) {
        let waiting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let me = Rc::downgrade(self);
        slider.connect_value_changed(move |slider| {
            let Some(rows) = me.upgrade().filter(|me| !me.is_filling.get()) else { return };
            rows.model.preferences.change(|p| write(p, slider.value() / 100.0));
            _ = waiting.take().map(glib::SourceId::remove);
            let (done, me) = (waiting.clone(), me.clone());
            waiting.replace(Some(glib::timeout_add_local_once(Duration::from_millis(350), move || {
                done.replace(None);
                _ = me.upgrade().inspect(|me| sample(me));
            })));
        });
    }

    fn speak_sample(&self) {
        self.model.sounds.speak(Some("Someone is at the front door"), None, "");
    }

    fn fill(&self) {
        let was_filling = self.is_filling.replace(true);
        let model = &self.model;
        let p = model.preferences.get(Settings::clone);
        for (row, read) in &self.switches {
            row.set_active(read(&p));
        }
        if !self.name.shows_apply_button() || self.name.text().trim().is_empty() {
            self.name.set_text(&p.device_name);
        }
        self.look.set_selected(u32::from(p.look == Look::Classic));
        self.size.set_value((p.size_factor * 100.0).round());
        let position = |index: Option<usize>| index.map_or(0, |i| i as u32 + 1);
        self.chime.set_selected(position(self.chimes.iter().position(|c| Some(&c.1) == p.chime.as_ref())));
        self.voice.set_selected(position(self.voices.borrow().iter().position(|v| Some(v) == p.voice.as_ref())));
        self.chime_volume.set_value(p.sound_volume * 100.0);
        self.voice_volume.set_value(p.speech_volume * 100.0);
        for row in &self.heard {
            row.set_sensitive(!p.mute_all);
        }
        self.reset.set_sensitive(!p.placements.is_empty() || model.windows.panels().iter().any(|w| w.placement.borrow().is_some()));
        self.forget.set_sensitive(model.device.is_paired());
        self.status.show(model);
        let addresses = discovery::addresses();
        self.address.set_subtitle(&match model.port() {
            None => "Not available".into(),
            Some(_) if addresses.is_empty() => "No network".into(),
            Some(port) => addresses.iter().map(|a| format!("{a}:{port}")).collect::<Vec<_>>().join("\n"),
        });
        self.is_filling.set(was_filling);
    }

    /// Connected displays, plus the chosen one while it is unplugged.
    fn fill_screens(&self) {
        let mut list = vec![(MAIN_SCREEN.to_owned(), "Main display".to_owned()), (POINTER_SCREEN.into(), "Display with the pointer".into())];
        list.extend(self.model.windows.screens.all().into_iter().map(|s| (s.id, s.name)));
        let chosen = self.model.preferences.get(|p| p.screen.clone());
        if !list.iter().any(|(id, _)| *id == chosen) {
            list.push((chosen.clone(), "Disconnected display".into()));
        }
        let was_filling = self.is_filling.replace(true);
        let names: Vec<_> = list.iter().map(|(_, name)| name.as_str()).collect();
        self.screen.set_model(Some(&gtk::StringList::new(&names)));
        self.screen.set_selected(list.iter().position(|(id, _)| *id == chosen).unwrap_or(0) as u32);
        self.screens.replace(list.into_iter().map(|(id, _)| id).collect());
        self.is_filling.set(was_filling);
    }

    fn fill_voices(&self, mut found: Vec<Voice>) {
        // a voice that was removed stays chosen until the person picks another
        if let Some(chosen) = self.model.preferences.get(|p| p.voice.clone()).filter(|v| !found.contains(v)) {
            found.insert(0, chosen);
        }
        let names: Vec<_> = found.iter().map(|v| format!("{} ({})", v.name.replace('+', " "), v.language)).collect();
        let was_filling = self.is_filling.replace(true);
        let all: Vec<_> = ["System voice"].into_iter().chain(names.iter().map(String::as_str)).collect();
        self.voice.set_model(Some(&gtk::StringList::new(&all)));
        self.voices.replace(found);
        self.is_filling.set(was_filling);
        self.fill();
    }
}

fn group(page: &adw::PreferencesPage, title: &str, note: Option<&str>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    group.set_description(note);
    page.add(&group);
    group
}

fn switch_row(title: &str, about: &str) -> adw::SwitchRow {
    adw::SwitchRow::builder().title(title).subtitle(about).build()
}

fn combo_row(title: &str, about: &str, choices: &[&str]) -> adw::ComboRow {
    adw::ComboRow::builder().title(title).subtitle(about).model(&gtk::StringList::new(choices)).build()
}

fn button_row(title: &str, about: &str, button: &gtk::Button) -> adw::ActionRow {
    button.set_valign(gtk::Align::Center);
    let row = adw::ActionRow::builder().title(title).subtitle(about).activatable_widget(button).build();
    row.add_suffix(button);
    row
}

fn scale(least: f64, most: f64, step: f64) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, least, most, step);
    scale.set_width_request(220);
    scale.set_valign(gtk::Align::Center);
    scale
}

fn scale_row(title: &str, scale: &gtk::Scale) -> adw::ActionRow {
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    let row = adw::ActionRow::builder().title(title).build();
    row.add_suffix(scale);
    row
}

// What the settings and the set-up window have in common

/// The name counts once the person is done typing it.
pub fn name_row(model: &Rc<AppModel>) -> adw::EntryRow {
    let row = adw::EntryRow::builder().title("Name in Home Assistant").show_apply_button(true).max_length(80).build();
    row.set_text(&model.preferences.get(|p| p.device_name.clone()));
    let model = model.clone();
    row.connect_apply(move |row| {
        model.rename(&row.text());
        row.set_text(&model.preferences.get(|p| p.device_name.clone()));
    });
    row
}

pub fn login_row(on: bool, at_once: bool) -> adw::SwitchRow {
    let row = switch_row("Open when I sign in", "");
    row.set_active(on);
    if at_once {
        row.connect_active_notify(|row| open_at_login::set(row.is_active()));
    }
    row
}

/// Whether Home Assistant is connected, with a sign for it.
pub struct Status {
    pub row: adw::ActionRow,
    sign: gtk::Image,
}

impl Status {
    pub fn new() -> Self {
        let row = adw::ActionRow::builder().title("Home Assistant").css_classes(["property"]).build();
        let sign = gtk::Image::new();
        row.add_suffix(&sign);
        Self { row, sign }
    }

    pub fn show(&self, model: &AppModel) {
        let (icon, class, words) = match model.connection() {
            Connection::Starting => ("content-loading-symbolic", "dim-label", "Starting…".to_owned()),
            Connection::Waiting => ("content-loading-symbolic", "dim-label", "Not connected yet".into()),
            Connection::Connected => ("object-select-symbolic", "success", "Connected".into()),
            Connection::Failed => ("dialog-warning-symbolic", "error", model.failure().unwrap_or_default()),
        };
        self.sign.set_icon_name(Some(icon));
        self.sign.set_css_classes(&[class]);
        self.row.set_subtitle(&words);
    }
}

/// A window with a title bar, no larger than the display.
pub fn shell(title: &str, content: &impl IsA<gtk::Widget>, width: i32, height: i32) -> (adw::Window, adw::HeaderBar, adw::ToolbarView) {
    let bar = adw::HeaderBar::new();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&bar);
    view.set_content(Some(content));
    let window = adw::Window::builder().title(title).icon_name(APP_ID).content(&view).width_request(360).height_request(300).build();
    window.set_default_size(width, height);
    (window, bar, view)
}

pub fn paragraph(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).wrap(true).wrap_mode(pango::WrapMode::WordChar).xalign(0.0).build()
}
