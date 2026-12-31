use crate::fields::Fields;
use serde_json::{Map, Value};
use std::{collections::HashMap, fmt, sync::Arc};

/// What is wrong with a request, in words Home Assistant can show.
#[derive(Debug, Clone, PartialEq)]
pub struct ProtocolError(pub String);

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProtocolError {}

type Result<T> = std::result::Result<T, ProtocolError>;

/// The order is part of the protocol: the integration sends the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Position {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
    Center,
    TopCenter,
    BottomCenter,
    CenterLeft,
    CenterRight,
}

impl Position {
    pub const ALL: [Self; 9] = [
        Self::TopRight,
        Self::TopLeft,
        Self::BottomRight,
        Self::BottomLeft,
        Self::Center,
        Self::TopCenter,
        Self::BottomCenter,
        Self::CenterLeft,
        Self::CenterRight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::TopRight => "TopRight",
            Self::TopLeft => "TopLeft",
            Self::BottomRight => "BottomRight",
            Self::BottomLeft => "BottomLeft",
            Self::Center => "Center",
            Self::TopCenter => "TopCenter",
            Self::BottomCenter => "BottomCenter",
            Self::CenterLeft => "CenterLeft",
            Self::CenterRight => "CenterRight",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StackAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockReport {
    pub seconds: i32,
    pub running: bool,
    pub max_ahead: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub keep_open: Option<bool>,
}

/// A video, camera or web page and how it wants to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub uri: String,
    pub width: f64,
    pub height: Option<f64>,
    pub muted: bool,
    pub poster: Option<String>,
    pub poster_mode: Option<String>,
    pub transparent: bool,
    pub buffer_ms: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub uri: String,
    pub label: Option<String>,
    pub poster: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    pub tiles: Vec<Tile>,
    pub asked_columns: Option<i32>,
    pub width: f64,
    pub height: f64,
    pub gap: f64,
    pub muted: bool,
    pub labels: bool,
    pub fullscreen: bool,
}

impl Grid {
    /// The number asked for, or the squarest layout: 1, 2, 2, 2, then 3.
    pub fn columns(&self) -> usize {
        match (self.tiles.len(), self.asked_columns) {
            (0 | 1, _) => 1,
            (n, Some(asked)) => usize::try_from(asked).unwrap_or(1).clamp(1, n),
            (2..=4, None) => 2,
            _ => 3,
        }
    }
}

/// What fills the picture area.
#[derive(Debug, Clone, PartialEq)]
pub enum Media {
    Video(Stream),
    Web(Stream),
    Whep(Stream),
    Grid(Grid),
    Image { uri: String, width: f64 },
    Upload { data: Arc<[u8]>, width: f64 },
}

impl Media {
    /// The protocol's name for it.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Video(_) => "video",
            Self::Web(_) => "web",
            Self::Whep(_) => "whep",
            Self::Grid(_) => "grid",
            Self::Image { .. } => "image",
            Self::Upload { .. } => "bitmap",
        }
    }

    /// None when the media has no sound.
    pub fn muted(&self) -> Option<bool> {
        match self {
            Self::Video(s) | Self::Web(s) | Self::Whep(s) => Some(s.muted),
            Self::Grid(g) => Some(g.muted),
            _ => None,
        }
    }

    fn parse(f: &Fields) -> Result<Option<Self>> {
        let uri = |s: &Fields| s.text("uri")?.ok_or_else(|| ProtocolError("media needs a uri".into()));
        let stream = |s: &Fields, width: f64, height: Option<f64>, muted: bool| -> Result<Stream> {
            Ok(Stream {
                uri: uri(s)?,
                width: s.double("width")?.unwrap_or(width),
                height: s.double("height")?.or(height),
                muted: s.bool("muted")?.unwrap_or(muted),
                poster: s.text("poster")?,
                poster_mode: s.text("posterMode")?,
                transparent: s.bool("transparent")?.unwrap_or(false),
                buffer_ms: s.int("bufferMs")?,
            })
        };
        if let Some(v) = f.object("video")? {
            return Ok(Some(Self::Video(stream(&v, 480.0, None, false)?)));
        }
        if let Some(w) = f.object("web")? {
            return Ok(Some(Self::Web(stream(&w, 640.0, Some(480.0), false)?)));
        }
        if let Some(h) = f.object("whep")? {
            return Ok(Some(Self::Whep(stream(&h, 640.0, Some(360.0), true)?)));
        }
        if let Some(i) = f.object("image")? {
            return Ok(Some(Self::Image { uri: uri(&i)?, width: i.double("width")?.unwrap_or(480.0) }));
        }
        if let Some(g) = f.object("grid")? {
            let mut tiles = vec![];
            for t in g.objects("items")? {
                tiles.push(Tile { uri: t.text("uri")?.unwrap_or_default(), label: t.text("label")?, poster: t.text("poster")? });
            }
            tiles.retain(|t| !t.uri.is_empty());
            tiles.truncate(9);
            return Ok(Some(Self::Grid(Grid {
                tiles,
                asked_columns: g.int("columns")?,
                width: g.double("width")?.unwrap_or(1280.0),
                height: g.double("height")?.unwrap_or(720.0),
                gap: g.double("gap")?.unwrap_or(4.0),
                muted: g.bool("muted")?.unwrap_or(true),
                labels: g.bool("labels")?.unwrap_or(true),
                fullscreen: g.bool("fullscreen")?.unwrap_or(false),
            })));
        }
        if f.0.is_empty() {
            return Ok(None);
        }
        let mut names: Vec<_> = f.0.keys().map(String::as_str).collect();
        names.sort_unstable();
        Err(ProtocolError(format!("unknown media type: {}", names.join(", "))))
    }
}

/// One popup as Home Assistant sends it to `/notify`.
///
/// Unknown fields are ignored so a newer integration keeps working. Sizes are in the sender's pixels, laid out for a
/// 1080p TV; the UI scales them to the screen. `None` means "not sent": the app's own look applies.
#[derive(Debug, Clone, PartialEq)]
pub struct PopupProps {
    pub duration: i32,
    pub id: Option<String>,
    pub position: Position,
    pub title: Option<String>,
    pub message: Option<String>,
    pub background_color: Option<String>,
    pub title_color: Option<String>,
    pub message_color: Option<String>,
    pub title_size: f64,
    pub message_size: f64,
    pub media: Option<Media>,
    pub icon: Option<String>,
    pub icon_on_right: bool,
    pub icon_width: f64,
    pub tts: Option<String>,
    pub tts_language: Option<String>,
    pub urgency: Option<String>,
    pub border_color: Option<String>,
    pub border_width: Option<f64>,
    pub corner_radius: Option<f64>,
    pub show_progress: bool,
    pub clock: Option<ClockReport>,
    pub buttons: Vec<Button>,
    pub callback: Option<String>,
    pub dismiss_screensaver: bool,
    pub sound: Option<String>,
    pub sound_volume: Option<f64>,
    pub button_size: Option<f64>,
    pub button_color: Option<String>,
    pub button_focus_color: Option<String>,
    pub button_text_color: Option<String>,
    pub button_border_color: Option<String>,
    pub button_corner_radius: Option<f64>,
    pub padding: Option<f64>,
    pub animation: Option<String>,
    pub opacity: Option<f64>,
    pub bring_to_front: bool,
    pub live_badge: bool,
    pub live_badge_color: Option<String>,
    pub live_badge_position: Option<String>,
    pub media_full_bleed: bool,
    pub buttons_inline: bool,
    pub stack: Option<String>,
    pub fullscreen: bool,
    pub width: Option<f64>,
    pub buttons_keep_open: bool,
    /// False lets clicks through to the app behind (integration 2.3.0). Ignored with buttons.
    pub touch: bool,
}

impl PopupProps {
    pub fn indefinite(&self) -> bool {
        self.duration <= 0
    }

    pub fn covers_screen(&self) -> bool {
        self.fullscreen || matches!(&self.media, Some(Media::Grid(g)) if g.fullscreen)
    }

    /// None for a popup that keeps its fixed position. The centre never stacks.
    pub fn stack_axis(&self) -> Option<StackAxis> {
        if self.position == Position::Center || self.covers_screen() {
            return None;
        }
        match self.stack.as_deref()?.to_ascii_lowercase().as_str() {
            "vertical" => Some(StackAxis::Vertical),
            "horizontal" => Some(StackAxis::Horizontal),
            _ => None,
        }
    }

    /// Same popup apart from things that do not change what is drawn, so the view (and its stream) can stay. The
    /// callback is ignored because it carries a fresh token on every send.
    pub fn same_content(&self, other: &Self) -> bool {
        self.content_only() == other.content_only()
    }

    fn content_only(&self) -> Self {
        Self {
            duration: 0,
            tts: None,
            tts_language: None,
            sound: None,
            sound_volume: None,
            bring_to_front: false,
            callback: None,
            clock: None,
            ..self.clone()
        }
    }

    pub fn from_json(json: &[u8]) -> Result<Self> {
        match serde_json::from_slice(json) {
            Ok(Value::Object(o)) => Self::parse(&Fields(&o)),
            _ => Err(ProtocolError("body is not a JSON object".into())),
        }
    }

    /// A multipart upload: every value is text, and the picture is a file part.
    pub fn from_form(form: &HashMap<String, String>, image: Option<Arc<[u8]>>) -> Result<Self> {
        // structured values cannot travel as text; the integration drops or stringifies them
        let values: Map<_, _> = form
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "media" | "buttons" | "clock" | "callback"))
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let fields = Fields(&values);
        let mut popup = Self::parse(&fields)?;
        if let Some(data) = image {
            popup.media = Some(Media::Upload { data, width: fields.double("imageWidth")?.unwrap_or(480.0) });
        }
        Ok(popup)
    }

    fn parse(f: &Fields) -> Result<Self> {
        let no_label = || ProtocolError("a button needs an id and a label".into());
        let mut buttons = vec![];
        for b in f.objects("buttons")? {
            buttons.push(Button {
                id: b.text("id")?.ok_or_else(no_label)?,
                label: b.text("label")?.ok_or_else(no_label)?,
                keep_open: b.bool("keepOpen")?,
            });
        }
        let clock = match f.object("clock")? {
            Some(c) => Some(ClockReport {
                seconds: c.int("seconds")?.unwrap_or(0),
                running: c.bool("running")?.unwrap_or(false),
                max_ahead: c.int("maxAhead")?.unwrap_or(6).clamp(0, 60),
            }),
            None => None,
        };
        Ok(Self {
            duration: f.int("duration")?.unwrap_or(30),
            id: f.text("id")?,
            position: f.position()?.unwrap_or(Position::TopRight),
            title: f.text("title")?,
            message: f.text("message")?,
            background_color: f.text("backgroundColor")?,
            title_color: f.text("titleColor")?,
            message_color: f.text("messageColor")?,
            title_size: f.double("titleSize")?.unwrap_or(16.0),
            message_size: f.double("messageSize")?.unwrap_or(12.0),
            media: f.object("media")?.map(|m| Media::parse(&m)).transpose()?.flatten(),
            icon: f.text("icon")?,
            icon_on_right: f.text("iconPosition")?.is_some_and(|p| p.eq_ignore_ascii_case("right")),
            icon_width: f.double("iconWidth")?.unwrap_or(96.0),
            tts: f.text("tts")?,
            tts_language: f.text("ttsLanguage")?,
            urgency: f.text("urgency")?,
            border_color: f.text("borderColor")?,
            border_width: f.double("borderWidth")?,
            corner_radius: f.double("cornerRadius")?,
            show_progress: f.bool("showProgress")?.unwrap_or(false),
            clock,
            buttons,
            callback: f.text("callback")?,
            dismiss_screensaver: f.bool("dismissScreensaver")?.unwrap_or(true),
            sound: f.text("sound")?,
            sound_volume: f.double("soundVolume")?,
            button_size: f.double("buttonSize")?,
            button_color: f.text("buttonColor")?,
            button_focus_color: f.text("buttonFocusColor")?,
            button_text_color: f.text("buttonTextColor")?,
            button_border_color: f.text("buttonBorderColor")?,
            button_corner_radius: f.double("buttonCornerRadius")?,
            padding: f.double("padding")?,
            animation: f.text("animation")?,
            opacity: f.double("opacity")?,
            bring_to_front: f.bool("bringToFront")?.unwrap_or(false),
            live_badge: f.bool("liveBadge")?.unwrap_or(false),
            live_badge_color: f.text("liveBadgeColor")?,
            live_badge_position: f.text("liveBadgePosition")?,
            media_full_bleed: f.bool("mediaFullBleed")?.unwrap_or(false),
            buttons_inline: f.bool("buttonsInline")?.unwrap_or(false),
            stack: f.text("stack")?,
            fullscreen: f.bool("fullscreen")?.unwrap_or(false),
            width: f.double("width")?,
            buttons_keep_open: f.bool("buttonsKeepOpen")?.unwrap_or(false),
            touch: f.bool("touch")?.unwrap_or(true),
        })
    }
}
