import AppKit
import Carbon.HIToolbox

/// Claims the Escape key system-wide, without keyboard focus or any permission. While it is
/// claimed no other app sees Escape, so it is only on while there is something to close.
@MainActor
final class EscapeKey {
    var onPress: (() -> Void)?
    var isClaimed: Bool { hotKey != nil }

    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private static let signature = OSType(0x5069_5065)  // "PiPe"

    func claim(_ wanted: Bool) {
        guard wanted != isClaimed else { return }
        if let hotKey {
            UnregisterEventHotKey(hotKey)
            self.hotKey = nil
            return
        }
        installHandler()
        let id = EventHotKeyID(signature: Self.signature, id: 1)
        let status = RegisterEventHotKey(UInt32(kVK_Escape), 0, id, GetEventDispatcherTarget(), 0, &hotKey)
        if status != noErr { hotKey = nil }
    }

    private func installHandler() {
        guard handler == nil else { return }
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetEventDispatcherTarget(), { _, _, context in
            guard let context else { return OSStatus(eventNotHandledErr) }
            let key = Unmanaged<EscapeKey>.fromOpaque(context).takeUnretainedValue()
            // Carbon calls back on the main thread
            MainActor.assumeIsolated { key.onPress?() }
            return noErr
        }, 1, &type, Unmanaged.passUnretained(self).toOpaque(), &handler)
    }

    #if DEBUG
    /// Sends the event macOS sends for the key, through the installed handler.
    func simulatePress() {
        var event: EventRef?
        CreateEvent(nil, OSType(kEventClassKeyboard), UInt32(kEventHotKeyPressed), 0, 0, &event)
        guard let event else { return }
        SendEventToEventTarget(event, GetEventDispatcherTarget())
        ReleaseEvent(event)
    }
    #endif
}
