import AppKit
import AudioToolbox
import CoreAudio
import IOKit.pwr_mgt
import PiPupDesktopKit

/// Volume, display, apps and playback of this Mac.
@MainActor
final class MacControls: DeviceControls {
    private let preferences: Preferences
    init(preferences: Preferences) { self.preferences = preferences }

    var allowsVolume: Bool { preferences.allowVolume }
    var allowsDisplay: Bool { preferences.allowDisplay }
    var allowsApps: Bool { preferences.allowApps }
    var allowsPlayback: Bool { preferences.allowPlayback && Playback.isAvailable }

    // MARK: Volume

    var volume: SystemVolume? {
        guard let output = Self.output else { return nil }
        let level: Float32? = Self.read(output, kAudioHardwareServiceDeviceProperty_VirtualMainVolume)
        let muted: UInt32? = Self.read(output, kAudioDevicePropertyMute)
        return SystemVolume(level: Double(level ?? 1), isMuted: muted == 1,
                            isAdjustable: Self.canSet(output, kAudioHardwareServiceDeviceProperty_VirtualMainVolume))
    }

    func setVolume(_ level: Double) -> Bool {
        guard let output = Self.output else { return false }
        return Self.write(output, kAudioHardwareServiceDeviceProperty_VirtualMainVolume, Float32(level))
    }

    func setMuted(_ muted: Bool) -> Bool {
        guard let output = Self.output else { return false }
        return Self.write(output, kAudioDevicePropertyMute, UInt32(muted ? 1 : 0))
    }

    private static func address(_ selector: AudioObjectPropertySelector,
                                _ scope: AudioObjectPropertyScope = kAudioDevicePropertyScopeOutput) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }

    private static var output: AudioObjectID? {
        var address = address(kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal)
        var id = AudioObjectID(kAudioObjectUnknown), size = UInt32(MemoryLayout<AudioObjectID>.size)
        let status = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &id)
        return status == noErr && id != kAudioObjectUnknown ? id : nil
    }

    private static func read<T: BitwiseCopyable & ExpressibleByIntegerLiteral>(_ device: AudioObjectID,
                                                                              _ selector: AudioObjectPropertySelector) -> T? {
        var address = address(selector), value: T = 0, size = UInt32(MemoryLayout<T>.size)
        guard AudioObjectHasProperty(device, &address) else { return nil }
        return AudioObjectGetPropertyData(device, &address, 0, nil, &size, &value) == noErr ? value : nil
    }

    private static func canSet(_ device: AudioObjectID, _ selector: AudioObjectPropertySelector) -> Bool {
        var address = address(selector), settable: DarwinBoolean = false
        return AudioObjectHasProperty(device, &address)
            && AudioObjectIsPropertySettable(device, &address, &settable) == noErr && settable.boolValue
    }

    private static func write<T: BitwiseCopyable>(_ device: AudioObjectID, _ selector: AudioObjectPropertySelector, _ value: T) -> Bool {
        guard canSet(device, selector) else { return false }
        var address = address(selector), value = value
        return AudioObjectSetPropertyData(device, &address, 0, nil, UInt32(MemoryLayout<T>.size), &value) == noErr
    }

    // MARK: Display

    var isDisplayOn: Bool { CGDisplayIsAsleep(CGMainDisplayID()) == 0 }

    func setDisplay(on: Bool) async -> Bool {
        if on {
            var assertion: IOPMAssertionID = 0
            IOPMAssertionDeclareUserActivity("PiPup-desktop wake request" as CFString, kIOPMUserActiveLocal, &assertion)
            IOPMAssertionRelease(assertion)
        } else if TestOverrides.defaults == nil {  // a test must not blank the screen of whoever runs it
            _ = try? Process.run(URL(filePath: "/usr/bin/pmset"), arguments: ["displaysleepnow"])
        }
        for _ in 0..<30 where isDisplayOn != on { try? await Task.sleep(for: .milliseconds(100)) }
        return isDisplayOn == on
    }

    // MARK: Apps

    func installedApps() async -> [InstalledApp] {
        await Task.detached {
            let manager = FileManager.default
            let folders = manager.urls(for: .applicationDirectory, in: [.localDomainMask, .systemDomainMask, .userDomainMask])
            var found: [String: InstalledApp] = [:]
            for folder in folders.flatMap({ [$0, $0.appending(path: "Utilities")] }) {
                let items = (try? manager.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)) ?? []
                for item in items where item.pathExtension == "app" {
                    guard let id = Bundle(url: item)?.bundleIdentifier, found[id] == nil, id != Bundle.main.bundleIdentifier else { continue }
                    found[id] = InstalledApp(id: id, name: (manager.displayName(atPath: item.path) as NSString).deletingPathExtension)
                }
            }
            return found.values.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        }.value
    }

    func open(app: String?, url: URL?) async -> String? {
        let workspace = NSWorkspace.shared, options = NSWorkspace.OpenConfiguration()
        do {
            if let app {
                guard let place = workspace.urlForApplication(withBundleIdentifier: app) else { return "\(app) is not installed" }
                if let url { _ = try await workspace.open([url], withApplicationAt: place, configuration: options) }
                else { _ = try await workspace.openApplication(at: place, configuration: options) }
            } else if let url {
                guard workspace.urlForApplication(toOpen: url) != nil else { return "no app opens \(url.scheme ?? "such") links" }
                _ = try await workspace.open(url, configuration: options)
            }
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    func send(_ command: PlaybackCommand) -> Bool { Playback.send(command) }
}

/// Play, pause and skip in whichever app is playing.
///
/// macOS has no public call for this, so it uses the one behind the media keys and Control
/// Center. It is looked up while running: should a macOS update remove it, playback control
/// disappears and the rest keeps working.
@MainActor
enum Playback {
    private typealias Send = @convention(c) (UInt32, CFDictionary?) -> Bool

    private static let function: Send? = {
        guard let library = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_LAZY),
              let symbol = dlsym(library, "MRMediaRemoteSendCommand") else { return nil }
        return unsafeBitCast(symbol, to: Send.self)
    }()

    static var isAvailable: Bool { function != nil }

    static func send(_ command: PlaybackCommand) -> Bool {
        let code: UInt32 = switch command {
        case .play: 0
        case .pause: 1
        case .playPause: 2
        case .stop: 3
        case .next: 4
        case .previous: 5
        }
        return function?(code, nil) ?? false
    }
}
