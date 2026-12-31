import Foundation

/// What Home Assistant may do to the Mac besides showing popups. Every part is off until the
/// person at the Mac allows it; the app implements this, tests use a stand-in.
@MainActor
public protocol DeviceControls: AnyObject {
    var allowsVolume: Bool { get }
    var allowsDisplay: Bool { get }
    var allowsApps: Bool { get }
    var allowsPlayback: Bool { get }

    /// nil when there is no sound output.
    var volume: SystemVolume? { get }
    /// `level` is 0 to 1. False when the output has no volume of its own, such as HDMI.
    func setVolume(_ level: Double) -> Bool
    func setMuted(_ muted: Bool) -> Bool

    /// Returns whether the display got there.
    func setDisplay(on: Bool) async -> Bool
    var isDisplayOn: Bool { get }

    func installedApps() async -> [InstalledApp]
    /// Returns what went wrong, or nil.
    func open(app: String?, url: URL?) async -> String?
    func send(_ command: PlaybackCommand) -> Bool
}

public struct SystemVolume: Equatable, Sendable {
    public var level: Double
    public var isMuted: Bool
    public var isAdjustable: Bool
    public init(level: Double, isMuted: Bool, isAdjustable: Bool) {
        self.level = level
        self.isMuted = isMuted
        self.isAdjustable = isAdjustable
    }
}

public struct InstalledApp: Equatable, Sendable {
    public var id: String
    public var name: String
    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

/// Raw values are the protocol's key names.
public enum PlaybackCommand: String, CaseIterable, Sendable {
    case playPause = "play_pause", play, pause, stop, next, previous
}

extension Device {
    /// The parts of `/state` that make the integration create its control entities. Only
    /// what is allowed is there, so Home Assistant shows no switch that cannot work.
    func controlState() -> [String: JSONValue] {
        guard let controls else { return [:] }
        var state: [String: JSONValue] = [:]
        if controls.allowsDisplay { state["power"] = ["canWake": true, "canSleep": true, "sleepMethod": "display"] }
        if controls.allowsVolume, let volume = controls.volume { state["volume"] = .object(Self.describe(volume)) }
        if controls.allowsVolume || controls.allowsApps || controls.allowsPlayback {
            var keys = controls.allowsPlayback ? PlaybackCommand.allCases.map(\.rawValue) : []
            if controls.allowsDisplay { keys.append("wakeup") }
            state["control"] = ["launch": .bool(controls.allowsApps), "keys": .array(keys.map(JSONValue.string))]
        }
        return state
    }

    private static func describe(_ v: SystemVolume) -> [String: JSONValue] {
        let percent = (v.level * 100).rounded()
        return ["level": .number(percent), "step": .number(percent), "max": 100, "muted": .bool(v.isMuted),
                "fixed": .bool(!v.isAdjustable), "absolute": .bool(v.isAdjustable)]
    }

    /// nil when the path is not a control request.
    func control(_ request: HTTPRequest) async -> HTTPResponse? {
        let q = request.query
        switch (request.method, request.path) {
        case ("POST", "/power"):
            guard let controls, controls.allowsDisplay else { return Self.notAllowed("Display") }
            return await power(q["state"]?.lowercased(), controls)
        case ("GET", "/volume"), ("POST", "/volume"):
            guard let controls, controls.allowsVolume else { return Self.notAllowed("Volume") }
            guard let volume = controls.volume else { return Self.answer(501, "this Mac has no sound output") }
            return request.method == "GET" ? .json(.object(Self.describe(volume))) : changeVolume(q, volume, controls)
        case ("GET", "/apps"), ("POST", "/apps"):
            guard let controls, controls.allowsApps else { return Self.notAllowed("Apps and links") }
            return .json(["apps": .array(await controls.installedApps().map {
                ["package": .string($0.id), "label": .string($0.name), "tv": false]
            })])
        case ("POST", "/launch"):
            guard let controls, controls.allowsApps else { return Self.notAllowed("Apps and links") }
            return await launch(q, controls)
        case ("POST", "/key"): return await key(q["key"]?.lowercased() ?? "")
        default: return nil
        }
    }

    private static func notAllowed(_ part: String) -> HTTPResponse {
        answer(501, "not allowed on this Mac; turn on \(part) under Control in PiPup-desktop's settings there")
    }

    private static func answer(_ status: Int, _ message: String, _ extra: [String: JSONValue] = [:]) -> HTTPResponse {
        .json(.object(["ok": .bool(status == 200), "message": .string(message)].merging(extra) { $1 }), status: status)
    }

    private func power(_ wanted: String?, _ controls: any DeviceControls) async -> HTTPResponse {
        let on: Bool
        switch wanted {
        case "on", "wake", "true", "1": on = true
        case "off", "sleep", "false", "0": on = false
        case "toggle": on = !controls.isDisplayOn
        default: return .invalid("state must be on, off or toggle")
        }
        let reached = await controls.setDisplay(on: on)
        return .json(["state": .string(on ? "on" : "off"), "ok": true, "method": "display", "reached": .bool(reached),
                      "screenOn": .bool(controls.isDisplayOn)])
    }

    private func changeVolume(_ q: [String: String], _ now: SystemVolume, _ controls: any DeviceControls) -> HTTPResponse {
        let given = [q["level"], q["step"], q["mute"]].compactMap { $0 }.filter { !$0.isEmpty }
        guard given.count == 1 else { return Self.answer(400, "give exactly one of level=0-100, step=up|down, mute=on|off|toggle") }
        let done: Bool
        if let level = q["level"] {
            guard let percent = Double(level), (0...100).contains(percent) else { return Self.answer(400, "level must be 0-100") }
            done = controls.setVolume(percent / 100)
        } else if let step = q["step"]?.lowercased() {
            guard let up = ["up": 1.0, "+": 1, "raise": 1, "down": -1, "-": -1, "lower": -1][step] else {
                return Self.answer(400, "step must be up or down")
            }
            // a sixteenth, like the volume keys
            done = controls.setVolume(min(max(now.level + up / 16, 0), 1))
        } else {
            let muted: Bool
            switch q["mute"]?.lowercased() {
            case "on", "true", "1": muted = true
            case "off", "false", "0": muted = false
            case "toggle": muted = !now.isMuted
            default: return Self.answer(400, "mute must be on, off or toggle")
            }
            done = controls.setMuted(muted)
        }
        let after = Self.describe(controls.volume ?? now)
        return done ? Self.answer(200, "ok", after)
            : Self.answer(501, "the sound output of this Mac has no volume control", after)
    }

    private func launch(_ q: [String: String], _ controls: any DeviceControls) async -> HTTPResponse {
        let app = q["package"].flatMap { $0.isEmpty ? nil : $0 }, link = q["uri"].flatMap { $0.isEmpty ? nil : $0 }
        guard app != nil || link != nil else { return Self.answer(400, "give package=<app> and/or uri=<link>") }
        var url: URL?
        if let link {
            guard let parsed = URL(string: link), let scheme = parsed.scheme?.lowercased() else {
                return Self.answer(400, "uri is not a link")
            }
            // a file could be a program
            guard scheme != "file" else { return Self.answer(400, "files cannot be opened from Home Assistant") }
            url = parsed
        }
        var woke = false
        if controls.allowsDisplay, !controls.isDisplayOn, q["wake"]?.lowercased() != "false" {
            woke = await controls.setDisplay(on: true)
        }
        if let problem = await controls.open(app: app, url: url) { return Self.answer(404, problem) }
        return Self.answer(200, "launched", ["package": .optional(app), "uri": .optional(link), "woke": .bool(woke),
                                             "maybeBlocked": false, "screenOn": .bool(controls.isDisplayOn)])
    }

    private func key(_ name: String) async -> HTTPResponse {
        if name == "wakeup" {
            guard let controls, controls.allowsDisplay else { return Self.notAllowed("Display") }
            let wasOn = controls.isDisplayOn
            let on = await controls.setDisplay(on: true)
            return Self.answer(200, wasOn ? "already awake" : on ? "woke" : "the screen stayed off", ["woke": .bool(on && !wasOn)])
        }
        guard let command = PlaybackCommand(rawValue: name) else {
            let known = PlaybackCommand.allCases.map(\.rawValue).joined(separator: ", ")
            return Self.answer(400, "PiPup-desktop knows these keys: \(known), wakeup")
        }
        guard let controls, controls.allowsPlayback else { return Self.notAllowed("Playback") }
        return controls.send(command) ? Self.answer(200, "sent \(name)") : Self.answer(500, "macOS did not take \(name)")
    }
}
