import AppKit
import PiPupDesktopKit
import SwiftUI

/// Counts the `{clock}` of one popup, waking only when the shown second changes.
@MainActor @Observable
final class ClockModel {
    private(set) var text: String?
    @ObservationIgnored private var clock: PopupClock?
    @ObservationIgnored private var ticker: Task<Void, Never>?

    func update(_ report: PopupProps.Clock?) {
        ticker?.cancel()
        guard let report else {
            clock = nil
            text = nil
            return
        }
        if clock == nil { clock = PopupClock(report) } else { clock?.update(report) }
        text = clock?.text()
        ticker = Task { [weak self] in
            while let next = self?.clock?.nextTick() {
                guard (try? await Task.sleep(until: next, clock: .continuous)) != nil, !Task.isCancelled else { return }
                self?.text = self?.clock?.text()
            }
        }
    }

    func stop() { ticker?.cancel() }

    func fill(_ string: String) -> String {
        guard let text else { return string }
        return string.replacingOccurrences(of: PopupClock.placeholder, with: text)
    }
}

/// The time a popup has left, as a shrinking bar.
struct Countdown: Equatable {
    /// On the clock Core Animation uses.
    var start: CFTimeInterval
    var total: Double

    init?(_ props: PopupProps) {
        guard props.showProgress, !props.indefinite else { return nil }
        start = CACurrentMediaTime()
        total = Double(props.duration)
    }
}

/// Animated by the window server, so a visible countdown costs this app nothing.
struct CountdownBar: NSViewRepresentable {
    let countdown: Countdown
    let color: Color

    func makeNSView(context: Context) -> Bar { Bar() }
    func updateNSView(_ bar: Bar, context: Context) { bar.show(countdown, color: NSColor(color).cgColor) }

    final class Bar: NSView {
        private let fill = CALayer()
        private var shown: Countdown?

        init() {
            super.init(frame: .zero)
            wantsLayer = true
            layer?.masksToBounds = true
            fill.anchorPoint = .zero
            layer?.addSublayer(fill)
            setAccessibilityElement(false)
        }

        @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

        override func layout() {
            super.layout()
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer?.cornerRadius = bounds.height / 2
            fill.bounds = bounds
            fill.position = .zero
            CATransaction.commit()
        }

        func show(_ countdown: Countdown, color: CGColor) {
            fill.backgroundColor = color
            layer?.backgroundColor = color.copy(alpha: 0.2)
            guard countdown != shown else { return }
            shown = countdown
            let shrink = CABasicAnimation(keyPath: "transform.scale.x")
            shrink.fromValue = 1
            shrink.toValue = 0
            shrink.beginTime = countdown.start
            shrink.duration = countdown.total
            shrink.fillMode = .both
            shrink.isRemovedOnCompletion = false
            fill.add(shrink, forKey: "countdown")
        }
    }
}
