import Foundation
import Testing
@testable import PiPupDesktopKit

@MainActor private final class FakeControls: DeviceControls {
    var allowsVolume = true, allowsDisplay = true, allowsApps = true, allowsPlayback = true
    var volume: SystemVolume? = SystemVolume(level: 0.5, isMuted: false, isAdjustable: true)
    var isDisplayOn = true
    var opened: [String] = [], sent: [PlaybackCommand] = []
    func setVolume(_ level: Double) -> Bool {
        guard volume?.isAdjustable == true else { return false }
        volume?.level = level
        return true
    }
    func setMuted(_ muted: Bool) -> Bool { volume?.isMuted = muted; return true }
    func setDisplay(on: Bool) async -> Bool { isDisplayOn = on; return true }
    func installedApps() async -> [InstalledApp] { [InstalledApp(id: "com.x", name: "X")] }
    func open(app: String?, url: URL?) async -> String? { opened.append("\(app ?? "-") \(url?.absoluteString ?? "-")"); return nil }
    func send(_ command: PlaybackCommand) -> Bool { sent.append(command); return true }
}

@MainActor private final class Settings: DeviceSettings {
    var deviceID = "id", deviceName = "Mac", webhook: String?, updateSource: String?
    var updateChecks = true, trustedAddresses: [String] = [], onlyTrusted = true
}

@MainActor @Suite struct ControlTests {
    private let controls = FakeControls(), settings = Settings()
    private let device: Device

    init() {
        device = Device(settings: settings, host: HostInfo(model: "Mac", systemVersion: "27"), appVersion: "1")
        device.controls = controls
    }

    private func ask(_ path: String, _ query: [String: String] = [:]) async -> (Int, JSONValue) {
        let r = await device.handle(HTTPRequest(method: "POST", path: path, query: query, headers: [:], body: Data(), remoteAddress: "192.168.1.9"))
        return (r.status, (try? JSONValue(data: r.body)) ?? .null)
    }

    @Test func volume() async {
        #expect(await ask("/volume", ["level": "30"]).1["level"] == 30)
        #expect(await ask("/volume", ["step": "up"]).1["level"] == 36)
        #expect(await ask("/volume", ["mute": "toggle"]).1["muted"] == true)
        for bad in [[:], ["level": "101"], ["level": "nan"], ["step": "sideways"], ["level": "1", "mute": "on"]] {
            #expect(await ask("/volume", bad).0 == 400)
        }
        controls.volume?.isAdjustable = false
        #expect(await ask("/volume", ["level": "30"]).0 == 501)
        #expect(device.state()["volume"]?["fixed"] == true)
    }

    @Test func displayAppsAndKeys() async {
        #expect(await ask("/power", ["state": "off"]).1["reached"] == true)
        #expect(device.state()["power"]?["canSleep"] == true)
        #expect(await ask("/launch", ["package": "com.x", "uri": "https://a.b/c"]).1["woke"] == true)
        #expect(controls.opened == ["com.x https://a.b/c"])
        #expect(await ask("/launch", ["uri": "FILE:///bin/sh"]).0 == 400)
        #expect(await ask("/launch").0 == 400)
        #expect(await ask("/key", ["key": "pause"]).0 == 200)
        #expect(await ask("/key", ["key": "home"]).0 == 400)
        #expect(controls.sent == [.pause])
    }

    @Test func nothingWithoutPermission() async {
        controls.allowsVolume = false
        controls.allowsDisplay = false
        controls.allowsApps = false
        controls.allowsPlayback = false
        for path in ["/volume", "/power", "/apps", "/launch"] { #expect(await ask(path, ["state": "off", "level": "0", "package": "x"]).0 == 501) }
        #expect(await ask("/key", ["key": "play"]).0 == 501)
        let state = device.state()
        #expect(state["power"] == nil && state["control"] == nil && state["volume"] == nil)
        #expect(controls.isDisplayOn && controls.volume?.level == 0.5 && controls.opened.isEmpty && controls.sent.isEmpty)
    }
}
