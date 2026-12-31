use crate::props::PopupProps;
use std::{rc::Rc, time::Instant};

#[derive(Debug, Clone)]
pub struct PopupEntry {
    /// Popups without an id share the empty key and replace each other.
    pub key: String,
    pub props: Rc<PopupProps>,
    /// On [`crate::now`]'s clock.
    pub shown_at: i64,
    /// None for a popup that stays until it is closed.
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalReason {
    Expired,
    Cancelled,
    Button,
    Closed,
}

/// What [`PopupStore::notify`] did, for whoever draws the popups.
#[derive(Debug)]
pub enum Notified {
    /// While paused, popups are accepted and remembered but not drawn.
    Paused,
    /// Same content was sent again: only timers, clock and callback changed.
    Refreshed(PopupEntry),
    /// New content for a popup that keeps its window.
    Redrawn(PopupEntry),
    /// A popup that needs a window, and the one it takes the place of.
    Shown { entry: PopupEntry, replaced: Option<PopupEntry> },
}

/// Which popups are on screen, in stacking order (last is on top), and for how long.
#[derive(Default)]
pub struct PopupStore {
    entries: Vec<PopupEntry>,
    last: Option<(Rc<PopupProps>, Instant)>,
    shown_count: u64,
    pub paused: bool,
}

impl PopupStore {
    pub fn entries(&self) -> &[PopupEntry] {
        &self.entries
    }

    pub fn last(&self) -> Option<&(Rc<PopupProps>, Instant)> {
        self.last.as_ref()
    }

    pub fn shown_count(&self) -> u64 {
        self.shown_count
    }

    pub fn notify(&mut self, props: PopupProps, now: i64) -> Notified {
        let props = Rc::new(props);
        self.last = Some((props.clone(), Instant::now()));
        if self.paused {
            return Notified::Paused;
        }
        let key = props.id.clone().unwrap_or_default();
        let expires_at = (!props.indefinite()).then(|| now + i64::from(props.duration) * 1000);
        let index = self.entries.iter().position(|e| e.key == key);

        if let Some(entry) = index.map(|i| &mut self.entries[i])
            && !key.is_empty()
            && entry.props.same_content(&props)
        {
            entry.props = props;
            entry.expires_at = expires_at;
            return Notified::Refreshed(entry.clone());
        }

        self.shown_count += 1;
        let entry = PopupEntry { key, shown_at: now, expires_at, props };
        match index {
            Some(i) if !entry.props.bring_to_front => {
                self.entries[i] = entry.clone();
                Notified::Redrawn(entry)
            }
            _ => {
                let replaced = index.map(|i| self.entries.remove(i));
                self.entries.push(entry.clone());
                Notified::Shown { entry, replaced }
            }
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<PopupEntry> {
        let index = self.entries.iter().position(|e| e.key == key)?;
        Some(self.entries.remove(index))
    }

    /// When the next popup has been up long enough.
    pub fn next_expiry(&self) -> Option<i64> {
        self.entries.iter().filter_map(|e| e.expires_at).min()
    }
}
