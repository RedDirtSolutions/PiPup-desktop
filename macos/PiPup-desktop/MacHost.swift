import AppKit
import IOKit
import IOKit.pwr_mgt
import PiPupDesktopKit
import SystemConfiguration

extension HostInfo {
    static var computerName: String {
        (SCDynamicStoreCopyComputerName(nil, nil) as String?) ?? "Mac"
    }

    static var current: HostInfo {
        let v = ProcessInfo.processInfo.operatingSystemVersion
        return HostInfo(model: productName ?? "Mac", systemVersion: "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)")
    }

    /// The marketing name, e.g. "MacBook Air (M1, 2020)".
    private static var productName: String? {
        let entry = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/product")
        guard entry != 0 else { return nil }
        defer { IOObjectRelease(entry) }
        let value = IORegistryEntryCreateCFProperty(entry, "product-name" as CFString, kCFAllocatorDefault, 0)
        guard let data = value?.takeRetainedValue() as? Data else { return nil }
        return String(decoding: data.prefix { $0 != 0 }, as: UTF8.self)
    }

    /// This Mac's IPv4 addresses, for adding it to Home Assistant by hand.
    static var addresses: [String] {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return [] }
        defer { freeifaddrs(list) }
        return sequence(first: list, next: { $0?.pointee.ifa_next }).compactMap { item in
            guard let i = item?.pointee, let address = i.ifa_addr, address.pointee.sa_family == UInt8(AF_INET),
                  i.ifa_flags & UInt32(IFF_LOOPBACK) == 0, String(cString: i.ifa_name).hasPrefix("en") else { return nil }
            var name = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            guard getnameinfo(address, socklen_t(address.pointee.sa_len), &name, socklen_t(name.count), nil, 0,
                              NI_NUMERICHOST) == 0 else { return nil }
            return String(decoding: name.prefix { $0 != 0 }.map(UInt8.init(bitPattern:)), as: UTF8.self)
        }
    }
}

/// Whether someone could see a popup: display awake, session unlocked and in front.
@MainActor
final class ScreenMonitor {
    var onChange: ((_ on: Bool, _ dreaming: Bool) -> Void)?

    private var displayAwake = CGDisplayIsAsleep(CGMainDisplayID()) == 0
    private var unlocked = true
    private var sessionActive = true
    private var dreaming = false
    private var observers: [NSObjectProtocol] = []

    func start() {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        unlocked = session?["CGSSessionScreenIsLocked"] as? Bool != true
        sessionActive = session?[kCGSessionOnConsoleKey as String] as? Bool ?? true

        let workspace = NSWorkspace.shared.notificationCenter
        watch(workspace, NSWorkspace.screensDidSleepNotification) { $0.displayAwake = false }
        watch(workspace, NSWorkspace.screensDidWakeNotification) { $0.displayAwake = true }
        watch(workspace, NSWorkspace.sessionDidResignActiveNotification) { $0.sessionActive = false }
        watch(workspace, NSWorkspace.sessionDidBecomeActiveNotification) { $0.sessionActive = true }
        let system = DistributedNotificationCenter.default()
        watch(system, Notification.Name("com.apple.screenIsLocked")) { $0.unlocked = false }
        watch(system, Notification.Name("com.apple.screenIsUnlocked")) { $0.unlocked = true }
        watch(system, Notification.Name("com.apple.screensaver.didstart")) { $0.dreaming = true }
        watch(system, Notification.Name("com.apple.screensaver.didstop")) { $0.dreaming = false }
        report()
    }

    private func watch(_ center: NotificationCenter, _ name: Notification.Name,
                       _ change: @escaping @MainActor @Sendable (ScreenMonitor) -> Void) {
        observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                change(self)
                self.report()
            }
        })
    }

    /// Ends a running screensaver. It cannot get past a locked screen.
    func endScreensaver() {
        guard dreaming, unlocked else { return }
        var assertion: IOPMAssertionID = 0
        IOPMAssertionDeclareUserActivity("PiPup-desktop popup" as CFString, kIOPMUserActiveLocal, &assertion)
        IOPMAssertionRelease(assertion)
    }

    private func report() { onChange?(displayAwake && unlocked && sessionActive, dreaming) }
}
