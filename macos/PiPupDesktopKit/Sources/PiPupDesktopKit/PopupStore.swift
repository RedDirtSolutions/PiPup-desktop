import Foundation

/// Draws popups. The app implements this with windows; tests with a recorder.
@MainActor
public protocol PopupPresenter: AnyObject {
    /// Open a window for a popup that was not on screen.
    func show(_ popup: PopupStore.Entry)
    /// Draw new content in the popup's existing window, at rest.
    func redraw(_ popup: PopupStore.Entry)
    /// Same content was sent again: only timers, clock and callback changed.
    func refresh(_ popup: PopupStore.Entry)
    func remove(_ popup: PopupStore.Entry, reason: PopupStore.RemovalReason)
}

/// Which popups are on screen, in stacking order (last is on top), and for how long.
@MainActor
public final class PopupStore {
    public struct Entry: Sendable {
        public let key: String
        public var props: PopupProps
        public var shownAt: ContinuousClock.Instant
    }

    /// Raw values are the protocol's `reason` strings.
    public enum RemovalReason: String, Sendable {
        case expired, cancelled, button
        /// Closed by the person at the Mac; the TV app calls this "back".
        case closed = "back"
    }

    public enum Event: Sendable, Equatable {
        case shown(id: String?)
        case replaced(id: String?)
        case removed(id: String?, reason: RemovalReason)
    }

    public private(set) var entries: [Entry] = []
    public private(set) var last: (props: PopupProps, at: Date)?
    public private(set) var shownCount = 0
    public weak var presenter: (any PopupPresenter)?
    public var onEvent: ((Event) -> Void)?
    /// While paused, popups are accepted and remembered but not drawn.
    public var isPaused = false

    private var timers: [String: Task<Void, Never>] = [:]

    public init() {}

    /// Popups without an id share one slot and replace each other.
    static func key(_ id: String?) -> String { id ?? "" }

    public func notify(_ props: PopupProps) {
        last = (props, Date())
        guard !isPaused else { return }
        let key = Self.key(props.id)
        let index = entries.firstIndex { $0.key == key }

        if let index, !key.isEmpty, entries[index].props.sameContent(as: props) {
            entries[index].props = props
            schedule(entries[index])
            presenter?.refresh(entries[index])
            return
        }

        let entry = Entry(key: key, props: props, shownAt: .now)
        if let index, !props.bringToFront {
            entries[index] = entry
            presenter?.redraw(entry)
        } else {
            if let index { presenter?.remove(entries.remove(at: index), reason: .cancelled) }
            entries.append(entry)
            presenter?.show(entry)
        }
        shownCount += 1
        schedule(entry)
        onEvent?(index == nil ? .shown(id: props.id) : .replaced(id: props.id))
    }

    @discardableResult
    public func remove(id: String?, reason: RemovalReason) -> Bool {
        let key = Self.key(id)
        guard let index = entries.firstIndex(where: { $0.key == key }) else { return false }
        timers.removeValue(forKey: key)?.cancel()
        let entry = entries.remove(at: index)
        presenter?.remove(entry, reason: reason)
        onEvent?(.removed(id: entry.props.id, reason: reason))
        return true
    }

    public func removeAll(reason: RemovalReason) {
        for entry in entries { remove(id: entry.key, reason: reason) }
    }

    private func schedule(_ entry: Entry) {
        timers.removeValue(forKey: entry.key)?.cancel()
        guard !entry.props.indefinite else { return }
        let seconds = entry.props.duration
        timers[entry.key] = Task { [weak self] in
            // ContinuousClock keeps counting while the Mac sleeps
            guard (try? await Task.sleep(for: .seconds(seconds), clock: .continuous)) != nil else { return }
            self?.remove(id: entry.key, reason: .expired)
        }
    }
}
