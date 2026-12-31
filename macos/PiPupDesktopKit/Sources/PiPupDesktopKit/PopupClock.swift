import Foundation

/// The time behind `{clock}` in a title or message, e.g. a song's position.
///
/// The sender reports it every few seconds and the Mac counts in between, but never more
/// than `maxAhead` past the last report, so a player that vanished does not count on.
public struct PopupClock: Equatable, Sendable {
    public static let placeholder = "{clock}"

    private var base: Int
    private var since: ContinuousClock.Instant
    private var running: Bool
    private var limit: Int

    public init(_ report: PopupProps.Clock, now: ContinuousClock.Instant = .now) {
        base = max(0, report.seconds)
        since = now
        running = report.running
        limit = base + (report.running ? report.maxAhead : 0)
    }

    /// Takes a new report. One within a second of what is shown keeps counting smoothly
    /// instead of jumping back and forth.
    public mutating func update(_ report: PopupProps.Clock, now: ContinuousClock.Instant = .now) {
        let shown = seconds(at: now)
        if report.running, nextTick(at: now) != nil, abs(shown - max(0, report.seconds)) <= 1 {
            limit = max(shown, max(0, report.seconds) + report.maxAhead)
        } else {
            self = PopupClock(report, now: now)
        }
    }

    public func seconds(at now: ContinuousClock.Instant = .now) -> Int {
        running ? min(limit, base + elapsed(now)) : base
    }

    /// When the shown value changes next; nil when it has stopped.
    public func nextTick(at now: ContinuousClock.Instant = .now) -> ContinuousClock.Instant? {
        guard running, base + elapsed(now) < limit else { return nil }
        return since + .seconds(elapsed(now) + 1)
    }

    public func text(at now: ContinuousClock.Instant = .now) -> String {
        let s = seconds(at: now)
        let tail = String(format: "%02d", s % 60)
        return s < 3600 ? "\(s / 60):\(tail)" : "\(s / 3600):\(String(format: "%02d", s / 60 % 60)):\(tail)"
    }

    private func elapsed(_ now: ContinuousClock.Instant) -> Int { max(0, Int((now - since).components.seconds)) }
}
