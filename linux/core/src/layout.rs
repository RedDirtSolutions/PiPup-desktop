//! Where popups go on a screen. Pure arithmetic.

use crate::props::{Position, StackAxis};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// A rectangle whose y grows upwards, as in the Mac app. Only the window code knows about pixels and y growing down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }
    pub fn mid_x(&self) -> f64 {
        self.x + self.width / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.y + self.height / 2.0
    }
    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }
    pub fn rounded(self) -> Self {
        Self { x: self.x.round(), y: self.y.round(), ..self }
    }
    pub fn moved(self, dx: f64, dy: f64) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }
}

/// Gap to the screen edge and between stacked popups, in the sender's pixels.
const MARGIN: f64 = 20.0;
const GAP: f64 = 12.0;

/// Senders lay popups out for a 1080p TV. Shrink that canvas to fit, never enlarge it.
pub fn scale(area: Size) -> f64 {
    (area.width / 1920.0).min(area.height / 1080.0).min(1.0)
}

#[derive(Debug, Clone)]
pub struct Item {
    pub key: String,
    pub size: Size,
    pub position: Position,
    pub axis: Option<StackAxis>,
}

/// Frames for `items`, oldest first. Popups without an axis sit at their position and may overlap; the others line up
/// away from the edge. A stack that reaches the far side of the screen continues in a new row or column, so nothing ends
/// up out of sight.
pub fn arrange(items: &[Item], area: Rect, scale: f64) -> HashMap<String, Rect> {
    let (margin, gap) = (MARGIN * scale, GAP * scale);
    let mut frames = HashMap::new();
    let mut stacks: Vec<((Position, StackAxis), Vec<&Item>)> = vec![];
    for item in items {
        match item.axis {
            None => _ = frames.insert(item.key.clone(), place(item.size, item.position, area, margin)),
            Some(axis) => match stacks.iter_mut().find(|(k, _)| *k == (item.position, axis)) {
                Some((_, stack)) => stack.push(item),
                None => stacks.push(((item.position, axis), vec![item])),
            },
        }
    }
    for ((position, axis), stack) in stacks {
        let vertical = axis == StackAxis::Vertical;
        let (dir_x, dir_y) = direction(position);
        let or = |d: f64, other: f64| if d == 0.0 { other } else { d };
        let mut along = 0.0; // from the first popup to the start of the next
        let mut across = 0.0; // from the first row or column to the current one
        let mut thickness: f64 = 0.0;
        let mut first: Option<Rect> = None;
        for item in stack {
            let mut frame = place(item.size, position, area, margin);
            let start = first.unwrap_or(frame);
            if vertical && dir_y == 0.0 {
                // a centred stack grows from the first popup's top edge
                frame.y = start.max_y() - frame.height;
            }
            if !vertical && dir_x == 0.0 {
                frame.x = start.x;
            }
            let moved = |along: f64, across: f64| {
                if vertical {
                    frame.moved(or(dir_x, 1.0) * across, or(dir_y, -1.0) * along)
                } else {
                    frame.moved(or(dir_x, 1.0) * along, or(dir_y, -1.0) * across)
                }
            };
            let mut candidate = moved(along, across);
            let overflows = if vertical {
                candidate.y < area.y - 0.5 || candidate.max_y() > area.max_y() + 0.5
            } else {
                candidate.x < area.x - 0.5 || candidate.max_x() > area.max_x() + 0.5
            };
            if overflows && along > 0.0 {
                across += thickness + gap;
                along = 0.0;
                thickness = 0.0;
                candidate = moved(along, across);
            }
            let frame = keep(candidate, area);
            first.get_or_insert(frame);
            frames.insert(item.key.clone(), frame.rounded());
            along += if vertical { item.size.height } else { item.size.width } + gap;
            thickness = thickness.max(if vertical { item.size.width } else { item.size.height });
        }
    }
    frames
}

fn place(size: Size, position: Position, area: Rect, margin: f64) -> Rect {
    let (dx, dy) = direction(position);
    let at = |d: f64, low: f64, high: f64, mid: f64, length: f64| {
        if d > 0.0 {
            low + margin
        } else if d < 0.0 {
            high - margin - length
        } else {
            mid - length / 2.0
        }
    };
    let x = at(dx, area.x, area.max_x(), area.mid_x(), size.width);
    let y = at(dy, area.y, area.max_y(), area.mid_y(), size.height);
    Rect::new(x, y, size.width, size.height).rounded()
}

/// Moves a frame the least needed to be fully inside; one that is too big keeps its top left corner in view.
pub fn keep(frame: Rect, area: Rect) -> Rect {
    Rect { x: frame.x.min(area.max_x() - frame.width).max(area.x), y: frame.y.max(area.y).min(area.max_y() - frame.height), ..frame }
}

/// The way to the middle of the screen: 1 right/up, -1 left/down, 0 on a centred axis.
fn direction(position: Position) -> (f64, f64) {
    use Position::*;
    let x = match position {
        TopLeft | BottomLeft | CenterLeft => 1.0,
        TopRight | BottomRight | CenterRight => -1.0,
        _ => 0.0,
    };
    let y = match position {
        BottomLeft | BottomRight | BottomCenter => 1.0,
        TopLeft | TopRight | TopCenter => -1.0,
        _ => 0.0,
    };
    (x, y)
}

/// Where someone dragged a popup: a distance from the nearest corner, so it stays put when the popup changes size and
/// still makes sense when the screen does.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub from_right: bool,
    pub from_top: bool,
    pub dx: f64,
    pub dy: f64,
    /// The display it was dropped on.
    pub screen: String,
}

impl Placement {
    pub fn of(frame: Rect, area: Rect, screen: String) -> Self {
        let (from_right, from_top) = (frame.mid_x() > area.mid_x(), frame.mid_y() > area.mid_y());
        Self {
            from_right,
            from_top,
            dx: if from_right { area.max_x() - frame.max_x() } else { frame.x - area.x },
            dy: if from_top { area.max_y() - frame.max_y() } else { frame.y - area.y },
            screen,
        }
    }

    pub fn frame(&self, size: Size, area: Rect) -> Rect {
        let x = if self.from_right { area.max_x() - self.dx - size.width } else { area.x + self.dx };
        let y = if self.from_top { area.max_y() - self.dy - size.height } else { area.y + self.dy };
        keep(Rect::new(x, y, size.width, size.height), area).rounded()
    }
}
