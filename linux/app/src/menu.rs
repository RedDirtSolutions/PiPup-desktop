//! The app's menu: beside the clock, and in the settings window for desktops without a tray.

use crate::model::AppModel;
use gtk::{gio, glib, prelude::*};
use pipup_desktop_core::PopupProps;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Allow(String),
    DismissAll,
    ReturnAll,
    Pause(Pause),
    Resume,
    Show(Box<PopupProps>),
    Test,
    Settings,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pause {
    Minutes(i32),
    UntilTomorrow,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// Only says something.
    Text(String),
    Separator,
    Item {
        text: String,
        action: Action,
        enabled: bool,
    },
    Sub {
        text: String,
        items: Vec<(String, Action)>,
    },
}

fn item(text: impl Into<String>, action: Action, enabled: bool) -> Line {
    Line::Item { text: text.into(), action, enabled }
}

pub fn lines(model: &AppModel) -> Vec<Line> {
    let mut all = vec![Line::Text(model.status().into())];
    if let Some(address) = model.device.blocked_address() {
        all.push(item(format!("Allow requests from {address}…"), Action::Allow(address), true));
    }
    let any = model.popup_count() > 0;
    all.push(Line::Separator);
    all.push(item("Dismiss all popups", Action::DismissAll, any));
    all.push(item("Return popups to their places", Action::ReturnAll, any || model.preferences.get(|p| !p.placements.is_empty())));
    all.push(match model.paused_until() {
        Some(until) => item(format!("Resume popups (paused until {})", clock_time(&until)), Action::Resume, true),
        None => Line::Sub {
            text: "Pause popups".into(),
            items: vec![
                ("For 30 minutes".into(), Action::Pause(Pause::Minutes(30))),
                ("For 1 hour".into(), Action::Pause(Pause::Minutes(60))),
                ("Until tomorrow".into(), Action::Pause(Pause::UntilTomorrow)),
            ],
        },
    });
    let recent = model.recent().iter().map(|p| (name_of(p), Action::Show(Box::new((**p).clone())))).collect();
    all.push(Line::Sub { text: "Recent popups".into(), items: recent });
    all.push(item("Show test popup", Action::Test, true));
    all.push(Line::Separator);
    all.push(item("Settings…", Action::Settings, true));
    all.push(item("Quit PiPup-desktop", Action::Quit, true));
    all
}

/// `token` lets a window come to the front on Wayland.
pub fn run(model: &Rc<AppModel>, action: Action, token: Option<&str>) {
    match action {
        Action::Allow(address) => confirm_trust(model, address),
        Action::DismissAll => model.dismiss_all(),
        Action::ReturnAll => model.reset_placements(),
        Action::Pause(pause) => _ = glib::DateTime::now_local().ok().and_then(|now| pause.end(&now)).inspect(|end| model.pause_until(end.clone())),
        Action::Resume => model.end_pause(),
        Action::Show(popup) => model.show_locally(*popup),
        Action::Test => model.show_test(),
        Action::Settings => crate::show_settings(model, token),
        Action::Quit => crate::quit(),
    }
}

impl Pause {
    fn end(self, now: &glib::DateTime) -> Option<glib::DateTime> {
        match self {
            Self::Minutes(minutes) => now.add_minutes(minutes).ok(),
            Self::UntilTomorrow => {
                let day = now.add_days(i32::from(now.hour() >= 6)).ok()?;
                glib::DateTime::from_local(day.year(), day.month(), day.day_of_month(), 6, 0, 0.0).ok()
            }
        }
    }
}

/// With AM and PM where people write it so.
pub fn clock_time(time: &glib::DateTime) -> String {
    let text = |format| time.format(format).map(String::from).unwrap_or_default();
    let half = text("%p");
    let has_halves = !half.is_empty() && text("%X").to_lowercase().contains(&half.to_lowercase());
    text(if has_halves { "%-l:%M %p" } else { "%H:%M" })
}

fn name_of(popup: &PopupProps) -> String {
    let texts = [&popup.title, &popup.message, &popup.id];
    let text = texts.into_iter().flatten().find(|t| !t.is_empty()).map_or("Untitled popup", String::as_str).replace(['\n', '\r'], " ");
    if text.chars().count() > 40 { text.chars().take(39).chain(['…']).collect() } else { text }
}

fn confirm_trust(model: &Rc<AppModel>, address: String) {
    use adw::prelude::*;
    let body = "Only allow this if it is your Home Assistant, for example after its address changed.";
    let ask = adw::AlertDialog::new(Some(&format!("Allow {address} to send popups?")), Some(body));
    ask.add_responses(&[("no", "Don’t allow"), ("yes", "Allow")]);
    ask.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
    ask.set_default_response(Some("no"));
    ask.set_close_response("no");
    let device = model.device.clone();
    ask.connect_response(Some("yes"), move |_, _| device.trust(&address));
    let window = gio::Application::default().and_downcast::<gtk::Application>().and_then(|a| a.active_window());
    ask.present(window.as_ref());
}

/// The same menu for a window's title bar, made anew each time it opens.
pub fn button(model: &Rc<AppModel>) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder().icon_name("open-menu-symbolic").tooltip_text("Main menu").primary(true).build();
    let model = Rc::downgrade(model);
    button.set_create_popup_func(move |button| {
        let Some(model) = model.upgrade() else { return };
        let actions = gio::SimpleActionGroup::new();
        let mut count = 0;
        let mut add = |text: &str, action: Option<&Action>, enabled: bool| {
            count += 1;
            let made = gio::SimpleAction::new(&format!("do{count}"), None);
            made.set_enabled(enabled && action.is_some());
            if let Some(action) = action.cloned() {
                let model = model.clone();
                made.connect_activate(move |_, _| run(&model, action.clone(), None));
            }
            actions.add_action(&made);
            gio::MenuItem::new(Some(&text.replace('_', "__")), Some(&format!("menu.do{count}")))
        };
        let menu = gio::Menu::new();
        let mut section = gio::Menu::new();
        for line in lines(&model) {
            match line {
                Line::Text(text) => section.append_item(&add(&text, None, false)),
                Line::Separator => {
                    menu.append_section(None, &section);
                    section = gio::Menu::new();
                }
                // the window with this menu is the settings
                Line::Item { action: Action::Settings, .. } => {}
                Line::Item { text, action, enabled } => section.append_item(&add(&text, Some(&action), enabled)),
                Line::Sub { items, .. } if items.is_empty() => {}
                Line::Sub { text, items } => {
                    let inner = gio::Menu::new();
                    for (text, action) in &items {
                        inner.append_item(&add(text, Some(action), true));
                    }
                    section.append_submenu(Some(&text), &inner);
                }
            }
        }
        menu.append_section(None, &section);
        button.insert_action_group("menu", Some(&actions));
        button.set_menu_model(Some(&menu));
    });
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tomorrow_starts_at_six() {
        let end = |hour| {
            let now = glib::DateTime::from_local(2027, 12, 31, hour, 30, 0.0).unwrap();
            Pause::UntilTomorrow.end(&now).unwrap().format("%F %R").unwrap().to_string()
        };
        assert_eq!((end(23).as_str(), end(2).as_str()), ("2028-01-01 06:00", "2027-12-31 06:00"));
    }

    #[test]
    fn popups_are_named_by_what_they_say() {
        let name = |json: &str| name_of(&PopupProps::from_json(json.as_bytes()).unwrap());
        assert_eq!(name(r#"{"title": "", "message": "Someone is at\nthe door"}"#), "Someone is at the door");
        assert_eq!(name("{}"), "Untitled popup");
        assert_eq!(name(&format!(r#"{{"title": "{}"}}"#, "é".repeat(41))).chars().count(), 40);
    }
}
