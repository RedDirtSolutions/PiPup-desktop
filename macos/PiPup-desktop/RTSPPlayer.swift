import AVFoundation
import AppKit
import PiPupDesktopKit
import RTSPReader
import os

/// A camera's RTSP stream. A small FFmpeg build receives it, macOS decodes and shows it.
@MainActor
final class RTSPPlayer: MediaEngine {
    let isInteractive = false
    var view: NSView { layerView }
    private let layerView = SampleLayerView()
    private let stream: PopupProps.Stream
    private let events: MediaEvents
    private var muted: Bool
    private var session: RTSPSession?
    private var backoff = Backoff()
    private var retry: Task<Void, Never>?
    private var stopped = false

    init(_ stream: PopupProps.Stream, muted: Bool, events: MediaEvents) {
        self.stream = stream
        self.muted = muted
        self.events = events
    }

    func start() {
        guard !stopped else { return }
        let delay = Double(min(max(stream.bufferMs ?? 250, 0), 10_000)) / 1000
        let session = RTSPSession(url: stream.uri, delay: delay, muted: muted, video: layerView.sampleLayer.sampleBufferRenderer)
        self.session = session
        session.run { [weak self] event in
            Task { @MainActor in self?.handle(event, from: session) }
        }
    }

    func stop() {
        stopped = true
        retry?.cancel()
        session?.cancel()
        session = nil
    }

    func setMuted(_ muted: Bool) {
        self.muted = muted
        session?.setMuted(muted)
    }

    private func handle(_ event: RTSPSession.Event, from sender: RTSPSession) {
        guard sender === session, !stopped else { return }
        switch event {
        case .sound: events.soundFound()
        case .playing(let size):
            backoff.reset()
            events.playing(size: size)
        case .loginRefused:
            // never retried: cameras lock an address out after a few failed logins
            events.failed("the camera refused the login")
        case .ended(let reason):
            events.failed(reason)
            let delay = backoff.next()
            retry = Task { [weak self] in
                guard (try? await Task.sleep(for: .seconds(delay))) != nil else { return }
                self?.start()
            }
        }
    }
}

/// One connection, from opening it to its end, on a thread of its own.
private final class RTSPSession: Sendable {
    enum Event: Sendable {
        case playing(CGSize), sound, loginRefused, ended(String)
    }

    private struct State: @unchecked Sendable {
        var reader: OpaquePointer?
        var cancelled = false
        var muted: Bool
    }

    private struct Reader: @unchecked Sendable { let pointer: OpaquePointer }
    private struct Output: @unchecked Sendable { let video: AVSampleBufferVideoRenderer }

    private let url: String
    /// Seconds a frame waits before it is shown, to even out the network.
    private let delay: Double
    private let output: Output
    private let state: OSAllocatedUnfairLock<State>

    init(url: String, delay: Double, muted: Bool, video: AVSampleBufferVideoRenderer) {
        self.url = url
        self.delay = delay
        output = Output(video: video)
        state = OSAllocatedUnfairLock(initialState: State(muted: muted))
    }

    func cancel() {
        state.withLock {
            $0.cancelled = true
            if let reader = $0.reader { rtsp_cancel(reader) }
        }
    }

    func setMuted(_ muted: Bool) { state.withLock { $0.muted = muted } }

    func run(_ report: @escaping @Sendable (Event) -> Void) {
        let thread = Thread { [self] in
            guard let reader = rtsp_create() else { return report(.ended("out of memory")) }
            let shared = Reader(pointer: reader)
            let cancelled = state.withLock { $0.reader = shared.pointer; return $0.cancelled }
            let end = cancelled ? nil : play(reader, report)
            // from here on nobody else may touch the reader
            state.withLock { $0.reader = nil }
            rtsp_close(reader)
            if let end { report(end) }
        }
        thread.name = "PiPup-desktop camera"
        thread.qualityOfService = .userInitiated
        thread.start()
    }

    /// Returns why it ended; nil when cancelled.
    private func play(_ reader: OpaquePointer, _ report: (Event) -> Void) -> Event? {
        var message = [CChar](repeating: 0, count: 200)
        let opened = rtsp_open(reader, url, 1, 8000, &message, Int32(message.count))
        guard opened == RTSP_OK else {
            return end(opened, String(decoding: message.prefix { $0 != 0 }.map(UInt8.init(bitPattern:)), as: UTF8.self))
        }
        let track = rtsp_video(reader), sound = rtsp_audio(reader)
        let setup = track.setup.map { Data(bytes: $0, count: Int(track.setup_size)) } ?? Data()
        var video = CameraVideo(codec: track.codec == RTSP_HEVC ? .hevc : .h264, setup: setup)
        let audio = CameraSound(sound)
        if audio != nil { report(.sound) }

        let renderer = output.video, synchronizer = AVSampleBufferRenderSynchronizer()
        synchronizer.delaysRateChangeUntilHasSufficientMediaData = false
        synchronizer.addRenderer(renderer)
        defer {
            // keeps the last picture up while reconnecting
            synchronizer.rate = 0
            synchronizer.removeRenderer(renderer, at: .zero)
            if let audio { synchronizer.removeRenderer(audio.renderer, at: .zero) }
        }
        var waitingForKeyframe = true, hearing = false, shown = CGSize.zero, last = 0.0

        var packet = rtsp_packet()
        while true {
            let result = rtsp_read(reader, &packet)
            guard result == RTSP_OK else { return end(result, "the camera stopped sending") }
            guard let bytes = packet.data, packet.size > 0 else { continue }
            let data = Data(bytes: bytes, count: Int(packet.size))

            guard packet.is_video != 0 else {
                let muted = state.withLock { $0.muted }
                guard let audio, !waitingForKeyframe, packet.seconds >= 0 else { continue }
                if hearing == muted {
                    hearing = !muted
                    if hearing { synchronizer.addRenderer(audio.renderer) } else { synchronizer.removeRenderer(audio.renderer, at: .invalid) }
                }
                if hearing, let sample = audio.sample(data, at: packet.seconds) { audio.renderer.enqueue(sample) }
                continue
            }

            if renderer.status == .failed || renderer.requiresFlushToResumeDecoding {
                renderer.flush()
                waitingForKeyframe = true
            }
            guard let frame = video.frame(from: data) else { continue }
            if waitingForKeyframe {
                guard frame.isKeyframe else { continue }
                waitingForKeyframe = false
            }
            let time = packet.seconds >= 0 ? packet.seconds : last + 0.04
            last = time
            // Follow the camera's clock. Start again when a frame would come too late, or
            // when the camera's time jumped.
            let lead = time - synchronizer.currentTime().seconds
            if synchronizer.rate == 0 || lead < 0 || lead > delay + 2 {
                synchronizer.setRate(1, time: CMTime(seconds: time - delay, preferredTimescale: 90_000))
            }
            guard let sample = Self.sample(frame.data, frame.format, at: time) else { continue }
            renderer.enqueue(sample)
            let size = CMVideoFormatDescriptionGetPresentationDimensions(frame.format, usePixelAspectRatio: true, useCleanAperture: true)
            if size != shown {
                shown = size
                report(.playing(size))
            }
        }
    }

    private func end(_ result: rtsp_result, _ message: String) -> Event? {
        switch result {
        case RTSP_CANCELLED: nil
        case RTSP_LOGIN_REFUSED: .loginRefused
        default: .ended(message.isEmpty ? "the camera cannot be reached" : message)
        }
    }

    fileprivate static func sample(_ data: Data, _ format: CMFormatDescription, at seconds: Double, count: Int = 1,
                                   duration: CMTime = .invalid) -> CMSampleBuffer? {
        var block: CMBlockBuffer?, sample: CMSampleBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: data.count, blockAllocator: nil,
                                                 customBlockSource: nil, offsetToData: 0, dataLength: data.count,
                                                 flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr,
              let block, data.withUnsafeBytes({
                  CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: data.count)
              }) == noErr else { return nil }
        var timing = CMSampleTimingInfo(duration: duration, presentationTimeStamp: CMTime(seconds: seconds, preferredTimescale: 90_000),
                                        decodeTimeStamp: .invalid)
        var size = data.count / count
        CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: count,
                                  sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1,
                                  sampleSizeArray: &size, sampleBufferOut: &sample)
        return sample
    }
}

/// The sound of a camera: AAC as it is, telephone formats unpacked first.
private final class CameraSound {
    let renderer = AVSampleBufferAudioRenderer()
    private let codec: rtsp_codec
    private let format: CMAudioFormatDescription
    private let rate: Double
    private let channels: Int

    init?(_ track: rtsp_track) {
        guard track.codec != RTSP_UNKNOWN else { return nil }
        codec = track.codec
        rate = Double(track.sample_rate > 0 ? track.sample_rate : 8000)
        channels = max(1, Int(track.channels))
        let count = UInt32(channels)
        var description = codec == RTSP_AAC
            ? AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatMPEG4AAC, mFormatFlags: 0, mBytesPerPacket: 0,
                                          mFramesPerPacket: 1024, mBytesPerFrame: 0, mChannelsPerFrame: count, mBitsPerChannel: 0, mReserved: 0)
            : AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatLinearPCM,
                                          mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
                                          mBytesPerPacket: 2 * count, mFramesPerPacket: 1, mBytesPerFrame: 2 * count,
                                          mChannelsPerFrame: count, mBitsPerChannel: 16, mReserved: 0)
        var made: CMAudioFormatDescription?
        CMAudioFormatDescriptionCreate(allocator: nil, asbd: &description, layoutSize: 0, layout: nil, magicCookieSize: 0,
                                       magicCookie: nil, extensions: nil, formatDescriptionOut: &made)
        guard let made else { return nil }
        format = made
    }

    func sample(_ data: Data, at seconds: Double) -> CMSampleBuffer? {
        if codec == RTSP_AAC {
            return RTSPSession.sample(data, format, at: seconds, duration: CMTime(value: 1024, timescale: CMTimeScale(rate)))
        }
        let samples = G711.decode(data, aLaw: codec == RTSP_PCMA)
        guard samples.count >= channels else { return nil }
        let bytes = samples.withUnsafeBufferPointer { Data(buffer: $0) }
        return RTSPSession.sample(bytes, format, at: seconds, count: samples.count / channels,
                                  duration: CMTime(value: 1, timescale: CMTimeScale(rate)))
    }
}

private final class SampleLayerView: NSView {
    let sampleLayer = AVSampleBufferDisplayLayer()

    init() {
        super.init(frame: .zero)
        sampleLayer.videoGravity = .resizeAspect
        layer = sampleLayer
        wantsLayer = true
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }
}
