import AppKit
import PiPupDesktopKit

/// Plays one kind of stream into a view.
@MainActor
protocol MediaEngine: AnyObject {
    var view: NSView { get }
    /// Whether clicks and scrolling belong to the content.
    var isInteractive: Bool { get }
    func start()
    func stop()
    func setMuted(_ muted: Bool)
}

/// The picture area of one popup: which stream, its poster, and how it is doing.
@MainActor @Observable
final class MediaModel {
    let media: PopupProps.Media
    /// Size of the stream's picture as it should look, once known.
    private(set) var pictureSize: CGSize?
    private(set) var picture: LoadedImage?
    private(set) var poster: LoadedImage?
    private(set) var isPlaying = false
    private(set) var problem: String?
    private(set) var hasSound = false
    private(set) var isMuted: Bool

    @ObservationIgnored let engine: (any MediaEngine)?
    @ObservationIgnored var onFirstFrame: ((Int) -> Void)?
    @ObservationIgnored var onProblem: ((String) -> Void)?
    @ObservationIgnored private let createdAt = ContinuousClock.now
    @ObservationIgnored private var loads: [Task<Void, Never>] = []

    init(_ media: PopupProps.Media, muteAll: Bool) {
        self.media = media
        var muted = muteAll || (media.stream?.muted ?? true)
        if case .grid(let g) = media { muted = muteAll || g.muted }
        isMuted = muted
        let events = MediaEvents()
        switch media {
        case .whep(let s):
            engine = CameraPage(tiles: [.init(uri: s.uri)], columns: 1, gap: 0, muted: muted, transparent: s.transparent,
                                events: events)
            hasSound = true
        case .grid(let g):
            let tiles = g.items.map { CameraPage.Tile(uri: $0.uri, label: g.labels ? $0.label : nil, poster: $0.poster) }
            engine = tiles.isEmpty ? nil : CameraPage(tiles: tiles, columns: g.columnCount, gap: g.gap, muted: muted,
                                                      transparent: false, events: events)
        case .web(let s): engine = WebPage(s, muted: muted, events: events)
        case .video(let s):
            let isRTSP = ["rtsp", "rtsps"].contains(URLComponents(string: s.uri)?.scheme?.lowercased())
            engine = isRTSP ? RTSPPlayer(s, muted: muted, events: events) : VideoPlayer(s, muted: muted, events: events)
        case .image, .upload: engine = nil
        }
        events.model = self
    }

    func start() {
        engine?.start()
        switch media {
        case .image(let uri, _): load(uri, failure: "the picture could not be loaded") { $0.picture = $1 }
        case .upload(let data, _): picture = LoadedImage(data: data)
        default: if let uri = media.stream?.poster { load(uri, failure: nil) { $0.poster = $1 } }
        }
    }

    func stop() {
        loads.forEach { $0.cancel() }
        engine?.stop()
    }

    func toggleMute() {
        isMuted.toggle()
        engine?.setMuted(isMuted)
    }

    /// What the sender asked for, unless everything is muted.
    func follow(muteAll: Bool) {
        let wanted = muteAll || senderMuted
        if wanted != isMuted { toggleMute() }
    }

    private var senderMuted: Bool {
        if case .grid(let g) = media { return g.muted }
        return media.stream?.muted ?? true
    }

    private func load(_ uri: String, failure: String?, _ use: @escaping (MediaModel, LoadedImage) -> Void) {
        loads.append(Task { [weak self] in
            // a camera that is waking up often answers the second time
            for delay in [0, 1, 3] {
                try? await Task.sleep(for: .seconds(delay))
                if Task.isCancelled { return }
                if let image = await LoadedImage.fetch(uri) {
                    if let self { use(self, image) }
                    return
                }
            }
            if let failure { self?.failed(failure) }
        })
    }

    // MARK: From the engine

    fileprivate func playing(size: CGSize?) {
        if let size, size.width > 0, size.height > 0 { pictureSize = size }
        problem = nil
        guard !isPlaying else { return }
        isPlaying = true
        onFirstFrame?(Int((ContinuousClock.now - createdAt) / .milliseconds(1)))
    }

    fileprivate func failed(_ message: String) {
        problem = message
        onProblem?(message)
    }

    fileprivate func soundFound() { hasSound = true }

    // MARK: Size

    /// The picture area in the sender's pixels. `room` is the most there is.
    func box(room: CGSize) -> CGSize {
        let size: CGSize
        switch media {
        case .image(_, let width), .upload(_, let width):
            size = CGSize(width: width, height: width * (picture?.aspect ?? 9 / 16))
        case .grid(let g):
            size = g.fullscreen ? room : CGSize(width: g.width, height: g.height)
        case .web(let s), .whep(let s):
            size = CGSize(width: s.width, height: posterHeight(s) ?? s.height ?? s.width * 9 / 16)
        case .video(let s):
            let known = pictureSize.map { s.width * $0.height / $0.width }
            size = CGSize(width: s.width, height: known ?? s.height ?? posterHeight(s) ?? s.width * 9 / 16)
        }
        let fit = min(1, room.width / max(1, size.width), room.height / max(1, size.height))
        return CGSize(width: size.width * fit, height: size.height * fit)
    }

    /// Without a fit mode the poster gives the area its shape, as on the TV.
    private func posterHeight(_ s: PopupProps.Stream) -> Double? {
        guard s.posterMode == nil, let poster else { return nil }
        return s.width * poster.aspect
    }
}

/// Engines report here; it outlives nothing and keeps nothing alive.
@MainActor
final class MediaEvents {
    fileprivate weak var model: MediaModel?
    func playing(size: CGSize?) { model?.playing(size: size) }
    func failed(_ message: String) { model?.failed(message) }
    func soundFound() { model?.soundFound() }
}

extension PopupProps.Media {
    var stream: PopupProps.Stream? {
        switch self {
        case .video(let s), .web(let s), .whep(let s): s
        case .grid, .image, .upload: nil
        }
    }
}

extension PopupProps.Grid {
    /// The number asked for, or the squarest layout: 1, 2, 2, 2, then 3.
    var columnCount: Int {
        if items.count <= 1 { return 1 }
        if let columns { return min(max(columns, 1), items.count) }
        return items.count <= 4 ? 2 : 3
    }
}

/// A picture, scaled down while decoding so a 20 MP snapshot does not fill memory.
struct LoadedImage: Equatable {
    let image: NSImage
    /// Height divided by width.
    let aspect: Double
    let isAnimated: Bool

    init?(data: Data) {
        if let source = CGImageSourceCreateWithData(data as CFData, nil), CGImageSourceGetCount(source) > 0 {
            isAnimated = CGImageSourceGetCount(source) > 1
            if isAnimated, let animated = NSImage(data: data) {
                image = animated
            } else {
                let options = [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: 3840,
                ] as [CFString: Any] as CFDictionary
                guard let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else { return nil }
                image = NSImage(cgImage: small, size: CGSize(width: small.width, height: small.height))
            }
        } else if let other = NSImage(data: data) {  // SVG and PDF
            image = other
            isAnimated = false
        } else {
            return nil
        }
        guard image.size.width > 0, image.size.height > 0 else { return nil }
        aspect = image.size.height / image.size.width
    }

    static func fetch(_ uri: String) async -> LoadedImage? {
        guard var request = URLRequest(sender: uri) else { return nil }
        request.timeoutInterval = 10
        guard let (data, response) = try? await URLSession.fresh.data(for: request),
              (response as? HTTPURLResponse)?.statusCode ?? 200 < 300, data.count <= 32 * 1024 * 1024 else { return nil }
        return LoadedImage(data: data)
    }
}

extension URLSession {
    /// Never answers from a cache: a snapshot has to be the current one.
    static let fresh: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.urlCache = nil
        return URLSession(configuration: configuration)
    }()
}

extension URLRequest {
    /// Credentials inside the address (`http://user:pass@camera/`) go into a header.
    init?(sender text: String) {
        guard var parts = URLComponents(string: text), ["http", "https"].contains(parts.scheme?.lowercased()) else { return nil }
        let login = parts.user.map { "\($0):\(parts.password ?? "")" }
        parts.user = nil
        parts.password = nil
        guard let url = parts.url else { return nil }
        self.init(url: url)
        if let login { setValue("Basic " + Data(login.utf8).base64EncodedString(), forHTTPHeaderField: "Authorization") }
    }
}

/// Waits longer after each failure: 1, 2, 4, then every 8 seconds.
struct Backoff {
    private var attempt = 0
    mutating func next() -> Double {
        defer { attempt += 1 }
        return min(8, pow(2, Double(attempt)))
    }
    mutating func reset() { attempt = 0 }
}
