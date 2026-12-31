import Foundation
import ImageIO

/// What the app has to tell the device about the Mac it runs on.
public struct HostInfo: Sendable, Equatable {
    public var model: String
    public var systemVersion: String
    public init(model: String, systemVersion: String) {
        self.model = model
        self.systemVersion = systemVersion
    }
}

/// Settings that survive a restart. The app backs this with UserDefaults.
@MainActor
public protocol DeviceSettings: AnyObject {
    var deviceID: String { get }
    var deviceName: String { get }
    var webhook: String? { get set }
    var updateSource: String? { get set }
    var updateChecks: Bool { get set }
    /// Addresses that may talk to this Mac once it is paired.
    var trustedAddresses: [String] { get set }
    var onlyTrusted: Bool { get }
}

/// The PiPup device: answers Home Assistant's requests and reports state changes.
@MainActor
public final class Device {
    /// The PiPup app version whose API this implements. The integration compares the
    /// x.y.z core to decide which features it may use.
    public static let compatibleVersion = "1.5.0"

    public let store: PopupStore
    public weak var controls: (any DeviceControls)?
    public let version: String
    public private(set) var integrationVersion: String?
    public private(set) var lastContact: Date?
    /// Latest address that was refused, so the app can offer to allow it.
    public private(set) var blockedAddress: String?
    /// Called when anything above, or the pairing, changes.
    public var onChange: (() -> Void)?

    private let settings: any DeviceSettings
    private let host: HostInfo
    private let pusher: Pusher
    private let startedAt = ContinuousClock.now
    private var pushTail: Task<Void, Never>?
    private var screenOn = true
    /// How the newest popup's stream is doing.
    private var firstFrameMs: Int?
    private var mediaProblem: String?
    private var dreaming = false

    public init(settings: any DeviceSettings, host: HostInfo, appVersion: String, store: PopupStore = PopupStore(),
                pusher: Pusher = Pusher()) {
        self.settings = settings
        self.host = host
        self.store = store
        self.pusher = pusher
        version = "\(Self.compatibleVersion)+mac.\(appVersion)"
        store.onEvent = { [weak self] in self?.popupChanged($0) }
    }

    public var isPaired: Bool { settings.webhook != nil }

    public func setScreen(on: Bool, dreaming: Bool) {
        let changed = on != screenOn
        screenOn = on
        self.dreaming = dreaming
        if changed { push(on ? "screen_on" : "screen_off") }
    }

    public func announceStart() { push("started") }

    /// A button press: tell Home Assistant, then close the popup unless it stays open.
    public func press(_ button: PopupProps.Button, on key: String) {
        guard let props = store.entries.first(where: { $0.key == key })?.props else { return }
        if let callback = props.callback, let url = Self.webURL(callback) {
            let body: JSONValue = [
                "popup": .optional(props.id), "button": .string(button.id), "label": .string(button.label),
                "device": .string(settings.deviceID), "name": .string(settings.deviceName),
            ]
            Task { [pusher] in
                if await !pusher.sendOnce(to: url, body: body.encoded()) { log.error("button callback failed") }
            }
        }
        if !(button.keepOpen ?? props.buttonsKeepOpen) { store.remove(id: key, reason: .button) }
    }

    public func noteMedia(key: String, firstFrameMs: Int?, problem: String?) {
        // only the newest popup is described in `lastPopup`
        guard let last = store.last, PopupStore.key(last.props.id) == key else { return }
        if let firstFrameMs { self.firstFrameMs = firstFrameMs }
        mediaProblem = problem
    }

    public func trust(_ address: String) {
        if !settings.trustedAddresses.contains(address) { settings.trustedAddresses.append(address) }
        blockedAddress = nil
        onChange?()
    }

    public func forgetPairing() {
        settings.webhook = nil
        settings.trustedAddresses = []
        integrationVersion = nil
        lastContact = nil
        blockedAddress = nil
        onChange?()
    }

    // MARK: Requests

    public func handle(_ request: HTTPRequest) async -> HTTPResponse {
        // Browsers put Origin on anything a page may change; controllers never send it.
        if request.headers["origin"] != nil { return .text(403, "requests from a web page are not accepted") }
        guard isAllowed(request.remoteAddress) else {
            if blockedAddress != request.remoteAddress {
                blockedAddress = request.remoteAddress
                onChange?()
            }
            return .text(403, "this Mac only accepts requests from its paired Home Assistant")
        }
        if let v = request.headers["x-ha-pipup-version"] {
            let first = integrationVersion != v
            integrationVersion = String(v.prefix(40))
            lastContact = Date()
            if first { onChange?() }
        }

        if let reply = await control(request) { return reply }
        switch (request.method, request.path) {
        case ("GET", "/state"), ("POST", "/state"): return .json(state())
        case ("GET", "/settings"): return settingsReply()
        case ("POST", "/settings"): return changeSettings(request)
        case ("POST", "/notify"): return notify(request)
        case ("POST", "/cancel"): return cancel(request)
        case ("POST", "/update"): return .text(501, "the Mac app updates itself, not through Home Assistant")
        case ("POST", "/permissions/fix"):
            return .json(["ok": false, "reason": "macOS needs no such permissions"], status: 501)
        case (_, "/click"), (_, "/media"), (_, "/media/art"), (_, "/media/seek"), (_, "/screen.jpg"):
            return .json(["ok": false, "message": "not supported by PiPup-desktop on this Mac"], status: 501)
        default: return .invalid("unknown uri: \(request.path)")
        }
    }

    private func isAllowed(_ address: String) -> Bool {
        guard settings.onlyTrusted, isPaired, !settings.trustedAddresses.isEmpty else { return true }
        return address == "127.0.0.1" || address == "::1" || settings.trustedAddresses.contains(address)
    }

    private func notify(_ request: HTTPRequest) -> HTTPResponse {
        do {
            let type = request.headers["content-type"] ?? "application/json"
            let popup: PopupProps
            if type.lowercased().hasPrefix("application/json") {
                popup = try PopupProps(json: request.body)
            } else if type.lowercased().hasPrefix("multipart/form-data") {
                let form = try MultipartForm(body: request.body, contentType: type)
                if let image = form.files["image"] { try Self.checkPicture(image) }
                popup = try PopupProps(form: form.fields, image: form.files["image"])
            } else {
                throw ProtocolError("invalid content-type")
            }
            firstFrameMs = nil
            mediaProblem = nil
            store.notify(popup)
            return .text(200, store.isPaused ? "accepted; popups are paused on this Mac" : "ok")
        } catch {
            return .invalid("\(error)")
        }
    }

    /// Home Assistant should hear about a broken snapshot, and a few bytes can claim to be
    /// a picture that fills all memory.
    private static func checkPicture(_ data: Data) throws {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = info[kCGImagePropertyPixelWidth] as? Int, let height = info[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { throw ProtocolError("could not decode the uploaded image") }
        guard width.multipliedReportingOverflow(by: height).partialValue <= 64_000_000, width < 65_536, height < 65_536 else {
            throw ProtocolError("image too large (\(width)x\(height))")
        }
    }

    private func cancel(_ request: HTTPRequest) -> HTTPResponse {
        if ["true", "1", "on"].contains(request.query["all"]?.lowercased()) {
            store.removeAll(reason: .cancelled)
            return .text()
        }
        let id = request.query["id"]
        return .text(200, store.remove(id: id, reason: .cancelled) ? "" : "no such popup")
    }

    private func changeSettings(_ request: HTTPRequest) -> HTTPResponse {
        var checks: Bool?
        if let raw = request.query["updateChecks"] {
            switch raw.lowercased() {
            case "true", "1", "on": checks = true
            case "false", "0", "off": checks = false
            default: return .invalid("updateChecks must be true or false")
            }
        }
        let webhook = request.query["webhook"]
        if let webhook, !webhook.isEmpty, Self.webURL(webhook) == nil {
            return .invalid("webhook must be an http(s) URL or empty")
        }
        let source = request.query["updateSource"]
        if let source, !source.isEmpty, !source.hasPrefix("github:"), Self.webURL(source) == nil {
            return .invalid("updateSource must be github:<owner>/<repo> or an http(s) URL")
        }

        if let checks { settings.updateChecks = checks }
        if let source { settings.updateSource = source.isEmpty ? nil : source }
        if let webhook {
            settings.webhook = webhook.isEmpty ? nil : webhook
            if webhook.isEmpty {
                settings.trustedAddresses = []
            } else if !settings.trustedAddresses.contains(request.remoteAddress) {
                settings.trustedAddresses.append(request.remoteAddress)
            }
            onChange?()
            push("settings")
        }
        return settingsReply()
    }

    private func settingsReply() -> HTTPResponse {
        .json([
            "updateChecks": .bool(settings.updateChecks), "updateSource": .optional(settings.updateSource),
            // the address is Home Assistant's secret, so only say whether there is one
            "webhook": .bool(isPaired),
        ])
    }

    private static func webURL(_ text: String) -> URL? {
        guard let url = URL(string: text), ["http", "https"].contains(url.scheme?.lowercased()), url.host() != nil else {
            return nil
        }
        return url
    }

    // MARK: State

    /// The `/state` document. `permissions` is left out on purpose: its presence makes the
    /// integration create entities this Mac cannot back.
    public func state() -> JSONValue {
        let now = ContinuousClock.now
        let lastPush = pusher.last
        func summary(_ e: PopupStore.Entry) -> [String: JSONValue] {
            [
                "id": .optional(e.props.id), "duration": .number(Double(e.props.duration)),
                "indefinite": .bool(e.props.indefinite), "elapsed": .number(Double((now - e.shownAt).components.seconds)),
            ]
        }
        var state: [String: JSONValue] = [
            // the integration only accepts a device that says exactly this
            "app": "PiPup",
            "version": .string(version),
            "id": .string(settings.deviceID),
            "name": .string(settings.deviceName),
            "visible": .bool(!store.entries.isEmpty),
            "screenOn": .bool(screenOn),
            "dreaming": .bool(dreaming),
            "popupsShown": .number(Double(store.shownCount)),
            "uptime": .number(Double((now - startedAt).components.seconds)),
            "device": [
                "model": .string(host.model), "manufacturer": "Apple", "macos": .string(host.systemVersion),
            ],
            "popups": .array(store.entries.map { e in
                .object(summary(e).merging([
                    "position": .string(e.props.position.name), "media": .optional(e.props.media?.typeName),
                ]) { $1 })
            }),
            "update": [
                "checksEnabled": .bool(settings.updateChecks), "source": .optional(settings.updateSource),
                "available": false, "installing": false,
            ],
            "haPipup": ["connected": .optional(integrationVersion)],
            "push": [
                "supported": true, "webhook": .bool(isPaired), "lastEvent": .optional(lastPush?.event),
                "lastStatus": .optional(lastPush?.status), "lastError": .optional(lastPush?.error),
                "lastSecondsAgo": .optional(lastPush.map { Int(Date().timeIntervalSince($0.at)) }),
            ],
        ]
        if let top = store.entries.last { state["popup"] = .object(summary(top)) }
        if let last = store.last {
            state["lastPopup"] = [
                "id": .optional(last.props.id), "position": .string(last.props.position.name),
                "duration": .number(Double(last.props.duration)), "indefinite": .bool(last.props.indefinite),
                "muted": .optional(last.props.media?.muted),
                "media": last.props.media.map { ["type": .string($0.typeName)] } ?? .null,
                "firstFrameMs": .optional(firstFrameMs), "mediaError": .optional(mediaProblem),
                "tts": .bool(last.props.tts?.isEmpty == false), "sound": .bool(last.props.sound?.isEmpty == false),
                "buttons": .number(Double(last.props.buttons.count)),
                "secondsAgo": .number(Double(Int(Date().timeIntervalSince(last.at)))),
            ]
        }
        state.merge(controlState()) { $1 }
        return .object(state)
    }

    private func popupChanged(_ event: PopupStore.Event) {
        switch event {
        case .shown(let id): push("popup_shown", ["shownId": .optional(id)])
        case .replaced(let id): push("popup_replaced", ["shownId": .optional(id), "replacedId": .optional(id)])
        case .removed(let id, let reason):
            push("popup_removed", ["removedId": .optional(id), "reason": .string(reason.rawValue)])
        }
        onChange?()
    }

    private func push(_ event: String, _ extra: [String: JSONValue] = [:]) {
        guard let webhook = settings.webhook, let url = Self.webURL(webhook), case .object(var body) = state() else { return }
        body["event"] = .string(event)
        body.merge(extra) { $1 }
        let data = JSONValue.object(body).encoded()
        // separate tasks have no order of their own, so each push waits for the one before it
        let previous = pushTail
        pushTail = Task { [pusher] in
            await previous?.value
            await pusher.push(to: url, event: event, body: data)
        }
    }
}

extension PopupProps.Media {
    /// nil when the media has no sound.
    var muted: Bool? {
        switch self {
        case .video(let s), .web(let s), .whep(let s): s.muted
        case .grid(let g): g.muted
        case .image, .upload: nil
        }
    }
}
