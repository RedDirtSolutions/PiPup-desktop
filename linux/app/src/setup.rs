//! First launch: name the PC, then wait for Home Assistant to add it.

use crate::{
    discovery::{self, HomeAssistantFinder},
    model::AppModel,
    open_at_login,
    settings::{Status, login_row, name_row, paragraph, shell},
    surroundings,
};
use adw::prelude::*;
use gtk::glib;
use std::{cell::RefCell, rc::Rc};
use url::Url;

pub fn window(model: &Rc<AppModel>) -> adw::Window {
    let intro = adw::PreferencesGroup::builder().title("Add this PC to Home Assistant").build();
    let how = paragraph("In Home Assistant, open Settings → Devices & services. Look for this PC’s name under Discovered, then choose Add.");
    how.add_css_class("dim-label");
    intro.add(&how);

    let rows = adw::PreferencesGroup::new();
    let name = name_row(model);
    let login = login_row(true, false);
    let status = Status::new();
    let manual = adw::ActionRow::builder().title("Not discovered?").subtitle_selectable(true).css_classes(["property"]).build();
    rows.add(&name);
    rows.add(&login);
    rows.add(&status.row);
    rows.add(&manual);

    let page = adw::PreferencesPage::new();
    page.add(&intro);
    page.add(&rows);
    let (window, _, view) = shell("Set up PiPup-desktop", &page, 560, 540);

    let open = gtk::Button::builder().label("Open Home Assistant").visible(false).build();
    let done = gtk::Button::builder().label("Done").css_classes(["suggested-action"]).build();
    let bar = gtk::ActionBar::new();
    bar.pack_start(&open);
    bar.pack_end(&done);
    view.add_bottom_bar(&bar);

    let place: Rc<RefCell<Option<Url>>> = Rc::default();
    let (there, button) = (place.clone(), open.clone());
    let finder = HomeAssistantFinder::new(move |page| {
        there.replace(Some(page));
        button.set_visible(true);
    });
    open.connect_clicked(move |_| {
        if let Some(page) = place.borrow().clone() {
            glib::spawn_future_local(async move { surroundings::open_link(&page).await });
        }
    });

    let (there, asked) = (model.clone(), window.downgrade());
    done.connect_clicked(move |_| {
        there.rename(&name.text());
        open_at_login::set(login.is_active());
        _ = asked.upgrade().inspect(adw::Window::close);
    });
    window.set_default_widget(Some(&done));

    let there = Rc::downgrade(model);
    let fill: Rc<dyn Fn()> = Rc::new(move || {
        let Some(model) = there.upgrade() else { return };
        status.show(&model);
        let place = discovery::addresses().into_iter().next().zip(model.port());
        manual.set_visible(place.is_some());
        if let Some((address, port)) = place {
            manual.set_subtitle(&format!("Add the PiPup integration with host {address}, port {port}"));
        }
    });
    fill();
    model.connect_changed(&fill);
    let (model, kept) = (model.clone(), RefCell::new(Some((finder, fill))));
    window.connect_close_request(move |_| {
        if kept.take().is_some() {
            model.preferences.change(|p| p.did_set_up = true);
        }
        glib::Propagation::Proceed
    });
    window
}
