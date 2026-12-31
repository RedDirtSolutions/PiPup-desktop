import Network
import PiPupDesktopKit
import SwiftUI

/// First launch: name the Mac, then wait for Home Assistant to add it.
struct SetupView: View {
    let model: AppModel
    let done: () -> Void
    @State private var finder = HomeAssistantFinder()
    @State private var opensAtLogin = true

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Add this Mac to Home Assistant").font(.title2.bold())
                Text("This Mac appears under Settings → Devices & services. Look for this Mac’s name under Discovered, then choose Add.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding([.horizontal, .top], 20)

            Form {
                NameField(model: model)
                Toggle("Open at login", isOn: $opensAtLogin)
                ConnectionStatus(model: model)
                if let port = model.port, let address = HostInfo.addresses.first {
                    LabeledContent("Not discovered?") {
                        Text("Add the PiPup integration with host \(address), port \(String(port))")
                            .multilineTextAlignment(.trailing).textSelection(.enabled)
                    }
                }
            }
            .formStyle(.grouped)
            .fixedSize(horizontal: false, vertical: true)

            HStack {
                if let url = finder.url {
                    Button("Open Home Assistant") { NSWorkspace.shared.open(url) }
                }
                Spacer()
                Button("Done") {
                    if opensAtLogin != model.opensAtLogin { model.opensAtLogin = opensAtLogin }
                    done()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding([.horizontal, .bottom], 20)
        }
        .frame(width: 480)
        .onAppear { finder.start() }
        .onDisappear { finder.stop() }
    }
}

/// Finds Home Assistant on the network, to offer a link to the right page.
@MainActor @Observable
final class HomeAssistantFinder {
    private(set) var url: URL?
    @ObservationIgnored private var browser: NWBrowser?

    func start() {
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: "_home-assistant._tcp", domain: nil), using: .tcp)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let base = results.lazy.compactMap { result -> URL? in
                guard case .bonjour(let txt) = result.metadata else { return nil }
                let text = [txt["internal_url"], txt["base_url"]].compactMap { $0 }.first { !$0.isEmpty }
                guard let url = text.flatMap(URL.init(string:)), ["http", "https"].contains(url.scheme) else { return nil }
                return url
            }.first
            Task { @MainActor in self?.url = base?.appending(path: "config/integrations/dashboard") }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    func stop() {
        browser?.cancel()
        browser = nil
    }
}
