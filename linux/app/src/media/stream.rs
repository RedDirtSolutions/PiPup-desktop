//! What the GStreamer players have in common.

use gstreamer::{self as gst, prelude::*};
use gtk::{gdk, gdk::prelude::*, glib};
use pipup_desktop_core::Size;
use std::{cell::Cell, rc::Rc, sync::Once};

/// Starts GStreamer the first time something plays.
pub fn prepare() -> Result<(), String> {
    static ONCE: Once = Once::new();
    gst::init().map_err(|e| e.to_string())?;
    ONCE.call_once(|| {
        if let Err(e) = gstgtk4::plugin_register_static() {
            eprintln!("video cannot be shown: {e}");
        }
    });
    Ok(())
}

pub fn make(element: &str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(element).build().map_err(|_| format!("GStreamer's {element} is not installed"))
}

/// Where the pictures of one connection go.
pub struct Screen {
    pub sink: gst::Element,
    pub frames: Rc<Cell<u64>>,
}

impl Screen {
    /// `shown` is called with the picture's size when the first one is there, and whenever the size changes.
    pub fn new(shown: impl Fn(&gdk::Paintable, Size) + 'static) -> Result<Self, String> {
        let sink = make("gtk4paintablesink")?;
        let paintable = sink.property::<gdk::Paintable>("paintable");
        let frames = Rc::new(Cell::new(0));
        let (count, last) = (frames.clone(), Cell::new((0, 0)));
        paintable.connect_invalidate_contents(move |paintable| {
            let size = (paintable.intrinsic_width(), paintable.intrinsic_height());
            if size.0 > 0 && size.1 > 0 {
                count.set(count.get() + 1);
                if last.replace(size) != size {
                    shown(paintable, Size::new(size.0.into(), size.1.into()));
                }
            }
        });
        Ok(Self { sink, frames })
    }
}

pub const SOUND: &str = "pipup-sound";

/// Sound with a mute of its own. The sound server's would be remembered for the next stream.
pub fn sound(muted: bool) -> Result<(gst::Element, gst::Element), String> {
    let bin = gst::Bin::with_name(SOUND);
    let volume = make("volume")?;
    volume.set_property("mute", muted);
    let chain = [make("audioconvert")?, make("audioresample")?, volume.clone(), make("autoaudiosink")?];
    let fits = "GStreamer's sound parts do not fit together";
    bin.add_many(&chain).and_then(|()| gst::Element::link_many(&chain)).map_err(|_| fits)?;
    let entry = chain[0].static_pad("sink").and_then(|pad| gst::GhostPad::with_target(&pad).ok()).ok_or(fits)?;
    bin.add_pad(&entry).map_err(|_| fits)?;
    Ok((bin.upcast(), volume))
}

/// Whether a message is about the sound output, without which the picture still plays.
pub fn is_about_sound(message: &gst::message::Error) -> bool {
    message.src().is_some_and(|s| s.path_string().contains(SOUND))
}

/// Ends a pipeline without making anyone wait for a camera that does not answer.
pub fn finish(pipeline: gst::Element) {
    std::thread::spawn(move || _ = pipeline.set_state(gst::State::Null));
}

pub struct Trouble {
    pub words: String,
    /// Cameras lock an address out after a few failed logins.
    pub is_login: bool,
}

/// `missing` is the decoder GStreamer asked for.
pub fn trouble(error: &glib::Error, missing: Option<&str>) -> Trouble {
    let is_login = matches!(error.kind(), Some(gst::ResourceError::NotAuthorized));
    let words = if is_login {
        "the login was refused".into()
    } else if let Some(missing) = missing {
        format!("This PC has no {missing}")
    } else if let Some(problem) = error.kind::<gst::ResourceError>() {
        match problem {
            gst::ResourceError::NotFound => "the video does not exist",
            _ => "the video cannot be reached",
        }
        .into()
    } else {
        match error.kind::<gst::StreamError>() {
            Some(gst::StreamError::CodecNotFound) => "This PC has no decoder for the video",
            Some(gst::StreamError::Decode) => "the video cannot be decoded",
            _ => "the video cannot be played",
        }
        .into()
    };
    Trouble { words, is_login }
}

/// The name of a decoder that is not installed, such as "H.264 (High Profile) decoder".
pub fn missing_part(message: &gst::message::Element) -> Option<String> {
    let structure = message.structure().filter(|s| s.name() == "missing-plugin")?;
    structure.get::<String>("name").ok()
}
