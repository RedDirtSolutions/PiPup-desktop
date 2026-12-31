import AppKit
import PiPupDesktopKit
import SwiftUI

/// Puts popups on screen, one floating panel each, stacks them and lets people drag them.
@MainActor
final class PopupWindows: PopupPresenter {
    var onClose: ((String) -> Void)?
    var onButton: ((PopupProps.Button, String) -> Void)?
    var onMedia: ((_ key: String, _ firstFrameMs: Int?, _ problem: String?) -> Void)?

    /// A popup wants to be seen although the screensaver is running.
    var onWake: (() -> Void)?

    let escape = EscapeKey()
    private let preferences: Preferences
    let sounds: Sounds
    /// Stacking order, oldest first.
    private(set) var panels: [PopupPanel] = []
    private var observer: NSObjectProtocol?
    private var wasMuted: Bool

    init(preferences: Preferences, sounds: Sounds) {
        self.preferences = preferences
        self.sounds = sounds
        wasMuted = preferences.muteAll
        escape.onPress = { [weak self] in
            guard let self else { return }
            for panel in panels where panel.answersEscape { onClose?(panel.key) }
        }
        observer = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.redrawAll() }
        }
        observePreferences()
    }

    // MARK: PopupPresenter

    func show(_ popup: PopupStore.Entry) {
        panels.first { $0.key == popup.key }.map { leave($0, .none) }
        if popup.props.dismissScreensaver { onWake?() }
        let panel = PopupPanel(key: popup.key)
        adopt(popup, in: panel)
        panel.onDrop = { [weak self] in self?.dropped($0) }
        panel.onResize = { [weak self] in self?.arrange() }
        if preferences.rememberPlacements, let saved = preferences.placements[popup.key], !popup.props.coversScreen,
           NSScreen.with(id: saved.screen) != nil {
            panel.placement = saved
        }
        panel.screenID = panel.placement?.screen ?? chosenScreen?.id
        panels.append(panel)
        draw(panel)
        arrange()
        enter(panel)
        sounds.announce(popup.props, key: popup.key)
    }

    func redraw(_ popup: PopupStore.Entry) {
        guard let panel = panels.first(where: { $0.key == popup.key }) else { return show(popup) }
        speakIfNew(popup, on: panel)
        adopt(popup, in: panel)
        draw(panel)
        panel.alphaValue = panel.restingAlpha
        arrange()
    }

    func refresh(_ popup: PopupStore.Entry) {
        guard let panel = panels.first(where: { $0.key == popup.key }) else { return }
        speakIfNew(popup, on: panel)
        adopt(popup, in: panel)
        if panel.countdown != nil { draw(panel) }
        claimEscape()
    }

    private func adopt(_ popup: PopupStore.Entry, in panel: PopupPanel) {
        panel.entry = popup
        panel.countdown = Countdown(popup.props)
        panel.clock.update(popup.props.clock)
    }

    /// Updates stay silent, except when there is something new to say.
    private func speakIfNew(_ popup: PopupStore.Entry, on panel: PopupPanel) {
        guard popup.props.tts != panel.entry?.props.tts else { return }
        sounds.speak(popup.props.tts, language: popup.props.ttsLanguage, key: popup.key)
    }

    private func claimEscape() {
        escape.claim(preferences.escapeDismisses && panels.contains(where: \.answersEscape))
    }

    func remove(_ popup: PopupStore.Entry, reason: PopupStore.RemovalReason) {
        guard let panel = panels.first(where: { $0.key == popup.key }) else { return }
        // the sender's animation belongs to a popup running out; anything else goes at once
        if reason == .closed || reason == .button { sounds.stop(popup.key) }
        let quick: PopupAnimation = preferences.look == .native ? .fade : .none
        leave(panel, reason == .expired ? animation(for: panel) : quick)
        arrange()
    }

    // MARK: Placing

    /// Forget where popups were dragged and line them up again.
    func resetPlacements() {
        preferences.placements = [:]
        for panel in panels where panel.placement != nil {
            panel.placement = nil
            panel.screenID = chosenScreen?.id
        }
        redrawAll()
    }

    private func dropped(_ panel: PopupPanel) {
        let center = CGPoint(x: panel.frame.midX, y: panel.frame.midY)
        guard let screen = NSScreen.screens.max(by: { $0.overlap(panel.frame) < $1.overlap(panel.frame) }) ?? .main else { return }
        let target = screen.frame.contains(center) || screen.overlap(panel.frame) > 0 ? screen : (chosenScreen ?? screen)
        let placement = Placement(of: PopupLayout.keep(panel.frame, in: target.visibleFrame), in: target.visibleFrame,
                                  screen: target.id)
        panel.placement = placement
        // popups without an id share one slot, so there is nothing to remember them by
        if preferences.rememberPlacements, !panel.key.isEmpty { preferences.placements[panel.key] = placement }
        if panel.screenID != target.id {
            panel.screenID = target.id
            draw(panel)  // another screen can mean another scale
        }
        arrange()
    }

    private var chosenScreen: NSScreen? {
        let primary = NSScreen.screens.first
        return switch preferences.screen {
        case Preferences.mainScreen: primary
        case Preferences.pointerScreen: NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? primary
        default: NSScreen.with(id: preferences.screen) ?? primary
        }
    }

    private func screen(of panel: PopupPanel) -> NSScreen? {
        panel.screenID.flatMap(NSScreen.with(id:)) ?? chosenScreen
    }

    private func arrange() {
        claimEscape()
        for (_, group) in Dictionary(grouping: panels, by: { screen(of: $0)?.id }) {
            guard let screen = group.first.flatMap(screen(of:)) else { continue }
            let area = screen.visibleFrame
            var lined: [PopupLayout.Item] = []
            for panel in group where !panel.isDragging {
                guard let props = panel.entry?.props else { continue }
                if let placement = panel.placement {
                    move(panel, to: placement.frame(size: panel.contentSize, in: area))
                } else if props.coversScreen {
                    let size = panel.contentSize
                    move(panel, to: CGRect(x: screen.frame.midX - size.width / 2, y: screen.frame.midY - size.height / 2,
                                           width: size.width, height: size.height))
                } else {
                    lined.append(.init(key: panel.key, size: panel.contentSize, position: props.position, axis: props.stackAxis))
                }
            }
            let frames = PopupLayout.arrange(lined, in: area, scale: PopupLayout.scale(for: area.size) * preferences.sizeFactor)
            for panel in group { if let frame = frames[panel.key], !panel.isDragging { move(panel, to: frame) } }
        }
    }

    /// Popups already on screen glide to a new place; a changed size applies at once.
    private func move(_ panel: PopupPanel, to frame: CGRect) {
        guard panel.target != frame else { return }
        let glide = panel.isVisible && panel.target?.size == frame.size && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        panel.target = frame
        if glide {
            NSAnimationContext.runAnimationGroup { context in
                context.duration = 0.2
                context.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                panel.animator().setFrame(frame, display: true)
            }
        } else {
            panel.setFrame(frame, display: true)
        }
    }

    // MARK: Drawing

    /// Settings changes apply to popups already on screen.
    private func observePreferences() {
        withObservationTracking {
            _ = (preferences.sizeFactor, preferences.look, preferences.screen, preferences.escapeDismisses, preferences.muteAll)
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                for panel in self.panels where panel.placement == nil { panel.screenID = self.chosenScreen?.id }
                self.followMute()
                self.redrawAll()
                self.observePreferences()
            }
        }
    }

    private func followMute() {
        guard preferences.muteAll != wasMuted else { return }
        wasMuted = preferences.muteAll
        if wasMuted { sounds.stopAll() }
        panels.forEach { $0.media?.follow(muteAll: wasMuted) }
    }

    private func redrawAll() {
        panels.forEach(draw)
        arrange()
    }

    private func draw(_ panel: PopupPanel) {
        guard let popup = panel.entry, let screen = screen(of: panel) else { return }
        let area = popup.props.coversScreen ? screen.frame : screen.visibleFrame
        let scale = PopupLayout.scale(for: screen.visibleFrame.size) * preferences.sizeFactor
        let key = popup.key
        prepareMedia(panel, popup.props.media)
        panel.ignoresMouseEvents = !popup.props.touch && popup.props.buttons.isEmpty
        panel.display(AnyView(PopupView(
            props: popup.props, scale: scale, look: preferences.look, hover: panel.hover, media: panel.media,
            clock: panel.clock, countdown: panel.countdown,
            room: popup.props.coversScreen ? area.size
                : area.insetBy(dx: PopupLayout.margin * scale, dy: PopupLayout.margin * scale).size,
            close: { [weak self] in self?.onClose?(key) },
            press: { [weak self] in self?.onButton?($0, key) }
        )))
    }

    /// Keeps a stream that is already running when only the text around it changed.
    private func prepareMedia(_ panel: PopupPanel, _ media: PopupProps.Media?) {
        guard panel.media?.media != media else { return }
        panel.media?.stop()
        panel.media = media.map { MediaModel($0, muteAll: preferences.muteAll) }
        let key = panel.key
        panel.media?.onFirstFrame = { [weak self] in self?.onMedia?(key, $0, nil) }
        panel.media?.onProblem = { [weak self] in self?.onMedia?(key, nil, $0) }
        panel.media?.start()
    }

    // MARK: Animation

    private func animation(for panel: PopupPanel) -> PopupAnimation {
        let asked = PopupAnimation(rawValue: panel.entry?.props.animation?.lowercased() ?? "")
        let animation = asked ?? (preferences.look == .native ? .fade : .none)
        let calm = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        return calm && animation != .none ? .fade : animation
    }

    private func enter(_ panel: PopupPanel) {
        let animation = animation(for: panel), rest = panel.frame
        panel.alphaValue = animation == .none ? panel.restingAlpha : animation == .fade ? 0 : 0.6 * panel.restingAlpha
        panel.setFrame(animation.away(from: rest), display: true)
        // front of its level, without activating the app or taking the keyboard
        panel.orderFrontRegardless()
        guard animation != .none else { return }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.22
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().alphaValue = panel.restingAlpha
            if animation != .fade { panel.animator().setFrame(rest, display: true) }
        }
    }

    private func leave(_ panel: PopupPanel, _ animation: PopupAnimation) {
        panels.removeAll { $0 === panel }
        panel.ignoresMouseEvents = true
        panel.media?.stop()
        panel.clock.stop()
        guard animation != .none else { return panel.close() }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.18
            context.timingFunction = CAMediaTimingFunction(name: .easeIn)
            panel.animator().alphaValue = 0
            if animation != .fade { panel.animator().setFrame(animation.away(from: panel.frame), display: true) }
        } completionHandler: {
            MainActor.assumeIsolated { panel.close() }
        }
    }
}

/// The protocol's animation names. A slide comes from, and leaves to, the named side.
enum PopupAnimation: String {
    case none, fade
    case left = "slide_left", right = "slide_right", top = "slide_top", bottom = "slide_bottom"

    func away(from frame: CGRect) -> CGRect {
        switch self {
        case .none, .fade: frame
        case .left: frame.offsetBy(dx: -frame.width, dy: 0)
        case .right: frame.offsetBy(dx: frame.width, dy: 0)
        case .top: frame.offsetBy(dx: 0, dy: frame.height)
        case .bottom: frame.offsetBy(dx: 0, dy: -frame.height)
        }
    }
}

extension NSScreen {
    /// Survives restarts and reconnecting the display, unlike its number.
    var id: String {
        let number = deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID ?? 0
        guard let uuid = CGDisplayCreateUUIDFromDisplayID(number)?.takeRetainedValue() else { return "\(number)" }
        return CFUUIDCreateString(nil, uuid) as String
    }

    static func with(id: String) -> NSScreen? { screens.first { $0.id == id } }

    fileprivate func overlap(_ other: CGRect) -> CGFloat {
        let shared = frame.intersection(other)
        return shared.isNull ? 0 : shared.width * shared.height
    }
}

/// Whether the pointer is over a popup.
@MainActor @Observable
final class HoverState { var isInside = false }

/// A borderless window that floats over everything, on every Space and over full-screen
/// apps, and never becomes the active window: typing always stays in the app in use.
final class PopupPanel: NSPanel {
    let key: String
    let hover = HoverState()
    var entry: PopupStore.Entry?
    var screenID: String?
    var media: MediaModel?
    let clock = ClockModel()
    var countdown: Countdown?
    /// Set once someone has dragged this popup; it then no longer takes part in stacks.
    var placement: Placement?
    /// Where the popup is, or is gliding to.
    var target: CGRect?
    var onDrop: ((PopupPanel) -> Void)?
    /// The content changed size by itself, e.g. because a picture arrived.
    var onResize: (() -> Void)?
    private(set) var isDragging = false
    /// Replaced by the tests, which send events without moving the real pointer.
    var pointer: (NSEvent) -> CGPoint = { _ in NSEvent.mouseLocation }

    private static let dragThreshold = 4.0
    private var grab: (pointer: CGPoint, origin: CGPoint)?
    private let host: PopupHostingView

    init(key: String) {
        self.key = key
        host = PopupHostingView(rootView: AnyView(EmptyView()))
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        isFloatingPanel = true
        level = .statusBar  // after isFloatingPanel, which sets a lower level of its own
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .none
        title = "PiPup-desktop popup"
        host.hover = hover
        host.onSizeChange = { [weak self] in
            guard let self, isVisible, contentSize != target?.size else { return }
            onResize?()
        }
        host.sizingOptions = .intrinsicContentSize
        contentView = host
    }

    /// Escape leaves popups without a time limit, such as an overlay that stays all day:
    /// they would keep the key from every other app for as long as they are there.
    var answersEscape: Bool {
        guard let props = entry?.props else { return false }
        return !props.indefinite && !ignoresMouseEvents
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    var contentSize: CGSize { host.fittingSize }
    var restingAlpha: CGFloat { min(max(entry?.props.opacity ?? 1, 0), 1) }

    func display(_ view: AnyView) {
        host.rootView = view
        host.layoutSubtreeIfNeeded()
        invalidateShadow()
    }

    /// Dragging works from anywhere on the popup, buttons and video included, so it is
    /// handled before the content sees the events.
    override func sendEvent(_ event: NSEvent) {
        switch event.type {
        case .leftMouseDown:
            grab = (pointer(event), frame.origin)
            super.sendEvent(event)
        case .leftMouseDragged:
            guard let grab else { return super.sendEvent(event) }
            let now = pointer(event)
            let dx = now.x - grab.pointer.x, dy = now.y - grab.pointer.y
            if !isDragging {
                guard hypot(dx, dy) > Self.dragThreshold else { return }
                isDragging = true
                releaseOutside(event)
            }
            setFrameOrigin(CGPoint(x: grab.origin.x + dx, y: grab.origin.y + dy))
        case .leftMouseUp:
            grab = nil
            guard isDragging else { return super.sendEvent(event) }
            isDragging = false
            target = nil
            onDrop?(self)
        default:
            super.sendEvent(event)
        }
    }

    /// A drag that began on a button must not press it: let go of it out of bounds.
    private func releaseOutside(_ event: NSEvent) {
        guard let up = NSEvent.mouseEvent(
            with: .leftMouseUp, location: CGPoint(x: -10_000, y: -10_000), modifierFlags: [], timestamp: event.timestamp,
            windowNumber: windowNumber, context: nil, eventNumber: event.eventNumber, clickCount: 1, pressure: 0
        ) else { return }
        super.sendEvent(up)
    }
}

private final class PopupHostingView: NSHostingView<AnyView> {
    var hover: HoverState?
    var onSizeChange: (() -> Void)?
    private var tracking: NSTrackingArea?
    private var checking = false

    override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        // called during layout, so look at the result afterwards, once
        guard !checking else { return }
        checking = true
        DispatchQueue.main.async { [weak self] in
            self?.checking = false
            self?.onSizeChange?()
        }
    }

    // the first click counts, although the window never becomes active
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        // activeAlways, because the app is never the active one
        let area = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        hover?.isInside = true
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        hover?.isInside = false
    }
}
