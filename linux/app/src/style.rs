//! What a popup looks like: what the sender asked for, with the chosen look filling the gaps.

use crate::preferences::Look;
use gtk::gdk;
use pipup_desktop_core::PopupProps;
use std::fmt::Write;

/// `#RRGGBB` or Android's `#AARRGGBB`. None for anything else, so a typo falls back to the default instead of losing the
/// popup.
pub fn color(text: Option<&str>) -> Option<gdk::RGBA> {
    let digits = text?.strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let part = |shift: u32| (value >> shift & 255) as f32 / 255.0;
    Some(gdk::RGBA::new(part(16), part(8), part(0), if digits.len() == 8 { part(24) } else { 1.0 }))
}

const WHITE: gdk::RGBA = gdk::RGBA::WHITE;

pub struct Style {
    /// None follows the desktop's light or dark mode.
    pub background: Option<gdk::RGBA>,
    pub title: Option<gdk::RGBA>,
    pub message: Option<gdk::RGBA>,
    pub border: gdk::RGBA,
    pub border_width: f64,
    pub corner_radius: f64,
}

impl Style {
    pub fn new(props: &PopupProps, look: Look) -> Self {
        let preset = match props.urgency.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("info") => Some((4.0, "#2196F3")),
            Some("warning") => Some((6.0, "#FF9800")),
            Some("critical") => Some((8.0, "#F44336")),
            _ => None,
        };
        let classic = look == Look::Classic;
        let or_none = if props.border_color.is_some() { 4.0 } else { 0.0 };
        let border_width = props.border_width.or(preset.map(|p| p.0)).unwrap_or(or_none).max(0.0);
        let background = color(props.background_color.as_deref()).or(classic.then(|| gdk::RGBA::new(0.0, 0.0, 0.0, 0.8)));
        let usual_radius = if !classic {
            12.0
        } else if border_width > 0.0 {
            8.0
        } else {
            0.0
        };
        // a painted background keeps the white text its sender designed for
        let standard = background.map(|_| WHITE);
        Self {
            background,
            title: color(props.title_color.as_deref()).or(standard),
            message: color(props.message_color.as_deref()).or(standard),
            border: color(props.border_color.as_deref()).or(color(preset.map(|p| p.1))).unwrap_or(WHITE),
            border_width,
            corner_radius: props.corner_radius.unwrap_or(usual_radius).max(0.0),
        }
    }

    /// The style sheet of one popup, whose parts all sit under the class `name`.
    pub fn sheet(&self, name: &str, props: &PopupProps, scale: f64, look: Look) -> String {
        let mut css = String::new();
        let mut rule = |part: &str, body: String| writeln!(css, ".{name}{part} {{ {body} }}").expect("a string takes everything");
        let radius = self.corner_radius * scale;
        let paint = self.background.map_or(String::new(), |c| format!("background: {c}; color: white;"));
        // the outline is drawn over the picture, the border under it
        let edge = if self.border_width > 0.0 {
            let width = (self.border_width * scale).max(1.0);
            format!("outline: {width:.2}px solid {}; outline-offset: -{width:.2}px;", self.border)
        } else if self.background.is_none() {
            "outline: 1px solid alpha(currentColor, .15); outline-offset: -1px;".into()
        } else {
            "outline: none;".into()
        };
        rule("", format!("border-radius: {radius:.2}px; {paint} {edge}"));
        // text shrinks with the layout but stays readable at desk distance
        let size = |asked: f64| (asked * scale).max(11.0);
        let ink = |c: Option<gdk::RGBA>, or: &str| c.map_or(or.to_owned(), |c| format!("color: {c};"));
        rule(" .title", format!("font-size: {:.2}px; {}", size(props.title_size), ink(self.title, "")));
        rule(" .message", format!("font-size: {:.2}px; {}", size(props.message_size), ink(self.message, "opacity: .85;")));
        rule(" .countdown", ink(self.title, ""));
        let badge = color(props.live_badge_color.as_deref()).unwrap_or(gdk::RGBA::new(1.0, 0.647, 0.0, 1.0));
        rule(
            " .badge",
            format!(
                "background: {badge}; font-size: {:.2}px; border-radius: {:.2}px; padding: {:.2}px {:.2}px; margin: {:.2}px;",
                (14.0 * scale).max(10.0),
                14.0 * scale,
                3.0 * scale,
                9.0 * scale,
                12.0 * scale
            ),
        );
        self.buttons(&mut rule, props, scale, look);
        css
    }

    /// The desktop's own buttons, unless the sender styles them or the classic look is chosen.
    fn buttons(&self, rule: &mut impl FnMut(&str, String), props: &PopupProps, scale: f64, look: Look) {
        let asked = props.button_size.unwrap_or(14.0);
        let (x, y) = ((asked / 14.0 * 24.0 * scale).max(8.0), (asked / 14.0 * 10.0 * scale).max(4.0));
        rule(" button.choice", format!("font-size: {:.2}px; padding: {y:.2}px {x:.2}px;", (asked * scale).max(11.0)));
        let is_styled = [&props.button_color, &props.button_focus_color, &props.button_text_color, &props.button_border_color];
        if is_styled.iter().all(|c| c.is_none()) && props.button_corner_radius.is_none() && look == Look::Native {
            if self.background.is_some() {
                rule(" button.choice", "color: white; background: rgba(255,255,255,.15);".into());
                rule(" button.choice:hover", "background: rgba(255,255,255,.25);".into());
                rule(" button.choice:active", "background: rgba(255,255,255,.35);".into());
            }
            return;
        }
        // the TV app's button, with its focus colour shown under the pointer
        let or = |text: &Option<String>, other: gdk::RGBA| color(text.as_deref()).unwrap_or(other);
        let fill = or(&props.button_color, gdk::RGBA::new(1.0, 1.0, 1.0, 0.2));
        let active = or(&props.button_focus_color, gdk::RGBA::new(0.161, 0.475, 1.0, 1.0));
        let ink = or(&props.button_text_color, WHITE);
        let (edge, active_edge) = (or(&props.button_border_color, gdk::RGBA::new(1.0, 1.0, 1.0, 0.4)), or(&props.button_border_color, WHITE));
        let radius = props.button_corner_radius.unwrap_or(12.0).max(0.0) * scale;
        rule(" button.choice", format!("background: {fill}; color: {ink}; border-radius: {radius:.2}px; box-shadow: inset 0 0 0 1px {edge};"));
        rule(" button.choice:hover", format!("background: {active}; box-shadow: inset 0 0 0 1px {active_edge};"));
        rule(" button.choice:active", format!("background: {active}; box-shadow: inset 0 0 0 1px {active_edge}; opacity: .85;"));
    }
}

/// What all popups have in common.
/// Adds the rules all popups share. After GTK has started.
pub fn prepare() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(SHEET);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

const SHEET: &str = "
window.popup { background: none; box-shadow: none; }
.card { background: var(--popover-bg-color); color: var(--popover-fg-color); }
.card .title { font-weight: 600; }
.card button.choice { min-height: 0; min-width: 0; font-weight: 600; }
.card button.control { min-width: 20px; min-height: 20px; padding: 0; border-radius: 10px; -gtk-icon-size: 12px;
    color: white; background: rgba(32,32,32,.82); box-shadow: inset 0 0 0 1px rgba(255,255,255,.3); }
.card button.control:hover { background: rgb(69,69,69); box-shadow: inset 0 0 0 1px white; }
.card .media { background: black; color: white; }
.card .media.transparent { background: none; }
.card .badge { color: white; font-weight: 700; }
.card .trouble { background: rgba(0,0,0,.6); color: white; border-radius: 14px; padding: 5px 10px; font-size: 13px; }
.card .tile-label { background: rgba(0,0,0,.55); color: white; border-radius: 6px; padding: 2px 8px; margin: 6px 8px; font-size: 12px; font-weight: 500; }
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_android_colors() {
        assert_eq!(color(Some("#FF0000")), Some(gdk::RGBA::RED));
        assert_eq!(color(Some("#80000000")).map(|c| (c.alpha() * 255.0).round()), Some(128.0));
        for wrong in ["red", "#12345", "#GG0000", "", "#+12345", "#1234567"] {
            assert_eq!(color(Some(wrong)), None, "{wrong}");
        }
    }
}
