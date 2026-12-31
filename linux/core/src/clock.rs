use crate::props::ClockReport;

/// The time behind `{clock}` in a title or message, e.g. a song's position.
///
/// The sender reports it every few seconds and the PC counts in between, but never more than `max_ahead` past the last
/// report, so a player that vanished does not count on. Times are in milliseconds on any steady clock.
#[derive(Debug, Clone)]
pub struct PopupClock {
    start: i32,
    limit: i32,
    since: i64,
    running: bool,
}

impl PopupClock {
    pub const PLACEHOLDER: &str = "{clock}";

    pub fn new(report: ClockReport, now: i64) -> Self {
        let start = report.seconds.max(0);
        let ahead = if report.running { report.max_ahead } else { 0 };
        Self { start, limit: start.saturating_add(ahead), since: now, running: report.running }
    }

    /// Takes a new report. One within a second of what is shown keeps counting smoothly instead of jumping.
    pub fn update(&mut self, report: ClockReport, now: i64) {
        let (shown, told) = (self.seconds(now), report.seconds.max(0));
        if report.running && self.next_tick(now).is_some() && shown.abs_diff(told) <= 1 {
            self.limit = shown.max(told.saturating_add(report.max_ahead));
        } else {
            *self = Self::new(report, now);
        }
    }

    pub fn seconds(&self, now: i64) -> i32 {
        if self.running { self.limit.min(self.counted(now)) } else { self.start }
    }

    /// When the shown value changes next; None when it has stopped.
    pub fn next_tick(&self, now: i64) -> Option<i64> {
        (self.running && self.counted(now) < self.limit).then(|| self.since + (self.elapsed(now) + 1) * 1000)
    }

    pub fn text(&self, now: i64) -> String {
        let s = self.seconds(now);
        if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
    }

    fn elapsed(&self, now: i64) -> i64 {
        ((now - self.since) / 1000).max(0)
    }

    fn counted(&self, now: i64) -> i32 {
        self.start.saturating_add(self.elapsed(now).min(i64::from(i32::MAX)) as i32)
    }
}
