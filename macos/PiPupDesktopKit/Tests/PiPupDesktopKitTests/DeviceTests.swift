import Foundation
import Testing
@testable import PiPupDesktopKit

@MainActor private final class Recorder: PopupPresenter {
    var calls: [String] = []
    func show(_ p: PopupStore.Entry) { calls.append("show \(p.key)") }
    func redraw(_ p: PopupStore.Entry) { calls.append("redraw \(p.key)") }
    func refresh(_ p: PopupStore.Entry) { calls.append("refresh \(p.key)") }
    func remove(_ p: PopupStore.Entry, reason: PopupStore.RemovalReason) { calls.append("remove \(p.key) \(reason.rawValue)") }
}

@MainActor private final class MemorySettings: DeviceSettings {
    var deviceID = "id-1", deviceName = "Test Mac"
    var webhook: String?, updateSource: String?
    var updateChecks = true, trustedAddresses: [String] = [], onlyTrusted = true
}

private actor Inbox {
    var posts: [(url: String, body: JSONValue)] = []
    var statuses: [Int]
    init(statuses: [Int] = []) { self.statuses = statuses }
    func take(_ r: URLRequest) -> Int {
        posts.append((r.url!.absoluteString, (try? JSONValue(data: r.httpBody ?? Data())) ?? .null))
        return statuses.isEmpty ? 200 : statuses.removeFirst()
    }
    var events: [String] { posts.compactMap { if case .string(let s)? = $0.body["event"] { s } else { nil } } }
}

@MainActor private func eventually(_ condition: @MainActor () async -> Bool) async -> Bool {
    for _ in 0..<200 {
        if await condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return false
}

@MainActor @Suite struct DeviceTests {
    private let settings = MemorySettings(), recorder = Recorder(), inbox = Inbox()
    private let device: Device

    init() {
        let inbox = inbox
        device = Device(settings: settings, host: HostInfo(model: "MacBook Air", systemVersion: "27.2"), appVersion: "0.1.0",
                        pusher: Pusher(retryDelay: .milliseconds(20)) { await inbox.take($0) })
        device.store.presenter = recorder
    }

    private func post(_ path: String, _ query: [String: String] = [:], json: String? = nil, from: String = "192.168.1.90",
                      headers: [String: String] = [:]) async -> HTTPResponse {
        var h = headers
        if json != nil { h["content-type"] = "application/json" }
        return await device.handle(HTTPRequest(method: "POST", path: path, query: query, headers: h,
                                         body: Data((json ?? "").utf8), remoteAddress: from))
    }

    @Test func updatesInPlaceRedrawsAndReplaces() async {
        for json in [#"{"id":"a","title":"1"}"#, #"{"id":"b"}"#, #"{"id":"a","title":"1","duration":60}"#,
                     #"{"id":"a","title":"2"}"#, #"{"id":"a","title":"3","bringToFront":true}"#, #"{"title":"x"}"#,
                     #"{"title":"x"}"#] {
            #expect(await post("/notify", json: json).status == 200)
        }
        #expect(recorder.calls == ["show a", "show b", "refresh a", "redraw a", "remove a cancelled", "show a", "show ", "redraw "])
        #expect(device.store.entries.map(\.key) == ["b", "a", ""])
    }

    @Test func popupExpiresAndAResendExtendsIt() async {
        _ = await post("/notify", json: #"{"id":"a","duration":1}"#)
        try? await Task.sleep(for: .milliseconds(600))
        _ = await post("/notify", json: #"{"id":"a","duration":1}"#)
        try? await Task.sleep(for: .milliseconds(700))
        #expect(device.store.entries.count == 1)
        #expect(await eventually { device.store.entries.isEmpty })
        #expect(recorder.calls.last == "remove a expired")
    }

    @Test func cancelByIDWithoutIDAndAll() async {
        for id in ["\"a\"", "\"b\"", "null"] { _ = await post("/notify", json: "{\"id\":\(id),\"duration\":0}") }
        #expect(await post("/cancel", ["id": "nope"]).status == 200)
        #expect(device.store.entries.count == 3)
        _ = await post("/cancel")
        #expect(device.store.entries.map(\.key) == ["a", "b"])
        _ = await post("/cancel", ["all": "true"])
        #expect(device.store.entries.isEmpty)
    }

    @Test func pairingPushesStateInOrder() async {
        #expect(await post("/settings", ["webhook": "http://ha:8123/api/webhook/x"]).status == 200)
        _ = await post("/notify", json: #"{"id":"a"}"#)
        _ = await post("/notify", json: #"{"id":"a","title":"new"}"#)
        _ = await post("/cancel", ["id": "a"])
        #expect(await eventually { await inbox.posts.count == 4 })
        #expect(await inbox.events == ["settings", "popup_shown", "popup_replaced", "popup_removed"])
        #expect(await eventually { device.state()["push"]?["lastEvent"] == "popup_removed" })
        #expect(device.state()["push"]?["lastStatus"] == 200)
        let last = await inbox.posts.last!.body
        #expect(last["app"] == "PiPup" && last["reason"] == "cancelled" && last["removedId"] == "a" && last["visible"] == false)
    }

    @Test func onlyThePairedAddressMayTalkToAPairedMac() async {
        #expect(await post("/notify", json: "{}", from: "192.168.1.7").status == 200)
        _ = await post("/settings", ["webhook": "http://ha:8123/x"])
        #expect(await post("/notify", json: "{}", from: "192.168.1.7").status == 403)
        #expect(device.blockedAddress == "192.168.1.7")
        #expect(await post("/notify", json: "{}").status == 200)
        device.trust("192.168.1.7")
        #expect(await post("/notify", json: "{}", from: "192.168.1.7").status == 200 && device.blockedAddress == nil)
        _ = await post("/settings", ["webhook": ""])
        #expect(settings.trustedAddresses.isEmpty && !device.isPaired)
    }

    @Test func webPagesAreRefused() async {
        #expect(await post("/notify", json: "{}", headers: ["origin": "http://evil.example"]).status == 403)
        #expect(device.store.entries.isEmpty)
    }

    @Test func settingsNeverRevealTheWebhook() async {
        #expect(await post("/settings", ["webhook": "ftp://x"]).status == 400)
        let reply = await post("/settings", ["webhook": "http://ha/secret"])
        #expect(!String(decoding: reply.body + device.state().encoded(), as: UTF8.self).contains("secret"))
    }

    @Test func buttonReportsOnceAndCloses() async {
        _ = await post("/notify", json: #"{"id":"a","callback":"http://ha/cb?token=1","buttons":[{"id":"y","label":"Yes"},{"id":"n","label":"No","keepOpen":true}]}"#)
        device.press(device.store.entries[0].props.buttons[1], on: "a")
        #expect(device.store.entries.count == 1)
        device.press(device.store.entries[0].props.buttons[0], on: "a")
        #expect(device.store.entries.isEmpty && recorder.calls.last == "remove a button")
        #expect(await eventually { await inbox.posts.count == 2 })
        #expect(Set(await inbox.posts.map { $0.body["button"] }) == ["y", "n"])
    }

    @Test func pausedPopupsAreAcceptedButNotDrawn() async {
        device.store.isPaused = true
        #expect(await post("/notify", json: #"{"id":"a"}"#).status == 200)
        #expect(recorder.calls.isEmpty && device.state()["lastPopup"]?["id"] == "a")
    }
}

@Suite struct PusherTests {
    @Test func retriesServerErrorsOnceButNotRefusals() async {
        for (status, expected) in [(500, 2), (404, 1), (200, 1)] {
            let inbox = Inbox(statuses: [status, status, status])
            let pusher = Pusher(retryDelay: .milliseconds(10)) { await inbox.take($0) }
            await pusher.push(to: URL(string: "http://ha/x")!, event: "e", body: Data("{}".utf8))
            try? await Task.sleep(for: .milliseconds(150))
            #expect(await inbox.posts.count == expected)
        }
    }
}

extension JSONValue: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(encoded()) }
}

@Suite struct ServerTests {
    @Test func servesOverARealSocketAndFallsBackWhenThePortIsTaken() async throws {
        func start(_ port: UInt16) async -> (HTTPServer, UInt16) {
            let (stream, out) = AsyncStream.makeStream(of: HTTPServer.Status.self)
            let server = HTTPServer(port: port, announcement: nil, onStatus: { out.yield($0) }) { request in
                .text(200, "\(request.remoteAddress) \(request.body.count)")
            }
            server.start()
            for await status in stream { if case .running(let p) = status { return (server, p) } }
            return (server, 0)
        }
        let (a, first) = await start(47979)
        let (b, second) = await start(first)
        defer { a.stop(); b.stop() }
        #expect(second != first && second != 0)
        for _ in 0..<3 {
            var request = URLRequest(url: URL(string: "http://127.0.0.1:\(second)/x")!)
            request.httpMethod = "POST"
            request.httpBody = Data(count: 200_000)
            let (data, _) = try await URLSession.shared.data(for: request)
            #expect(String(decoding: data, as: UTF8.self) == "127.0.0.1 200000")
        }
    }
}
