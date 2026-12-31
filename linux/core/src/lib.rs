//! The PiPup device without its windows. Nothing here knows about GTK.

mod clock;
mod controls;
mod device;
mod fields;
mod http;
mod layout;
mod props;
mod pusher;
mod store;

pub use clock::PopupClock;
pub use controls::{Controls, InstalledApp, Part, PlaybackCommand, SystemVolume};
pub use device::{Device, DeviceSettings, HostInfo, Presenter};
pub use http::{HttpServer, Reply, Request};
pub use layout::{Item, Placement, Rect, Size, arrange, keep, scale};
pub use props::{Button, ClockReport, Grid, Media, PopupProps, Position, ProtocolError, StackAxis, Stream, Tile};
pub use pusher::{Pusher, Report, Transport};
pub use store::{Notified, PopupEntry, PopupStore, RemovalReason};

/// Milliseconds on a clock that keeps going while the PC sleeps.
pub fn now() -> i64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    t.tv_sec * 1000 + t.tv_nsec / 1_000_000
}

/// An address on the web, or nothing.
pub fn web_url(text: Option<&str>) -> Option<url::Url> {
    url::Url::parse(text?).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
}
