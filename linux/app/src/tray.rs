//! The icon beside the clock, on desktops that have a place for it. GNOME needs an extension for that.

use crate::{
    APP_ID,
    menu::{self, Action, Line},
    model::AppModel,
    web::RUNTIME,
};
use gtk::{gdk, glib};
use ksni::{
    TrayMethods,
    menu::{MenuItem, StandardItem, Submenu},
};
use std::rc::Rc;
use tokio::sync::{mpsc, watch};

#[derive(Clone, PartialEq)]
struct Look {
    lines: Vec<Line>,
    tip: String,
    is_paused: bool,
}

struct Icon {
    look: Look,
    chosen: mpsc::UnboundedSender<(Action, Option<String>)>,
    normal: Vec<ksni::Icon>,
    paused: Vec<ksni::Icon>,
}

impl ksni::Tray for Icon {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        APP_ID.into()
    }
    fn title(&self) -> String {
        "PiPup-desktop".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        if self.look.is_paused { self.paused.clone() } else { self.normal.clone() }
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: self.look.tip.clone(), ..Default::default() }
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        // an underscore would underline the letter after it
        let plain = |text: &str| text.replace('_', "__");
        let item = |text: &str, action: &Action, enabled: bool| {
            let action = action.clone();
            let activate = Box::new(move |me: &mut Self, token| _ = me.chosen.send((action.clone(), token)));
            MenuItem::from(StandardItem { label: plain(text), enabled, activate, ..Default::default() })
        };
        let made = self.look.lines.iter().map(|line| match line {
            Line::Text(text) => StandardItem { label: plain(text), enabled: false, ..Default::default() }.into(),
            Line::Separator => MenuItem::Separator,
            Line::Item { text, action, enabled } => item(text, action, *enabled),
            Line::Sub { text, items } => Submenu {
                label: plain(text),
                enabled: !items.is_empty(),
                submenu: items.iter().map(|(text, action)| item(text, action, true)).collect(),
                ..Default::default()
            }
            .into(),
        });
        made.collect()
    }
}

pub struct Tray {
    _listener: Rc<dyn Fn()>,
}

impl Tray {
    pub fn new(model: &Rc<AppModel>) -> Self {
        let (chosen, mut choices) = mpsc::unbounded_channel();
        let look = look_of(model);
        let (tell, mut told) = watch::channel(look.clone());
        let icon = Icon { look, chosen, normal: pictures(&NORMAL), paused: pictures(&PAUSED) };
        RUNTIME.spawn(async move {
            // the tray may start later than this app, or never
            let Ok(handle) = icon.assume_sni_available(true).spawn().await else { return };
            while told.changed().await.is_ok() {
                let look = told.borrow_and_update().clone();
                handle.update(|icon| icon.look = look).await;
            }
            handle.shutdown().await;
        });
        let there = Rc::downgrade(model);
        glib::spawn_future_local(async move {
            while let Some((action, token)) = choices.recv().await {
                let Some(model) = there.upgrade() else { return };
                menu::run(&model, action, token.as_deref());
            }
        });
        let there = Rc::downgrade(model);
        let listener: Rc<dyn Fn()> = Rc::new(move || {
            let Some(model) = there.upgrade() else { return };
            let new = look_of(&model);
            tell.send_if_modified(|old| {
                let is_new = *old != new;
                *old = new;
                is_new
            });
        });
        model.connect_changed(&listener);
        Self { _listener: listener }
    }
}

fn look_of(model: &AppModel) -> Look {
    let until = model.paused_until();
    let tip = until.as_ref().map_or("PiPup-desktop".into(), |u| format!("PiPup-desktop: paused until {}", menu::clock_time(u)));
    Look { lines: menu::lines(model), tip, is_paused: until.is_some() }
}

macro_rules! png {
    ($name:literal) => {
        include_bytes!(concat!("../../data/icons/png/", $name, ".png"))
    };
}
static NORMAL: [&[u8]; 4] = [
    png!("au.com.reddirtsolutions.pipupdesktop-22"),
    png!("au.com.reddirtsolutions.pipupdesktop-32"),
    png!("au.com.reddirtsolutions.pipupdesktop-48"),
    png!("au.com.reddirtsolutions.pipupdesktop-64"),
];
static PAUSED: [&[u8]; 4] = [png!("paused-22"), png!("paused-32"), png!("paused-48"), png!("paused-64")];

/// Sent as pixels, because an AppImage has no icon where the tray looks for one.
fn pictures(files: &[&'static [u8]]) -> Vec<ksni::Icon> {
    use gtk::prelude::TextureExt;
    let made = files.iter().filter_map(|file| {
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from_static(file)).ok()?;
        let mut reader = gdk::TextureDownloader::new(&texture);
        reader.set_format(gdk::MemoryFormat::A8r8g8b8);
        let (data, stride) = reader.download_bytes();
        (stride == texture.width() as usize * 4).then(|| ksni::Icon { width: texture.width(), height: texture.height(), data: data.to_vec() })
    });
    made.collect()
}
