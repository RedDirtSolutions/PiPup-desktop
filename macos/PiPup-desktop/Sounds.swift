import AVFoundation
import AppKit
import PiPupDesktopKit

/// Chimes, sound files and speech for popups. Sent sounds replace each other, as on the TV.
@MainActor
final class Sounds: NSObject {
    /// Nobody hears a popup they cannot see: set while the screen is off or locked.
    var isQuiet = false

    private let preferences: Preferences
    private lazy var synthesizer = AVSpeechSynthesizer()
    private var chime: NSSound?
    private var player: AVPlayer?
    private var owner: String?
    /// Test runs use the real engines at zero volume.
    private let silent = TestOverrides.defaults != nil
    #if DEBUG
    private(set) var log: [String] = []
    #endif

    init(preferences: Preferences) { self.preferences = preferences }

    /// Everything a newly shown popup should be heard with.
    func announce(_ props: PopupProps, key: String) {
        let lead = props.sound.flatMap { $0.isEmpty ? nil : play($0, volume: props.soundVolume, key: key) } ?? 0
        speak(props.tts, language: props.ttsLanguage, after: lead, key: key)
    }

    /// Returns how long to wait before speaking over it.
    @discardableResult
    private func play(_ sound: String, volume: Double?, key: String) -> Double {
        guard isAllowed else { return 0 }
        chime?.stop()
        player?.pause()
        owner = key
        let level = silent ? 0 : Float(min(max(volume ?? 1, 0), 1) * preferences.soundVolume)
        note("sound \(sound)")
        if sound.lowercased() == "default" {
            chime = NSSound(named: preferences.chime) ?? NSSound(named: "Glass")
            chime?.volume = level
            chime?.play()
            return min(chime?.duration ?? 0, 1.5)
        }
        guard let request = URLRequest(sender: sound), let url = request.url else {
            note("error not a sound address")
            return 0
        }
        let asset = AVURLAsset(url: url, options: request.allHTTPHeaderFields.map { ["AVURLAssetHTTPHeaderFieldsKey": $0] })
        let player = AVPlayer(playerItem: AVPlayerItem(asset: asset))
        player.volume = level
        player.play()
        self.player = player
        return 0
    }

    func speak(_ text: String?, language: String?, after delay: Double = 0, key: String) {
        guard isAllowed, let text = text?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return }
        synthesizer.stopSpeaking(at: .immediate)
        owner = key
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice(for: language)
        utterance.volume = silent ? 0 : Float(preferences.speechVolume)
        utterance.preUtteranceDelay = delay
        note("speech \(utterance.voice?.language ?? "default") \(text)")
        synthesizer.speak(utterance)
    }

    /// The person closed this popup, so they have heard enough of it.
    func stop(_ key: String) {
        guard owner == key else { return }
        stopAll()
    }

    func stopAll() {
        guard owner != nil else { return }
        owner = nil
        chime?.stop()
        player?.pause()
        player = nil
        synthesizer.stopSpeaking(at: .immediate)
        note("stopped")
    }

    func playChime() { play("default", volume: nil, key: "") }

    private var isAllowed: Bool { !preferences.muteAll && !isQuiet }

    /// The chosen voice, unless the sender asks for a language it does not speak.
    private func voice(for language: String?) -> AVSpeechSynthesisVoice? {
        let chosen = preferences.voice.flatMap(AVSpeechSynthesisVoice.init(identifier:))
        guard let language = language?.replacingOccurrences(of: "_", with: "-"), !language.isEmpty else { return chosen }
        let spoken = language.prefix { $0 != "-" }.lowercased()
        if let chosen, chosen.language.lowercased().hasPrefix(spoken) { return chosen }
        // a bare "nl" means the Netherlands, unless this Mac itself uses another variety
        let own = AVSpeechSynthesisVoice.currentLanguageCode()
        let region = Locale.Language(identifier: Locale.Language(identifier: language).maximalIdentifier).region?.identifier
        let full = language.contains("-") ? language : own.lowercased().hasPrefix(spoken) ? own : "\(language)-\(region ?? "")"
        return AVSpeechSynthesisVoice(language: full)
            ?? AVSpeechSynthesisVoice.speechVoices().first { $0.language.lowercased().hasPrefix(spoken) }
            ?? chosen
    }

    private func note(_ what: String) {
        #if DEBUG
        if silent { log.append(what) }
        #endif
    }

    #if DEBUG
    var isSpeaking: Bool { synthesizer.isSpeaking }
    #endif

    /// Names of the sounds macOS ships.
    static let chimes: [String] = {
        let files = (try? FileManager.default.contentsOfDirectory(atPath: "/System/Library/Sounds")) ?? []
        return files.map { ($0 as NSString).deletingPathExtension }.sorted()
    }()
}
