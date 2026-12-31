//! Announces this PC on the network (`_pipup._tcp`), which is how Home Assistant finds it, and finds Home Assistant.
//!
//! Avahi does it where it runs. Elsewhere the app speaks mDNS itself.

use crate::{preferences::host_name, web::Address};
use gtk::{
    gio::{self, prelude::*},
    glib::{self, Variant, VariantTy},
};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    net::IpAddr,
    rc::{Rc, Weak},
};
use url::Url;

const AVAHI: &str = "org.freedesktop.Avahi";
const SERVER: &str = "org.freedesktop.Avahi.Server";
const GROUP: &str = "org.freedesktop.Avahi.EntryGroup";
const BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
/// Every interface, IPv4 and IPv6.
const ANY: i32 = -1;

#[derive(Debug, Clone, PartialEq)]
pub struct Announcement {
    pub id: String,
    pub name: String,
    pub version: String,
    pub port: u16,
}

impl Announcement {
    /// A dot would end the name for some readers, and 63 bytes is the most it can have. `attempt` tells apart PCs that were given
    /// the same name.
    fn label(&self, attempt: u32) -> String {
        let suffix = if attempt > 1 { format!(" #{attempt}") } else { String::new() };
        let mut label = format!("PiPup-desktop {}", self.name.replace(['.', '\\'], " "));
        while label.len() + suffix.len() > 63 {
            label.pop();
        }
        label.trim_end().to_owned() + &suffix
    }

    fn texts(&self) -> [(&'static str, String); 3] {
        [("id", self.id.clone()), ("name", self.name.chars().take(80).collect()), ("version", self.version.clone())]
    }
}

enum Way {
    Avahi { bus: gio::DBusConnection, group: String },
    Own { daemon: ServiceDaemon, name: String },
}

impl Way {
    fn withdraw(self) {
        match self {
            Self::Avahi { bus, group } => {
                bus.call(Some(AVAHI), &group, GROUP, "Free", None, None, gio::DBusCallFlags::NO_AUTO_START, 2000, gio::Cancellable::NONE, |_| {});
            }
            Self::Own { daemon, name } => {
                let _ = daemon.unregister(&name);
                let _ = daemon.shutdown();
            }
        }
    }
}

enum Watch {
    Starting,
    Name(gio::WatcherId),
}

pub struct Announcer {
    me: Weak<Self>,
    wanted: RefCell<Option<Announcement>>,
    current: RefCell<Option<Way>>,
    avahi: RefCell<Option<gio::DBusConnection>>,
    /// Goes up with every change, so that an answer to an older one is recognised.
    turn: Cell<u32>,
    attempt: Cell<u32>,
    watching: RefCell<Option<Watch>>,
    collisions: RefCell<Option<gio::SignalSubscription>>,
}

impl Announcer {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            wanted: RefCell::default(),
            current: RefCell::default(),
            avahi: RefCell::default(),
            turn: Cell::default(),
            attempt: Cell::new(1),
            watching: RefCell::default(),
            collisions: RefCell::default(),
        })
    }

    pub fn announce(&self, what: Announcement) {
        if self.wanted.borrow().as_ref() == Some(&what) {
            return;
        }
        self.wanted.replace(Some(what));
        self.attempt.set(1);
        match &*self.watching.borrow() {
            // it announces what is wanted by then
            Some(Watch::Starting) => return,
            Some(Watch::Name(_)) => return self.renew(),
            None => {}
        }
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let Some(bus) = system_bus().await else {
                _ = me.upgrade().inspect(|me| me.renew());
                return;
            };
            // Avahi may start later than this app, or be restarted
            let (here, gone) = (me.clone(), me.clone());
            let id = gio::bus_watch_name_on_connection(
                &bus,
                AVAHI,
                gio::BusNameWatcherFlags::AUTO_START,
                move |bus, _, _| _ = here.upgrade().inspect(|me| me.set_avahi(Some(bus))),
                move |_, _| _ = gone.upgrade().inspect(|me| me.set_avahi(None)),
            );
            match me.upgrade() {
                Some(me) if me.wanted.borrow().is_some() => _ = me.watching.replace(Some(Watch::Name(id))),
                _ => gio::bus_unwatch_name(id),
            }
        });
        self.watching.replace(Some(Watch::Starting));
    }

    pub fn stop(&self) {
        self.wanted.replace(None);
        self.renew();
        self.collisions.replace(None);
        if let Some(Watch::Name(id)) = self.watching.take() {
            gio::bus_unwatch_name(id);
        }
    }

    fn set_avahi(&self, bus: Option<gio::DBusConnection>) {
        let me = self.me.clone();
        self.collisions.replace(bus.as_ref().map(|bus| {
            bus.subscribe_to_signal(Some(AVAHI), Some(GROUP), Some("StateChanged"), None, None, gio::DBusSignalFlags::NONE, move |signal| {
                const COLLISION: i32 = 3;
                let Some(me) = me.upgrade() else { return };
                let is_mine = matches!(&*me.current.borrow(), Some(Way::Avahi { group, .. }) if group == signal.object_path);
                if is_mine && signal.parameters.child_value(0).get::<i32>() == Some(COLLISION) {
                    me.try_another_name();
                }
            })
        }));
        self.avahi.replace(bus);
        self.renew();
    }

    fn try_another_name(&self) {
        if self.attempt.get() < 20 {
            self.attempt.set(self.attempt.get() + 1);
            self.renew();
        }
    }

    fn renew(&self) {
        self.turn.set(self.turn.get() + 1);
        _ = self.current.take().map(Way::withdraw);
        let Some(wanted) = self.wanted.borrow().clone() else { return };
        let label = wanted.label(self.attempt.get());
        let Some(bus) = self.avahi.borrow().clone() else {
            match announce_alone(&wanted, &label) {
                Ok(way) => _ = self.current.replace(Some(way)),
                Err(e) => eprintln!("this PC cannot be announced on the network: {e}"),
            }
            return;
        };
        let (me, turn) = (self.me.clone(), self.turn.get());
        glib::spawn_future_local(async move {
            let made = announce_with_avahi(&bus, &wanted, &label).await;
            let Some(me) = me.upgrade() else { return };
            match made {
                Ok(group) => {
                    let way = Way::Avahi { bus, group };
                    if me.turn.get() == turn {
                        me.current.replace(Some(way));
                    } else {
                        way.withdraw();
                    }
                }
                Err(e) if me.turn.get() != turn => drop(e),
                Err(e) if gio::DBusError::remote_error(&e).is_some_and(|n| n.ends_with("CollisionError")) => me.try_another_name(),
                Err(e) => eprintln!("Avahi cannot announce this PC: {e}"),
            }
        });
    }
}

/// Not every machine has one. The app goes on without it, also when it ends.
pub async fn system_bus() -> Option<gio::DBusConnection> {
    let bus = gio::bus_get_future(gio::BusType::System).await.ok()?;
    bus.set_exit_on_close(false);
    Some(bus)
}

async fn ask_avahi(bus: &gio::DBusConnection, path: &str, interface: &str, method: &str, with: Option<&Variant>) -> Result<Variant, glib::Error> {
    bus.call_future(Some(AVAHI), path, interface, method, with, None, gio::DBusCallFlags::NONE, 5000).await
}

async fn announce_with_avahi(bus: &gio::DBusConnection, what: &Announcement, label: &str) -> Result<String, glib::Error> {
    let group = ask_avahi(bus, "/", SERVER, "EntryGroupNew", None).await?.child_value(0).str().unwrap_or_default().to_owned();
    let texts: Vec<Vec<u8>> = what.texts().iter().map(|(k, v)| format!("{k}={v}").into_bytes()).collect();
    // an empty domain and host are the usual ones
    let service = (ANY, ANY, 0_u32, label, "_pipup._tcp", "", "", what.port, texts).to_variant();
    let added = match ask_avahi(bus, &group, GROUP, "AddService", Some(&service)).await {
        Ok(_) => ask_avahi(bus, &group, GROUP, "Commit", None).await,
        failed => failed,
    };
    if let Err(e) = added {
        let _ = ask_avahi(bus, &group, GROUP, "Free", None).await;
        return Err(e);
    }
    Ok(group)
}

fn announce_alone(what: &Announcement, label: &str) -> Result<Way, mdns_sd::Error> {
    let daemon = ServiceDaemon::new()?;
    // the way to this PC itself is of no use to others
    daemon.disable_interface(vec![IfKind::LoopbackV4, IfKind::LoopbackV6])?;
    let host = format!("{}.local.", host_name().split('.').next().unwrap_or("linux").replace(' ', "-"));
    let service = ServiceInfo::new("_pipup._tcp.local.", label, &host, "", what.port, &what.texts()[..])?.enable_addr_auto();
    let name = service.get_fullname().to_owned();
    daemon.register(service)?;
    Ok(Way::Own { daemon, name })
}

/// Looks for Home Assistant on the network, to offer a link to the right page, until it is dropped.
pub struct HomeAssistantFinder {
    task: glib::JoinHandle<()>,
}

impl HomeAssistantFinder {
    /// `found` gets the page where discovered devices are listed.
    pub fn new(found: impl Fn(Url) + 'static) -> Self {
        Self { task: glib::spawn_future_local(find(Rc::new(found))) }
    }
}

impl Drop for HomeAssistantFinder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn find(found: Rc<dyn Fn(Url)>) {
    if let Some(bus) = system_bus().await
        && find_with_avahi(&bus, &found).await.is_ok()
    {
        return;
    }
    let Ok(daemon) = ServiceDaemon::new() else { return };
    /// Ends with the search.
    struct Search(ServiceDaemon);
    impl Drop for Search {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }
    let search = Search(daemon);
    let Ok(events) = search.0.browse("_home-assistant._tcp.local.") else { return };
    while let Ok(event) = events.recv_async().await {
        if let ServiceEvent::ServiceResolved(service) = event
            && let Some(page) = devices_page(|key| service.get_property_val_str(key).map(str::to_owned))
        {
            found(page);
        }
    }
}

async fn find_with_avahi(bus: &gio::DBusConnection, found: &Rc<dyn Fn(Url)>) -> Result<(), glib::Error> {
    // listening comes first: the browser starts telling as soon as it is made
    let (tell, mut news) = tokio::sync::mpsc::unbounded_channel::<Variant>();
    let _listening = bus.subscribe_to_signal(Some(AVAHI), Some(BROWSER), Some("ItemNew"), None, None, gio::DBusSignalFlags::NONE, move |signal| {
        let _ = tell.send(signal.parameters.clone());
    });
    let what = (ANY, ANY, "_home-assistant._tcp", "", 0_u32).to_variant();
    let browser = ask_avahi(bus, "/", SERVER, "ServiceBrowserNew", Some(&what)).await?.child_value(0).str().unwrap_or_default().to_owned();
    /// Avahi goes on looking until it is told to stop.
    struct Search(gio::DBusConnection, String);
    impl Drop for Search {
        fn drop(&mut self) {
            self.0.call(Some(AVAHI), &self.1, BROWSER, "Free", None, None, gio::DBusCallFlags::NO_AUTO_START, 2000, gio::Cancellable::NONE, |_| {});
        }
    }
    let _search = Search(bus.clone(), browser);
    while let Some(item) = news.recv().await {
        let Some((interface, protocol, name, kind, domain, _)) = item.get::<(i32, i32, String, String, String, u32)>() else { continue };
        let which = (interface, protocol, name, kind, domain, ANY, 0_u32).to_variant();
        let Ok(service) = ask_avahi(bus, "/", SERVER, "ResolveService", Some(&which)).await else { continue };
        if service.n_children() < 10 || service.child_value(9).type_() != VariantTy::new("aay").expect("a valid type") {
            continue;
        }
        let texts: HashMap<_, _> = service
            .child_value(9)
            .get::<Vec<Vec<u8>>>()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|t| String::from_utf8(t).ok()?.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect();
        if let Some(page) = devices_page(|key| texts.get(key).cloned()) {
            found(page);
        }
    }
    Ok(())
}

fn devices_page(text: impl Fn(&str) -> Option<String>) -> Option<Url> {
    let address = ["internal_url", "base_url"].into_iter().find_map(|key| Address::web(&text(key)?))?;
    address.url.join("/config/integrations/dashboard").ok()
}

/// This PC's IPv4 addresses on real networks, for adding it to Home Assistant by hand.
pub fn addresses() -> Vec<String> {
    // a network of virtual machines has no way out
    let routes = fs::read_to_string("/proc/net/route").unwrap_or_default();
    let ways_out = interfaces_with_gateway(&routes);
    let mut found: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| ways_out.contains(&i.name.as_str()))
        .filter_map(|i| match i.ip() {
            IpAddr::V4(address) if !address.is_loopback() => Some(address.to_string()),
            _ => None,
        })
        .collect();
    found.dedup();
    found
}

fn interfaces_with_gateway(routes: &str) -> Vec<&str> {
    const GATEWAY: u32 = 2;
    let rows = routes.lines().skip(1).filter_map(|row| {
        let columns: Vec<_> = row.split_whitespace().collect();
        let flags = u32::from_str_radix(columns.get(3)?, 16).ok()?;
        (columns[1] == "00000000" && flags & GATEWAY != 0).then_some(columns[0])
    });
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Announcement {
        Announcement { id: "x".into(), name: name.into(), version: "1".into(), port: 7979 }
    }

    #[test]
    fn labels_fit_and_have_no_dots() {
        assert_eq!(named("study.pc\\2").label(1), "PiPup-desktop study pc 2");
        assert_eq!(named("study").label(3), "PiPup-desktop study #3");
        let long = named(&"é".repeat(60)).label(12);
        assert!(long.len() <= 63 && long.ends_with("é #12"), "{long}");
        assert!(named(&"n".repeat(90)).texts()[1].1.len() == 80);
    }

    #[test]
    fn home_assistant_says_where_it_is() {
        let page = |texts: &[(&str, &str)]| devices_page(|k| texts.iter().find(|t| t.0 == k).map(|t| t.1.to_owned())).map(String::from);
        let there = Some("http://10.0.0.2:8123/config/integrations/dashboard".to_owned());
        assert_eq!(page(&[("base_url", "http://10.0.0.2:8123"), ("internal_url", "")]), there);
        assert_eq!(page(&[("base_url", "https://away.example"), ("internal_url", "http://10.0.0.2:8123/")]), there);
        assert_eq!(page(&[("base_url", "javascript:alert(1)")]), None);
    }

    #[test]
    fn only_interfaces_with_a_way_out_count() {
        let routes = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\n\
            wlan0\t00000000\t0100A8C0\t0003\t0\t0\t600\t00000000\nvirbr0\t007AA8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\n";
        assert_eq!(interfaces_with_gateway(routes), ["wlan0"]);
    }
}
