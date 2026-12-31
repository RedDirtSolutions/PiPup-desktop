import AVFoundation
import AppKit
import PiPupDesktopKit

/// HLS and MP4 through AVPlayer. Reopens a live stream that breaks or stalls.
@MainActor
final class VideoPlayer: MediaEngine {
    let isInteractive = false
    var view: NSView { layerView }
    private let layerView = PlayerLayerView()
    private let player = AVPlayer()
    private let stream: PopupProps.Stream
    private let events: MediaEvents
    private var observers: [NSKeyValueObservation] = []
    private var notifications: [NSObjectProtocol] = []
    private var backoff = Backoff()
    private var retry: Task<Void, Never>?
    private var watchdog: Task<Void, Never>?
    private var stopped = false

    init(_ stream: PopupProps.Stream, muted: Bool, events: MediaEvents) {
        self.stream = stream
        self.events = events
        player.isMuted = muted
        player.preventsDisplaySleepDuringVideoPlayback = false
        layerView.playerLayer.player = player
    }

    func start() {
        observers.append(layerView.playerLayer.observe(\.isReadyForDisplay) { [weak self] layer, _ in
            let ready = layer.isReadyForDisplay
            Task { @MainActor in if ready { self?.showing() } }
        })
        open()
        watchdog = Task { [weak self] in await self?.watch() }
    }

    func stop() {
        stopped = true
        retry?.cancel()
        watchdog?.cancel()
        observers.removeAll()
        notifications.forEach(NotificationCenter.default.removeObserver)
        player.pause()
        player.replaceCurrentItem(with: nil)
    }

    func setMuted(_ muted: Bool) { player.isMuted = muted }

    private func open() {
        guard !stopped else { return }
        guard let request = URLRequest(sender: stream.uri), let url = request.url else {
            return events.failed("this address cannot be played")
        }
        let asset = AVURLAsset(url: url, options: request.allHTTPHeaderFields.map { ["AVURLAssetHTTPHeaderFieldsKey": $0] })
        let item = AVPlayerItem(asset: asset)
        if let ms = stream.bufferMs {
            item.preferredForwardBufferDuration = Double(min(max(ms, 100), 10_000)) / 1000
        }
        observers = Array(observers.prefix(1))
        observers.append(item.observe(\.status) { [weak self] item, _ in
            guard item.status == .failed else { return }
            let reason = item.error?.localizedDescription ?? "the video cannot be played"
            Task { @MainActor in self?.broke(reason) }
        })
        observers.append(item.observe(\.presentationSize) { [weak self] _, _ in
            Task { @MainActor in self?.showing() }
        })
        observers.append(item.observe(\.tracks) { [weak self] _, _ in
            Task { @MainActor in
                guard let self, let tracks = self.player.currentItem?.tracks else { return }
                if tracks.contains(where: { $0.assetTrack?.mediaType == .audio }) { self.events.soundFound() }
            }
        })
        notifications.forEach(NotificationCenter.default.removeObserver)
        notifications = [NotificationCenter.default.addObserver(
            forName: AVPlayerItem.failedToPlayToEndTimeNotification, object: item, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.broke("the stream broke off") }
        }]
        player.replaceCurrentItem(with: item)
        player.play()
    }

    private func showing() {
        guard layerView.playerLayer.isReadyForDisplay, let size = player.currentItem?.presentationSize, size.width > 0 else { return }
        backoff.reset()
        events.playing(size: size)
    }

    private func broke(_ reason: String) {
        guard !stopped, retry == nil else { return }
        events.failed(reason)
        let delay = backoff.next()
        retry = Task { [weak self] in
            guard (try? await Task.sleep(for: .seconds(delay))) != nil else { return }
            self?.retry = nil
            self?.open()
        }
    }

    /// A live stream can stop without an error. A file that has ended is left on its last frame.
    private func watch() async {
        var last = CMTime.invalid, still = 0
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(2))
            guard retry == nil, let item = player.currentItem, item.status == .readyToPlay else { continue }
            let now = player.currentTime()
            let live = item.duration.isIndefinite
            still = live && now == last ? still + 1 : 0
            last = now
            if still >= 5 {
                still = 0
                broke("the stream stopped")
            }
        }
    }
}

private final class PlayerLayerView: NSView {
    let playerLayer = AVPlayerLayer()

    init() {
        super.init(frame: .zero)
        playerLayer.videoGravity = .resizeAspect
        layer = playerLayer
        wantsLayer = true
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }
}
