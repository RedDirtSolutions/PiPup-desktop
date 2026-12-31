import AppKit
import PiPupDesktopKit
import SwiftUI

@main
struct PiPupDesktopApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        MenuBarExtra {
            MenuContent(model: delegate.model)
        } label: {
            Image(systemName: delegate.model.pausedUntil == nil ? "pip.fill" : "pip")
                .accessibilityLabel("PiPup-desktop")
        }
        Settings { SettingsView(model: delegate.model) }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = AppModel()
    private var setup: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.start()
        if !model.preferences.didSetUp { showSetup() }
    }

    private func showSetup() {
        let window = NSWindow(contentViewController: NSHostingController(rootView: SetupView(model: model) { [weak self] in
            self?.model.preferences.didSetUp = true
            self?.setup?.close()
            self?.setup = nil
        }))
        window.title = "Set Up PiPup-desktop"
        window.styleMask = [.titled, .closable]
        window.isReleasedWhenClosed = false
        window.center()
        setup = window
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
    }
}

struct MenuContent: View {
    let model: AppModel
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        Text(statusLine)
        if let address = model.blockedAddress {
            Button("Allow Requests From \(address)…") { confirmTrust(address) }
        }
        Divider()
        Button("Dismiss All Popups") { model.dismissAll() }.disabled(model.popupCount == 0)
        Button("Return Popups to Their Places") { model.resetPlacements() }
            .disabled(model.preferences.placements.isEmpty && model.popupCount == 0)
        if let until = model.pausedUntil {
            Button("Resume Popups (Paused Until \(until.formatted(date: .omitted, time: .shortened)))") { model.endPause() }
        } else {
            Menu("Pause Popups") {
                Button("For 30 Minutes") { model.pause(until: .now + 30 * 60) }
                Button("For 1 Hour") { model.pause(until: .now + 60 * 60) }
                Button("Until Tomorrow") { model.pause(until: tomorrow) }
            }
        }
        Menu("Recent Popups") {
            ForEach(Array(model.recent.enumerated()), id: \.offset) { _, popup in
                Button(name(of: popup)) { model.showLocally(popup) }
            }
        }
        .disabled(model.recent.isEmpty)
        Button("Show Test Popup") { model.showTest() }
        Divider()
        Button("Settings…") {
            NSApp.activate()
            openSettings()
        }
        .keyboardShortcut(",")
        Button("Quit PiPup-desktop") { NSApp.terminate(nil) }.keyboardShortcut("q")
    }

    private var statusLine: String {
        switch model.connection {
        case .starting: "Starting…"
        case .waiting: "Waiting for Home Assistant"
        case .connected: "Connected to Home Assistant"
        case .failed: "Not Running: See Settings"
        }
    }

    private var tomorrow: Date {
        Calendar.current.nextDate(after: .now, matching: DateComponents(hour: 6), matchingPolicy: .nextTime)
            ?? .now + 12 * 3600
    }

    private func name(of popup: PopupProps) -> String {
        let text = [popup.title, popup.message, popup.id].compactMap { $0 }.first { !$0.isEmpty } ?? "Untitled Popup"
        return text.count > 40 ? text.prefix(39) + "…" : text
    }

    private func confirmTrust(_ address: String) {
        let alert = NSAlert()
        alert.messageText = "Allow \(address) to send popups?"
        alert.informativeText = "Only allow this if it is your Home Assistant, for example after its address changed."
        alert.addButton(withTitle: "Don’t Allow")
        alert.addButton(withTitle: "Allow")
        NSApp.activate()
        if alert.runModal() == .alertSecondButtonReturn { model.device.trust(address) }
    }
}
