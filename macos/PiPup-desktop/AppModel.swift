import AppKit
import PiPupDesktopKit
import ServiceManagement

/// Lets the contract tests run a second copy with its own settings and port. Debug builds only.
enum TestOverrides {
    #if DEBUG
    private static let environment = ProcessInfo.processInfo.environment
    static var defaults: UserDefaults? { environment["PIPUP_TEST_SUITE"].flatMap(UserDefaults.init(suiteName:)) }
    static var port: UInt16? { environment["PIPUP_TEST_PORT"].flatMap(UInt16.init) }
    #else
    static var defaults: UserDefaults? { nil }
    static var port: UInt16? { nil }
    #endif
}

/// Preferences, kept in UserDefaults.
@MainActor @Observable
final class Preferences: DeviceSettings {
    enum Look: String, CaseIterable { case native, classic }

    @ObservationIgnored private let defaults: UserDefaults

    let deviceID: String
    var deviceName: String { didSet { defaults.set(deviceName, forKey: "deviceName") } }
    var webhook: String? { didSet { defaults.set(webhook, forKey: "webhook") } }
    var updateSource: String? { didSet { defaults.set(updateSource, forKey: "updateSource") } }
    var updateChecks: Bool { didSet { defaults.set(updateChecks, forKey: "updateChecks") } }
    var trustedAddresses: [String] { didSet { defaults.set(trustedAddresses, forKey: "trustedAddresses") } }
    var onlyTrusted: Bool { didSet { defaults.set(onlyTrusted, forKey: "onlyTrusted") } }
    /// Multiplies the automatic fit-to-screen scale.
    var sizeFactor: Double { didSet { defaults.set(sizeFactor, forKey: "sizeFactor") } }
    var look: Look { didSet { defaults.set(look.rawValue, forKey: "look") } }
    /// `mainScreen`, `pointerScreen` or the id of one display.
    var screen: String { didSet { defaults.set(screen, forKey: "screen") } }
    static let mainScreen = "main", pointerScreen = "pointer"
    var rememberPlacements: Bool { didSet { defaults.set(rememberPlacements, forKey: "rememberPlacements") } }
    /// Where popups were dragged to, by popup id.
    var placements: [String: Placement] {
        didSet { defaults.set(try? JSONEncoder().encode(placements), forKey: "placements") }
    }
    var muteAll: Bool { didSet { defaults.set(muteAll, forKey: "muteAll") } }
    /// Escape closes popups. Off by default, because the app in use then misses that key press.
    var escapeDismisses: Bool { didSet { defaults.set(escapeDismisses, forKey: "escapeDismisses") } }
    /// 0 to 1, on top of the volume a popup asks for.
    var soundVolume: Double { didSet { defaults.set(soundVolume, forKey: "soundVolume") } }
    var speechVolume: Double { didSet { defaults.set(speechVolume, forKey: "speechVolume") } }
    /// Name of a macOS alert sound, for popups that ask for the default chime.
    var chime: String { didSet { defaults.set(chime, forKey: "chime") } }
    /// Identifier of a voice; nil follows the system setting.
    var voice: String? { didSet { defaults.set(voice, forKey: "voice") } }
    // What Home Assistant may do to this Mac. All off until switched on here.
    var allowVolume: Bool { didSet { defaults.set(allowVolume, forKey: "allowVolume") } }
    var allowDisplay: Bool { didSet { defaults.set(allowDisplay, forKey: "allowDisplay") } }
    var allowApps: Bool { didSet { defaults.set(allowApps, forKey: "allowApps") } }
    var allowPlayback: Bool { didSet { defaults.set(allowPlayback, forKey: "allowPlayback") } }
    var didSetUp: Bool { didSet { defaults.set(didSetUp, forKey: "didSetUp") } }

    init(defaults: UserDefaults = TestOverrides.defaults ?? .standard) {
        self.defaults = defaults
        defaults.register(defaults: ["updateChecks": true, "onlyTrusted": true, "sizeFactor": 1.0, "rememberPlacements": true,
                                     "soundVolume": 1.0, "speechVolume": 1.0])
        // Home Assistant recognises this Mac by this id, so it must never change
        if let id = defaults.string(forKey: "deviceID") {
            deviceID = id
        } else {
            deviceID = UUID().uuidString.lowercased()
            defaults.set(deviceID, forKey: "deviceID")
        }
        deviceName = defaults.string(forKey: "deviceName") ?? HostInfo.computerName
        webhook = defaults.string(forKey: "webhook")
        updateSource = defaults.string(forKey: "updateSource")
        updateChecks = defaults.bool(forKey: "updateChecks")
        trustedAddresses = defaults.stringArray(forKey: "trustedAddresses") ?? []
        onlyTrusted = defaults.bool(forKey: "onlyTrusted")
        sizeFactor = defaults.double(forKey: "sizeFactor")
        look = defaults.string(forKey: "look").flatMap(Look.init) ?? .native
        screen = defaults.string(forKey: "screen") ?? Self.mainScreen
        rememberPlacements = defaults.bool(forKey: "rememberPlacements")
        placements = defaults.data(forKey: "placements")
            .flatMap { try? JSONDecoder().decode([String: Placement].self, from: $0) } ?? [:]
        muteAll = defaults.bool(forKey: "muteAll")
        escapeDismisses = defaults.bool(forKey: "escapeDismisses")
        soundVolume = defaults.double(forKey: "soundVolume")
        speechVolume = defaults.double(forKey: "speechVolume")
        chime = defaults.string(forKey: "chime") ?? "Glass"
        voice = defaults.string(forKey: "voice")
        allowVolume = defaults.bool(forKey: "allowVolume")
        allowDisplay = defaults.bool(forKey: "allowDisplay")
        allowApps = defaults.bool(forKey: "allowApps")
        allowPlayback = defaults.bool(forKey: "allowPlayback")
        didSetUp = defaults.bool(forKey: "didSetUp")
    }
}

/// Owns the device, its server and the windows, and mirrors their state for the UI.
@MainActor @Observable
final class AppModel {
    enum Connection: Equatable {
        case starting
        case waiting
        case connected
        case failed(String)
    }

    let preferences: Preferences
    @ObservationIgnored let device: Device
    @ObservationIgnored let sounds: Sounds
    @ObservationIgnored private let controls: MacControls
    @ObservationIgnored private let windows: PopupWindows
    @ObservationIgnored private let screen = ScreenMonitor()
    @ObservationIgnored private var server: HTTPServer!
    @ObservationIgnored private var resume: Task<Void, Never>?

    private(set) var serverStatus: HTTPServer.Status = .starting
    private(set) var popupCount = 0
    private(set) var integrationVersion: String?
    private(set) var lastContact: Date?
    private(set) var blockedAddress: String?
    private(set) var pausedUntil: Date?
    private(set) var recent: [PopupProps] = []

    init(preferences: Preferences = Preferences()) {
        self.preferences = preferences
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        device = Device(settings: preferences, host: .current, appVersion: version)
        controls = MacControls(preferences: preferences)
        device.controls = controls
        sounds = Sounds(preferences: preferences)
        windows = PopupWindows(preferences: preferences, sounds: sounds)
        windows.onClose = { [device] in device.store.remove(id: $0, reason: .closed) }
        windows.onButton = { [device] in device.press($0, on: $1) }
        windows.onMedia = { [device] in device.noteMedia(key: $0, firstFrameMs: $1, problem: $2) }
        device.store.presenter = windows
        device.onChange = { [weak self] in self?.refresh() }

        server = HTTPServer(
            port: TestOverrides.port ?? HTTPServer.defaultPort,
            announcement: announcement,
            onStatus: { [weak self] status in Task { @MainActor in self?.serverStatus = status } },
            handler: { [weak self, device, windows, preferences] request in
                #if DEBUG
                if let reply = await TestHooks.handle(request, windows: windows, preferences: preferences, model: self) { return reply }
                #endif
                return await device.handle(request)
            }
        )
        windows.onWake = { [screen] in screen.endScreensaver() }
        screen.onChange = { [device, sounds] on, dreaming in
            device.setScreen(on: on, dreaming: dreaming)
            sounds.isQuiet = !on
        }
    }

    func start() {
        screen.start()
        server.start()
        device.announceStart()
        refresh()
    }

    var connection: Connection {
        switch serverStatus {
        case .starting: .starting
        case .failed(let reason): .failed(reason)
        case .running: preferences.webhook == nil ? .waiting : .connected
        }
    }

    var port: UInt16? { if case .running(let port) = serverStatus { port } else { nil } }

    private var announcement: HTTPServer.Announcement {
        .init(id: preferences.deviceID, name: preferences.deviceName, version: device.version)
    }

    func rename(_ name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != preferences.deviceName else { return }
        preferences.deviceName = name
        server.update(announcement)
    }

    private func refresh() {
        popupCount = device.store.entries.count
        integrationVersion = device.integrationVersion
        lastContact = device.lastContact
        blockedAddress = device.blockedAddress
        if let last = device.store.last?.props, last != recent.first {
            recent.removeAll { $0.id != nil && $0.id == last.id }
            recent.insert(last, at: 0)
            recent = Array(recent.prefix(8))
        }
    }

    // MARK: Actions

    func resetPlacements() { windows.resetPlacements() }

    func dismissAll() { device.store.removeAll(reason: .closed) }

    func pause(until date: Date) {
        dismissAll()
        device.store.isPaused = true
        pausedUntil = date
        resume?.cancel()
        resume = Task { [weak self] in
            // checked each minute so a Mac that slept through the end resumes on wake
            while Date() < date {
                let wait = min(60, max(0.1, date.timeIntervalSinceNow))
                guard (try? await Task.sleep(for: .seconds(wait))) != nil else { return }
            }
            self?.endPause()
        }
    }

    func endPause() {
        resume?.cancel()
        resume = nil
        device.store.isPaused = false
        pausedUntil = nil
    }

    /// Shows a popup from the menu, even while popups are paused.
    func showLocally(_ popup: PopupProps) {
        let paused = device.store.isPaused
        device.store.isPaused = false
        device.store.notify(popup)
        device.store.isPaused = paused
    }

    func showTest() {
        var popup = PopupProps()
        popup.id = "pipup-test"
        popup.title = "PiPup-desktop is working"
        popup.message = "Popups from Home Assistant will appear like this."
        popup.duration = 10
        showLocally(popup)
    }

    func resetPairing() { device.forgetPairing() }

    var opensAtLogin: Bool {
        get { SMAppService.mainApp.status == .enabled }
        set {
            do {
                if newValue { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            } catch {
                NSAlert(error: error).runModal()
            }
        }
    }
}
