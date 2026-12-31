#if DEBUG
import AppKit
import PiPupDesktopKit
import WebKit

/// Extra requests for the window tests: where popups are, and clicks and drags on them.
/// Only in Debug builds started with PIPUP_TEST_SUITE.
@MainActor
enum TestHooks {
    static func handle(_ request: HTTPRequest, windows: PopupWindows, preferences: Preferences,
                       model: AppModel?) async -> HTTPResponse? {
        guard TestOverrides.defaults != nil, request.path.hasPrefix("/test/") else { return nil }
        let q = request.query
        func number(_ key: String) -> Double { Double(q[key] ?? "") ?? 0 }
        let panel = windows.panels.first { $0.key == q["key"] }
        switch request.path {
        case "/test/windows":
            let area = NSScreen.screens[0].visibleFrame
            return .json([
                "area": box(area), "scale": .number(PopupLayout.scale(for: area.size) * preferences.sizeFactor),
                "windows": .array(windows.panels.map(describe)), "escape": .bool(windows.escape.isClaimed),
            ])
        case "/test/drag":
            guard let panel else { return .text(404, "no window") }
            let start = CGPoint(x: panel.frame.minX + number("x"), y: panel.frame.maxY - number("y"))
            var at = start
            panel.pointer = { _ in at }
            send(.leftMouseDown, at: at, to: panel)
            for step in 1...10 {
                at = CGPoint(x: start.x + number("dx") * Double(step) / 10, y: start.y + number("dy") * Double(step) / 10)
                send(.leftMouseDragged, at: at, to: panel)
                try? await Task.sleep(for: .milliseconds(5))
            }
            send(.leftMouseUp, at: at, to: panel)
        case "/test/click":
            guard let panel else { return .text(404, "no window") }
            let at = CGPoint(x: panel.frame.minX + number("x"), y: panel.frame.maxY - number("y"))
            panel.pointer = { _ in at }
            send(.leftMouseDown, at: at, to: panel)
            try? await Task.sleep(for: .milliseconds(30))
            send(.leftMouseUp, at: at, to: panel)
        case "/test/frames":
            var out: [String: JSONValue] = [:]
            for panel in windows.panels {
                guard let page = panel.media?.engine as? CameraPage else { continue }
                let quality = "cameras.map(c => [c.video.getVideoPlaybackQuality().totalVideoFrames, c.video.getVideoPlaybackQuality().droppedVideoFrames]).flat()"
                let counts = try? await (page.view as? WKWebView)?.evaluateJavaScript(quality) as? [Double]
                out[panel.key] = .array((counts ?? []).map(JSONValue.number))
            }
            return .json(.object(out))
        case "/test/settings":
            guard let model, let png = await SettingsView.picture(of: q["tab"] ?? "", model: model) else { return .text(500, "no picture") }
            return HTTPResponse(status: 200, contentType: "image/png", body: png)
        case "/test/escape": windows.escape.simulatePress()
        case "/test/set":
            if let on = q["escape"] { preferences.escapeDismisses = on == "true" }
            if let on = q["control"] {
                preferences.allowVolume = on == "true"
                preferences.allowDisplay = on == "true"
                preferences.allowApps = on == "true"
                preferences.allowPlayback = on == "true"
            }
            if let on = q["mute"] { preferences.muteAll = on == "true" }
        case "/test/sounds": return .json(["log": .array(windows.sounds.log.map(JSONValue.string)), "speaking": .bool(windows.sounds.isSpeaking)])
        case "/test/hover": panel?.hover.isInside = q["inside"] == "true"
        case "/test/reset": windows.resetPlacements()
        case "/test/size": preferences.sizeFactor = number("factor")
        case "/test/look": preferences.look = Preferences.Look(rawValue: q["look"] ?? "") ?? .native
        default: return .text(404, "unknown test request")
        }
        return .text(200, "ok")
    }

    private static func describe(_ panel: PopupPanel) -> JSONValue {
        var out: [String: JSONValue] = [
            "key": .string(panel.key), "frame": box(panel.frame), "alpha": .number(panel.alphaValue),
            "level": .number(Double(panel.level.rawValue)), "visible": .bool(panel.isVisible),
            "moved": .bool(panel.placement != nil), "clickThrough": .bool(panel.ignoresMouseEvents),
        ]
        out["allSpaces"] = .bool(panel.collectionBehavior.isSuperset(of: [.canJoinAllSpaces, .fullScreenAuxiliary]))
        out["clock"] = panel.clock.text.map(JSONValue.string) ?? .null
        out["countdown"] = .bool(panel.countdown != nil)
        guard let media = panel.media else { return .object(out) }
        let size = media.pictureSize ?? .zero
        out["media"] = .object([
            "playing": .bool(media.isPlaying), "problem": .string(media.problem ?? ""), "muted": .bool(media.isMuted),
            "width": .number(size.width), "height": .number(size.height),
            "picture": .bool(media.picture != nil), "poster": .bool(media.poster != nil),
        ])
        return .object(out)
    }

    private static func box(_ r: CGRect) -> JSONValue {
        .array([.number(r.minX), .number(r.minY), .number(r.width), .number(r.height)])
    }

    private static func send(_ type: NSEvent.EventType, at point: CGPoint, to panel: PopupPanel) {
        guard let event = NSEvent.mouseEvent(
            with: type, location: panel.convertPoint(fromScreen: point), modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: panel.windowNumber, context: nil,
            eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1
        ) else { return }
        panel.sendEvent(event)
    }
}
#endif
