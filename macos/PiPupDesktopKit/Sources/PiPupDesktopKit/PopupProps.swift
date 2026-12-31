import Foundation

public struct ProtocolError: Error, Equatable, CustomStringConvertible {
    public let description: String
    init(_ description: String) { self.description = description }
}

/// One popup as Home Assistant sends it to `/notify`.
///
/// Unknown fields are ignored so a newer integration keeps working. Sizes are in the
/// sender's pixels, laid out for a 1080p TV; the UI scales them to the Mac's screen.
public struct PopupProps: Equatable, Sendable {
    public var duration = 30
    public var id: String?
    public var position = Position.topRight
    public var title: String?
    public var message: String?
    /// nil means "not sent": the app's own look applies.
    public var backgroundColor: String?
    public var titleColor: String?
    public var messageColor: String?
    public var titleSize: Double = 16
    public var messageSize: Double = 12
    public var media: Media?
    public var icon: String?
    public var iconOnRight = false
    public var iconWidth: Double = 96
    public var tts: String?
    public var ttsLanguage: String?
    public var urgency: String?
    public var borderColor: String?
    public var borderWidth: Double?
    public var cornerRadius: Double?
    public var showProgress = false
    public var clock: Clock?
    public var buttons: [Button] = []
    public var callback: String?
    public var dismissScreensaver = true
    public var sound: String?
    public var soundVolume: Double?
    public var buttonSize: Double?
    public var buttonColor: String?
    public var buttonFocusColor: String?
    public var buttonTextColor: String?
    public var buttonBorderColor: String?
    public var buttonCornerRadius: Double?
    public var padding: Double?
    public var animation: String?
    public var opacity: Double?
    public var bringToFront = false
    public var liveBadge = false
    public var liveBadgeColor: String?
    public var liveBadgePosition: String?
    public var mediaFullBleed = false
    public var buttonsInline = false
    public var stack: String?
    public var fullscreen = false
    public var width: Double?
    public var buttonsKeepOpen = false
    /// false lets clicks through to the app behind (integration 2.3.0). Ignored with buttons.
    public var touch = true

    public init() {}

    /// The order is part of the protocol: the integration sends the index.
    public enum Position: Int, CaseIterable, Sendable {
        case topRight, topLeft, bottomRight, bottomLeft, center, topCenter, bottomCenter, centerLeft, centerRight

        /// The spelling `/state` uses, e.g. "TopRight".
        public var name: String {
            let s = String(describing: self)
            return s.prefix(1).uppercased() + s.dropFirst()
        }
    }

    public struct Clock: Equatable, Sendable {
        public var seconds: Int
        public var running: Bool
        public var maxAhead: Int
    }

    public struct Button: Equatable, Sendable {
        public var id: String
        public var label: String
        public var keepOpen: Bool?
    }

    public struct Stream: Equatable, Sendable {
        public var uri: String
        public var width: Double
        public var height: Double?
        public var muted: Bool
        public var poster: String?
        public var posterMode: String?
        public var transparent = false
        public var softwareDecoder: Bool?
        public var bufferMs: Int?
    }

    public struct Tile: Equatable, Sendable {
        public var uri: String
        public var label: String?
        public var poster: String?
    }

    public struct Grid: Equatable, Sendable {
        public var items: [Tile]
        public var columns: Int?
        public var width: Double
        public var height: Double
        public var gap: Double
        public var muted: Bool
        public var labels: Bool
        public var fullscreen: Bool
    }

    public enum Media: Equatable, Sendable {
        case video(Stream)
        case web(Stream)
        case whep(Stream)
        case grid(Grid)
        case image(uri: String, width: Double)
        case upload(Data, width: Double)

        public var typeName: String {
            switch self {
            case .video: "video"
            case .web: "web"
            case .whep: "whep"
            case .grid: "grid"
            case .image: "image"
            case .upload: "bitmap"
            }
        }
    }

    public var indefinite: Bool { duration <= 0 }

    public var coversScreen: Bool {
        if case .grid(let g) = media, g.fullscreen { return true }
        return fullscreen
    }

    /// Same popup apart from things that do not change what is drawn, so the view (and
    /// its stream) can stay. The callback is ignored because it carries a fresh token on
    /// every send.
    public func sameContent(as other: PopupProps) -> Bool { contentOnly == other.contentOnly }

    private var contentOnly: PopupProps {
        var p = self
        p.duration = 0
        p.tts = nil
        p.ttsLanguage = nil
        p.sound = nil
        p.soundVolume = nil
        p.bringToFront = false
        p.callback = nil
        p.clock = nil
        return p
    }
}

// MARK: - Parsing

extension PopupProps {
    public init(json data: Data) throws {
        guard let root = try? JSONValue(data: data), case .object(let object) = root else {
            throw ProtocolError("body is not a JSON object")
        }
        try self.init(fields: Fields(object))
    }

    /// A multipart upload: every value is text, and the picture is a file part.
    public init(form: [String: String], image: Data?) throws {
        // Structured values cannot travel as text; the integration drops or stringifies them.
        let structured: Set = ["media", "buttons", "clock", "callback"]
        let fields = Fields(form.filter { !structured.contains($0.key) }.mapValues(JSONValue.string))
        try self.init(fields: fields)
        if let image { media = .upload(image, width: try fields.double("imageWidth") ?? 480) }
    }

    init(fields f: Fields) throws {
        self.init()
        duration = try f.int("duration") ?? duration
        id = try f.string("id")
        position = try f.position() ?? position
        title = try f.string("title")
        message = try f.string("message")
        backgroundColor = try f.string("backgroundColor")
        titleColor = try f.string("titleColor")
        messageColor = try f.string("messageColor")
        titleSize = try f.double("titleSize") ?? titleSize
        messageSize = try f.double("messageSize") ?? messageSize
        icon = try f.string("icon")
        iconOnRight = try f.string("iconPosition")?.lowercased() == "right"
        iconWidth = try f.double("iconWidth") ?? iconWidth
        tts = try f.string("tts")
        ttsLanguage = try f.string("ttsLanguage")
        urgency = try f.string("urgency")
        borderColor = try f.string("borderColor")
        borderWidth = try f.double("borderWidth")
        cornerRadius = try f.double("cornerRadius")
        showProgress = try f.bool("showProgress") ?? false
        callback = try f.string("callback")
        dismissScreensaver = try f.bool("dismissScreensaver") ?? true
        sound = try f.string("sound")
        soundVolume = try f.double("soundVolume")
        buttonSize = try f.double("buttonSize")
        buttonColor = try f.string("buttonColor")
        buttonFocusColor = try f.string("buttonFocusColor")
        buttonTextColor = try f.string("buttonTextColor")
        buttonBorderColor = try f.string("buttonBorderColor")
        buttonCornerRadius = try f.double("buttonCornerRadius")
        padding = try f.double("padding")
        animation = try f.string("animation")
        opacity = try f.double("opacity")
        bringToFront = try f.bool("bringToFront") ?? false
        liveBadge = try f.bool("liveBadge") ?? false
        liveBadgeColor = try f.string("liveBadgeColor")
        liveBadgePosition = try f.string("liveBadgePosition")
        mediaFullBleed = try f.bool("mediaFullBleed") ?? false
        buttonsInline = try f.bool("buttonsInline") ?? false
        stack = try f.string("stack")
        fullscreen = try f.bool("fullscreen") ?? false
        width = try f.double("width")
        buttonsKeepOpen = try f.bool("buttonsKeepOpen") ?? false
        touch = try f.bool("touch") ?? true

        if let c = try f.object("clock") {
            clock = Clock(seconds: try c.int("seconds") ?? 0, running: try c.bool("running") ?? false,
                          maxAhead: min(max(try c.int("maxAhead") ?? 6, 0), 60))
        }
        buttons = try f.objects("buttons").map {
            guard let id = try $0.string("id"), let label = try $0.string("label") else {
                throw ProtocolError("a button needs an id and a label")
            }
            return Button(id: id, label: label, keepOpen: try $0.bool("keepOpen"))
        }
        if let m = try f.object("media") { media = try Self.media(m) }
    }

    private static func media(_ f: Fields) throws -> Media? {
        func stream(_ s: Fields, width: Double, height: Double?, muted: Bool) throws -> Stream {
            guard let uri = try s.string("uri") else { throw ProtocolError("media needs a uri") }
            return Stream(uri: uri, width: try s.double("width") ?? width, height: try s.double("height") ?? height,
                          muted: try s.bool("muted") ?? muted, poster: try s.string("poster"),
                          posterMode: try s.string("posterMode"), transparent: try s.bool("transparent") ?? false,
                          softwareDecoder: try s.bool("softwareDecoder"), bufferMs: try s.int("bufferMs"))
        }
        if let s = try f.object("video") { return .video(try stream(s, width: 480, height: nil, muted: false)) }
        if let s = try f.object("web") { return .web(try stream(s, width: 640, height: 480, muted: false)) }
        if let s = try f.object("whep") { return .whep(try stream(s, width: 640, height: 360, muted: true)) }
        if let s = try f.object("image") {
            guard let uri = try s.string("uri") else { throw ProtocolError("media needs a uri") }
            return .image(uri: uri, width: try s.double("width") ?? 480)
        }
        if let g = try f.object("grid") {
            let tiles = try g.objects("items").compactMap { t -> Tile? in
                guard let uri = try t.string("uri"), !uri.isEmpty else { return nil }
                return Tile(uri: uri, label: try t.string("label"), poster: try t.string("poster"))
            }
            return .grid(Grid(items: Array(tiles.prefix(9)), columns: try g.int("columns"),
                              width: try g.double("width") ?? 1280, height: try g.double("height") ?? 720,
                              gap: try g.double("gap") ?? 4, muted: try g.bool("muted") ?? true,
                              labels: try g.bool("labels") ?? true, fullscreen: try g.bool("fullscreen") ?? false))
        }
        if f.isEmpty { return nil }
        throw ProtocolError("unknown media type: \(f.keys.sorted().joined(separator: ", "))")
    }
}

/// Typed access to a JSON object. Numbers and booleans may arrive as text.
struct Fields {
    private let values: [String: JSONValue]
    init(_ values: [String: JSONValue]) { self.values = values }

    var isEmpty: Bool { values.isEmpty }
    var keys: [String] { Array(values.keys) }

    private func value(_ key: String) -> JSONValue? {
        guard let v = values[key], v != .null else { return nil }
        return v
    }

    func string(_ key: String) throws -> String? {
        switch value(key) {
        case nil: nil
        case .string(let s): s
        case .number(let n): Int64(exactly: n).map(String.init) ?? String(n)
        case .bool(let b): String(b)
        default: throw ProtocolError("\(key) must be text")
        }
    }

    func double(_ key: String) throws -> Double? {
        switch value(key) {
        case nil: return nil
        case .number(let n) where n.isFinite: return n
        case .string(let s):
            if let n = Double(s.trimmingCharacters(in: .whitespaces)), n.isFinite { return n }
        default: break
        }
        throw ProtocolError("\(key) must be a number")
    }

    func int(_ key: String) throws -> Int? {
        guard let n = try double(key) else { return nil }
        guard abs(n) < 1e12 else { throw ProtocolError("\(key) is out of range") }
        return Int(n)
    }

    func bool(_ key: String) throws -> Bool? {
        switch value(key) {
        case nil: return nil
        case .bool(let b): return b
        case .string(let s):
            switch s.lowercased() {
            case "true", "1", "on": return true
            case "false", "0", "off": return false
            default: break
            }
        default: break
        }
        throw ProtocolError("\(key) must be true or false")
    }

    func object(_ key: String) throws -> Fields? {
        switch value(key) {
        case nil: nil
        case .object(let o): Fields(o)
        default: throw ProtocolError("\(key) must be an object")
        }
    }

    func objects(_ key: String) throws -> [Fields] {
        switch value(key) {
        case nil: []
        case .array(let a):
            try a.map {
                guard case .object(let o) = $0 else { throw ProtocolError("\(key) must hold objects") }
                return Fields(o)
            }
        default: throw ProtocolError("\(key) must be a list")
        }
    }

    func position() throws -> PopupProps.Position? {
        if case .string(let s) = value("position"),
           let named = PopupProps.Position.allCases.first(where: { $0.name == s }) { return named }
        guard let index = try int("position") else { return nil }
        guard let p = PopupProps.Position(rawValue: index) else { throw ProtocolError("unknown position \(index)") }
        return p
    }
}
