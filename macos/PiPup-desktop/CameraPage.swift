import AppKit
import PiPupDesktopKit
import WebKit

/// One or more WebRTC cameras (WHEP) in a web view, which brings its own WebRTC stack.
///
/// The page only draws. Its offers go through the app, so the cameras may live on any
/// server and their addresses and passwords never enter the page.
@MainActor
final class CameraPage: NSObject, MediaEngine, WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKNavigationDelegate {
    struct Tile {
        var uri: String
        var label: String?
        var poster: String?
    }

    let isInteractive = false
    var view: NSView { web }
    private let web: WKWebView
    private let tiles: [Tile]
    private let html: String
    private let events: MediaEvents
    private var muted: Bool

    init(tiles: [Tile], columns: Int, gap: Double, muted: Bool, transparent: Bool, events: MediaEvents) {
        self.tiles = tiles
        self.events = events
        self.muted = muted
        let rows = (tiles.count + columns - 1) / columns
        let list = JSONValue.array(tiles.map {
            ["label": .string($0.label ?? ""), "poster": .string($0.poster ?? "")]
        })
        html = Self.page
            // "</script>" in a label must not end the script
            .replacingOccurrences(of: "__TILES__", with: String(decoding: list.encoded(), as: UTF8.self)
                .replacingOccurrences(of: "</", with: "<\\/"))
            .replacingOccurrences(of: "__MUTED__", with: muted ? "true" : "false")
            .replacingOccurrences(of: "__BACKGROUND__", with: transparent ? "transparent" : "#000")
            .replacingOccurrences(of: "__COLUMNS__", with: "\(columns)")
            .replacingOccurrences(of: "__ROWS__", with: "\(rows)")
            .replacingOccurrences(of: "__GAP__", with: "\(Int(min(max(gap, 0), 64)))")

        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.preferences.inactiveSchedulingPolicy = .none
        web = WKWebView(frame: .zero, configuration: configuration)
        super.init()
        let weak = WeakHandler(self)
        configuration.userContentController.add(weak, name: "pipup")
        configuration.userContentController.addScriptMessageHandler(weak, contentWorld: .page, name: "whep")
        web.navigationDelegate = self
        if transparent { web.setValue(false, forKey: "drawsBackground") }
    }

    func start() { web.loadHTMLString(html, baseURL: URL(string: "http://localhost/")) }

    func stop() {
        web.evaluateJavaScript("stop()")
        web.configuration.userContentController.removeAllScriptMessageHandlers()
        web.navigationDelegate = nil
        web.loadHTMLString("", baseURL: nil)
    }

    func setMuted(_ muted: Bool) {
        self.muted = muted
        web.evaluateJavaScript("setMuted(\(muted))")
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any] else { return }
        switch body["type"] as? String {
        case "playing":
            let size = CGSize(width: body["width"] as? Double ?? 0, height: body["height"] as? Double ?? 0)
            events.playing(size: size)
        case "error":
            let tile = body["tile"] as? Int ?? 0
            let name = tiles.count > 1 && tiles.indices.contains(tile) ? (tiles[tile].label ?? "camera \(tile + 1)") + ": " : ""
            events.failed(name + String((body["message"] as? String ?? "unknown error").prefix(120)))
        default: break
        }
    }

    /// Hands a tile's offer to its camera server and returns the answer.
    func userContentController(_ controller: WKUserContentController,
                               didReceive message: WKScriptMessage) async -> (Any?, String?) {
        guard let body = message.body as? [String: Any], let tile = body["tile"] as? Int, tiles.indices.contains(tile),
              let sdp = body["sdp"] as? String, var request = URLRequest(sender: tiles[tile].uri) else {
            return (nil, "bad camera address")
        }
        request.httpMethod = "POST"
        request.timeoutInterval = 10
        request.setValue("application/sdp", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data(sdp.utf8)
        do {
            let (data, response) = try await URLSession.fresh.data(for: request)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard (200..<300).contains(status) else { return (nil, "HTTP \(status)") }
            return (String(decoding: data, as: UTF8.self), nil)
        } catch {
            return (nil, error.localizedDescription)
        }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        events.failed("the video process stopped")
        start()
    }

    /// The content controller keeps its handlers alive, which would keep this page alive.
    private final class WeakHandler: NSObject, WKScriptMessageHandler, WKScriptMessageHandlerWithReply {
        weak var page: CameraPage?
        init(_ page: CameraPage) { self.page = page }
        func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) {
            page?.userContentController(c, didReceive: m)
        }
        func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) async -> (Any?, String?) {
            await page?.userContentController(c, didReceive: m) ?? (nil, "closed")
        }
    }

    private static let page = """
    <!doctype html><meta charset="utf-8"><style>
    html, body { margin: 0; height: 100%; overflow: hidden; background: __BACKGROUND__ }
    main { display: grid; height: 100%; gap: __GAP__px;
           grid-template: repeat(__ROWS__, minmax(0, 1fr)) / repeat(__COLUMNS__, minmax(0, 1fr)) }
    div { position: relative; min-width: 0; min-height: 0 }
    video { position: absolute; width: 100%; height: 100%; object-fit: contain }
    span { position: absolute; left: 8px; bottom: 6px; padding: 2px 8px; border-radius: 6px;
           font: 500 12px -apple-system; color: #fff; background: rgb(0 0 0 / .55) }
    span:empty { display: none }
    </style><main></main><script>
    const tiles = __TILES__, cameras = [];
    let muted = __MUTED__;
    const report = message => webkit.messageHandlers.pipup.postMessage(message);

    class Camera {
      constructor(index, tile) {
        this.index = index;
        this.attempt = 0;
        const box = document.createElement('div'), label = document.createElement('span');
        const video = this.video = document.createElement('video');
        video.autoplay = video.playsInline = true;
        video.muted = muted;
        if (tile.poster) video.poster = tile.poster;
        label.textContent = tile.label;
        box.append(video, label);
        document.querySelector('main').append(box);
        const playing = () => {
          this.attempt = 0;
          report({ type: 'playing', tile: index, width: video.videoWidth, height: video.videoHeight });
        };
        video.addEventListener('playing', playing);
        video.addEventListener('resize', playing);
        this.connect();
        this.watchdog = setInterval(() => this.check(), 2000);
      }

      async connect() {
        this.timer = null;
        this.pc?.close();
        const pc = this.pc = new RTCPeerConnection();
        this.bytes = 0;
        this.heard = Date.now();
        this.audio = !muted;
        pc.addTransceiver('video', { direction: 'recvonly' });
        if (this.audio) pc.addTransceiver('audio', { direction: 'recvonly' });
        const stream = new MediaStream();
        pc.ontrack = event => {
          stream.addTrack(event.track);
          this.video.srcObject = stream;
          this.video.play().catch(() => {});
        };
        pc.onconnectionstatechange = () => {
          if (pc === this.pc && ['failed', 'disconnected'].includes(pc.connectionState)) this.retry('connection lost');
        };
        try {
          await pc.setLocalDescription(await pc.createOffer());
          // the camera's own address is enough to connect, so there is no need to wait for all of ours
          await new Promise(done => { pc.onicecandidate = done; setTimeout(done, 150); });
          const answer = await webkit.messageHandlers.whep.postMessage({ tile: this.index, sdp: pc.localDescription.sdp });
          if (pc === this.pc) await pc.setRemoteDescription({ type: 'answer', sdp: answer });
        } catch (error) {
          if (pc === this.pc) this.retry(String(error?.message ?? error));
        }
      }

      retry(why) {
        if (this.timer || this.stopped) return;
        report({ type: 'error', tile: this.index, message: why });
        this.timer = setTimeout(() => this.connect(), Math.min(8000, 1000 * 2 ** this.attempt++));
      }

      // a camera can stop sending without closing the connection
      async check() {
        const pc = this.pc;
        if (this.timer || !pc) return;
        let bytes = 0;
        (await pc.getStats()).forEach(s => { if (s.type === 'inbound-rtp' && s.kind === 'video') bytes += s.bytesReceived; });
        if (pc !== this.pc) return;
        if (bytes !== this.bytes) { this.bytes = bytes; this.heard = Date.now(); }
        else if (Date.now() - this.heard > 10000) this.retry('no picture');
      }

      setMuted() {
        this.video.muted = muted;
        if (!muted && !this.audio) this.connect();
      }

      stop() {
        this.stopped = true;
        clearInterval(this.watchdog);
        clearTimeout(this.timer);
        this.pc?.close();
        this.pc = null;
      }
    }

    function setMuted(value) { muted = value; cameras.forEach(c => c.setMuted()); }
    function stop() { cameras.forEach(c => c.stop()); }
    tiles.forEach((tile, i) => cameras.push(new Camera(i, tile)));
    </script>
    """
}
