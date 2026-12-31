import AVFoundation
import PiPupDesktopKit
import SwiftUI

struct SettingsView: View {
    let model: AppModel

    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings(model: model) }
            Tab("Display", systemImage: "macwindow") { DisplaySettings(model: model) }
            Tab("Sound", systemImage: "speaker.wave.2") { SoundSettings(model: model) }
            Tab("Control", systemImage: "switch.2") { ControlSettings(model: model) }
            Tab("Connection", systemImage: "network") { ConnectionSettings(model: model) }
        }
        .frame(width: 480)
    }
}

private struct GeneralSettings: View {
    let model: AppModel
    @State private var opensAtLogin = false

    var body: some View {
        Form {
            NameField(model: model)
            Toggle("Open at login", isOn: $opensAtLogin)
                .onChange(of: opensAtLogin) { _, on in
                    if on != model.opensAtLogin { model.opensAtLogin = on }
                    opensAtLogin = model.opensAtLogin
                }
            Section {
                LabeledContent("PiPup-desktop", value: "Version " + (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""))
                LabeledContent("Licence", value: "MIT, © 2026 Red Dirt Solutions")
            } footer: {
                HStack(alignment: .firstTextBaseline) {
                    Text("Reads RTSP cameras with FFmpeg, used under the LGPL 2.1.")
                    Spacer()
                    Button("Show FFmpeg Licence") { if let licence { NSWorkspace.shared.open(licence) } }.buttonStyle(.link)
                }
                .font(.footnote).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear { opensAtLogin = model.opensAtLogin }
    }
}

private let licence = Bundle.main.privateFrameworksURL?
    .appending(path: "RTSPReader.framework/Versions/A/Resources/COPYING.LGPLv2.1")

#if DEBUG
extension SettingsView {
    /// A picture of one tab, for looking at it without opening the window.
    static func picture(of tab: String, model: AppModel) async -> Data? {
        let content: AnyView = switch tab {
        case "display": AnyView(DisplaySettings(model: model))
        case "sound": AnyView(SoundSettings(model: model))
        case "control": AnyView(ControlSettings(model: model))
        case "connection": AnyView(ConnectionSettings(model: model))
        default: AnyView(GeneralSettings(model: model))
        }
        let view = NSHostingView(rootView: content.frame(width: 480).environment(\.appearsActive, true))
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: view.fittingSize), styleMask: .titled, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        try? await Task.sleep(for: .milliseconds(300))
        guard let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
        view.cacheDisplay(in: view.bounds, to: image)
        return image.representation(using: .png, properties: [:])
    }
}
#endif

struct NameField: View {
    let model: AppModel
    @State private var name = ""
    @FocusState private var focused: Bool

    var body: some View {
        TextField("Name in Home Assistant", text: $name)
            .focused($focused)
            .onSubmit(save)
            .onChange(of: focused) { _, now in if !now { save() } }
            .onAppear { name = model.preferences.deviceName }
            .onDisappear(perform: save)
    }

    private func save() {
        model.rename(name)
        name = model.preferences.deviceName
    }
}

private struct DisplaySettings: View {
    let model: AppModel

    var body: some View {
        @Bindable var preferences = model.preferences
        Form {
            Picker("Show popups on", selection: $preferences.screen) {
                Text("Main display").tag(Preferences.mainScreen)
                Text("Display with the pointer").tag(Preferences.pointerScreen)
                Divider()
                ForEach(displays, id: \.id) { Text($0.name).tag($0.id) }
            }
            Picker("Style", selection: $preferences.look) {
                Text("macOS").tag(Preferences.Look.native)
                Text("Classic").tag(Preferences.Look.classic)
            }
            Slider(value: $preferences.sizeFactor, in: 0.5...2, step: 0.1) {
                Text("Popup size")
            } minimumValueLabel: { Text("50%") } maximumValueLabel: { Text("200%") }
            Section {
                Toggle("Remember where I move popups", isOn: $preferences.rememberPlacements)
                Button("Return Popups to Their Places") { model.resetPlacements() }
                    .disabled(preferences.placements.isEmpty)
            } footer: {
                Text("Drag a popup to move it. The next popup of the same kind opens where you left it.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            Section {
                Toggle("Close popups with Escape", isOn: $preferences.escapeDismisses)
            } footer: {
                Text("While a popup is showing, pressing Escape closes it instead of reaching the app you are using. "
                    + "Popups without a time limit stay.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            Button("Show Test Popup") { model.showTest() }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// Connected displays, plus the chosen one while it is unplugged.
    private var displays: [(id: String, name: String)] {
        var list = NSScreen.screens.map { (id: $0.id, name: $0.localizedName) }
        let chosen = model.preferences.screen
        if ![Preferences.mainScreen, Preferences.pointerScreen].contains(chosen), !list.contains(where: { $0.id == chosen }) {
            list.append((id: chosen, name: "Disconnected display"))
        }
        return list
    }
}

private struct SoundSettings: View {
    let model: AppModel

    var body: some View {
        @Bindable var preferences = model.preferences
        Form {
            Toggle("Mute all popups", isOn: $preferences.muteAll)
            Group {
                Section {
                    Picker("Chime", selection: $preferences.chime) {
                        ForEach(Sounds.chimes, id: \.self) { Text($0).tag($0) }
                    }
                    .onChange(of: preferences.chime) { model.sounds.playChime() }
                    volume("Sound volume", $preferences.soundVolume) { model.sounds.playChime() }
                }
                Section {
                    Picker("Voice", selection: $preferences.voice) {
                        Text("System voice").tag(String?.none)
                        Divider()
                        ForEach(voices, id: \.identifier) { Text(name(of: $0)).tag(String?.some($0.identifier)) }
                    }
                    .onChange(of: preferences.voice) { speakSample() }
                    volume("Speech volume", $preferences.speechVolume) { speakSample() }
                }
            }
            .disabled(preferences.muteAll)
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func volume(_ label: String, _ value: Binding<Double>, sample: @escaping () -> Void) -> some View {
        Slider(value: value, in: 0...1) { Text(label) } minimumValueLabel: {
            Image(systemName: "speaker.fill")
        } maximumValueLabel: {
            Image(systemName: "speaker.wave.3.fill")
        } onEditingChanged: { if !$0 { sample() } }
    }

    private func speakSample() { model.sounds.speak("Someone is at the front door", language: nil, key: "") }

    /// Voices for the languages this Mac uses, best first.
    private var voices: [AVSpeechSynthesisVoice] {
        let languages = Set(Locale.preferredLanguages.map { String($0.prefix(2)) })
        return AVSpeechSynthesisVoice.speechVoices()
            .filter { languages.contains(String($0.language.prefix(2))) && !$0.voiceTraits.contains(.isNoveltyVoice) }
            .sorted { ($1.quality.rawValue, $0.name) < ($0.quality.rawValue, $1.name) }
    }

    private func name(of voice: AVSpeechSynthesisVoice) -> String {
        "\(voice.name) (\(Locale.current.localizedString(forIdentifier: voice.language) ?? voice.language))"
    }
}

private struct ControlSettings: View {
    let model: AppModel

    var body: some View {
        @Bindable var preferences = model.preferences
        Form {
            Section {
                Toggle("Volume", isOn: $preferences.allowVolume)
                Toggle("Playback in other apps", isOn: $preferences.allowPlayback).disabled(!Playback.isAvailable)
                Toggle("Display sleep and wake", isOn: $preferences.allowDisplay)
                Toggle("Apps and links", isOn: $preferences.allowApps)
            } header: {
                Text("Home Assistant may control")
            } footer: {
                Text("After a change, reload this Mac in Home Assistant’s PiPup integration so its controls appear or disappear there.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct ConnectionSettings: View {
    let model: AppModel
    @State private var confirmReset = false

    var body: some View {
        @Bindable var preferences = model.preferences
        Form {
            ConnectionStatus(model: model)
            LabeledContent("Address") {
                Text(addresses).textSelection(.enabled)
            }
            Section {
                Toggle("Only accept popups from Home Assistant", isOn: $preferences.onlyTrusted)
            } footer: {
                Text("When off, any device on your network can show popups on this Mac.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            Button("Forget Home Assistant…") { confirmReset = true }.disabled(model.connection != .connected)
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .confirmationDialog("Forget Home Assistant?", isPresented: $confirmReset) {
            Button("Forget") { model.resetPairing() }
        } message: {
            Text("If this Mac is still set up in Home Assistant, it reconnects within a minute. "
                + "To disconnect it for good, remove it there.")
        }
    }

    private var addresses: String {
        guard let port = model.port else { return "Not available" }
        let list = HostInfo.addresses.map { "\($0):\(port)" }
        return list.isEmpty ? "No network" : list.joined(separator: "\n")
    }
}

struct ConnectionStatus: View {
    let model: AppModel

    var body: some View {
        LabeledContent("Home Assistant") {
            switch model.connection {
            case .starting: Text("Starting…")
            case .waiting: Label("Not connected yet", systemImage: "circle.dashed")
            case .connected: Label("Connected", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            case .failed(let reason): Label(reason, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
            }
        }
    }
}
