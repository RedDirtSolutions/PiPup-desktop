import AppKit
import PiPupDesktopKit
import WebKit

/// Any web page, including the MJPEG address the integration sends for a camera entity.
@MainActor
final class WebPage: NSObject, MediaEngine, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
    let isInteractive = true
    var view: NSView { web }
    private let web: WKWebView
    private let stream: PopupProps.Stream
    private let events: MediaEvents
    private var showsMJPEG = false
    private var crashes = 0
    private var settle: Task<Void, Never>?

    init(_ stream: PopupProps.Stream, muted: Bool, events: MediaEvents) {
        self.stream = stream
        self.events = events
        let configuration = WKWebViewConfiguration()
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.preferences.inactiveSchedulingPolicy = .none
        web = WKWebView(frame: .zero, configuration: configuration)
        super.init()
        let scripts = configuration.userContentController
        scripts.add(WeakHandler(self), name: "pipup")
        scripts.addUserScript(WKUserScript(source: Self.script.replacingOccurrences(of: "__MUTED__", with: "\(muted)"),
                                           injectionTime: .atDocumentStart, forMainFrameOnly: false))
        web.navigationDelegate = self
        web.uiDelegate = self
        if stream.transparent { web.setValue(false, forKey: "drawsBackground") }
    }

    func start() {
        guard let request = URLRequest(sender: stream.uri) else { return events.failed("not a web address") }
        web.load(request)
    }

    func stop() {
        settle?.cancel()
        web.configuration.userContentController.removeAllScriptMessageHandlers()
        web.navigationDelegate = nil
        web.uiDelegate = nil
        web.stopLoading()
        web.loadHTMLString("", baseURL: nil)
    }

    func setMuted(_ muted: Bool) { web.evaluateJavaScript("window.__pipupMute?.(\(muted))") }

    // MARK: Loading

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        ["http", "https", "about", "data", "blob"].contains(action.request.url?.scheme?.lowercased()) ? .allow : .cancel
    }

    /// WebKit shows a bare MJPEG stream at its own size; an image element makes it fit.
    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        if let http = response.response as? HTTPURLResponse, response.isForMainFrame {
            if http.statusCode >= 400 { events.failed("HTTP \(http.statusCode)") }
            let type = http.value(forHTTPHeaderField: "Content-Type")?.lowercased() ?? ""
            if type.hasPrefix("multipart/x-mixed-replace"), !showsMJPEG, let url = http.url {
                showsMJPEG = true
                let quoted = url.absoluteString.replacingOccurrences(of: "&", with: "&amp;")
                    .replacingOccurrences(of: "\"", with: "&quot;")
                let background = stream.transparent ? "transparent" : "#000"
                Task { web.loadHTMLString(Self.mjpeg(quoted, background), baseURL: url) }
                return .cancel
            }
        }
        return response.canShowMIMEType ? .allow : .cancel
    }

    /// The page has painted. Unless it holds a video, that is its first picture.
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        guard !showsMJPEG else { return }
        settle?.cancel()
        settle = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(700))
            guard !Task.isCancelled, let self else { return }
            let hasVideo = try? await web.evaluateJavaScript("window.__pipupHasVideo === true") as? Bool
            if hasVideo != true { events.playing(size: nil) }
            // a page whose video never starts still beats a poster that never leaves
            try? await Task.sleep(for: .seconds(20))
            if !Task.isCancelled { events.playing(size: nil) }
        }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        report(error)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { report(error) }

    private func report(_ error: Error) {
        let e = error as NSError
        // cancelled, or replaced by the MJPEG page
        if e.code == NSURLErrorCancelled || (e.domain == "WebKitErrorDomain" && e.code == 102) { return }
        events.failed(e.localizedDescription)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        events.failed("the page crashed")
        crashes += 1
        if crashes <= 2 { start() }
    }

    func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                 initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision { .deny }

    /// Links meant for a new window open in the browser.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction,
                 windowFeatures: WKWindowFeatures) -> WKWebView? {
        if action.navigationType == .linkActivated, let url = action.request.url, ["http", "https"].contains(url.scheme) {
            NSWorkspace.shared.open(url)
        }
        return nil
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        switch message.body as? String {
        case "playing": events.playing(size: nil)
        case "sound": events.soundFound()
        case "failed": events.failed("the camera picture stopped")
        default: break
        }
    }

    private final class WeakHandler: NSObject, WKScriptMessageHandler {
        weak var page: WebPage?
        init(_ page: WebPage) { self.page = page }
        func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) {
            page?.userContentController(c, didReceive: m)
        }
    }

    private static func mjpeg(_ url: String, _ background: String) -> String {
        """
        <!doctype html><style>html, body { margin: 0; height: 100%; background: \(background) }
        img { width: 100%; height: 100%; object-fit: contain }</style><img><script>
        const img = document.querySelector('img'), report = m => webkit.messageHandlers.pipup.postMessage(m);
        let wait = 1000, shown = false;
        img.onload = () => { wait = 1000; if (!shown) { shown = true; report('playing'); } };
        img.onerror = () => { report('failed'); shown = false; setTimeout(load, wait); wait = Math.min(8000, wait * 2); };
        // the address is signed, so only the part after # may change
        const load = () => { img.src = "\(url)#" + Date.now(); };
        load();
        </script>
        """
    }

    /// Finds videos (also inside shadow roots, where go2rtc keeps its own), keeps them muted
    /// if asked, and says when one plays.
    private static let script = """
    (() => {
      let muted = __MUTED__;
      const report = m => webkit.messageHandlers.pipup.postMessage(m), known = new Set(), roots = new Set();
      const apply = media => { if (muted) media.muted = true; };
      window.__pipupMute = value => { muted = value; known.forEach(m => { m.muted = value; }); };
      const add = media => {
        if (known.has(media)) return;
        known.add(media);
        report('sound');
        if (media.tagName === 'VIDEO') window.__pipupHasVideo = true;
        apply(media);
        media.addEventListener('volumechange', () => { if (muted && !media.muted) apply(media); });
        const playing = () => { if (media.tagName === 'VIDEO') report('playing'); };
        if (!media.paused && media.readyState >= 2) playing();
        media.addEventListener('playing', playing);
      };
      const scan = root => {
        if (!roots.has(root)) {
          roots.add(root);
          new MutationObserver(() => scan(root)).observe(root, { childList: true, subtree: true });
        }
        root.querySelectorAll('video, audio').forEach(add);
        root.querySelectorAll('*').forEach(e => { if (e.shadowRoot && !roots.has(e.shadowRoot)) scan(e.shadowRoot); });
      };
      scan(document);
      addEventListener('load', () => scan(document));
    })();
    """
}
