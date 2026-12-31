import Foundation
import os

/// Sends state changes to Home Assistant's webhook, in order and one at a time.
///
/// Home Assistant also reads `/state` every minute, so a push that cannot be delivered
/// is retried once and then dropped.
public actor Pusher {
    public struct Report: Sendable, Equatable {
        public var event: String
        public var status: Int?
        public var error: String?
        public var at: Date
    }

    public typealias Transport = @Sendable (URLRequest) async throws -> Int

    private static let maxPending = 16
    private let transport: Transport
    private let retryDelay: Duration
    private var pending: [(url: URL, event: String, body: Data)] = []
    private var draining = false
    private let report = OSAllocatedUnfairLock<Report?>(initialState: nil)
    /// How the most recent attempt went.
    public nonisolated var last: Report? { report.withLock { $0 } }

    public init(retryDelay: Duration = .seconds(2), transport: @escaping Transport = Pusher.urlSession) {
        self.retryDelay = retryDelay
        self.transport = transport
    }

    public func push(to url: URL, event: String, body: Data) {
        if pending.count >= Self.maxPending { pending.removeFirst() }
        pending.append((url, event, body))
        guard !draining else { return }
        draining = true
        Task { await drain() }
    }

    private func drain() async {
        while !pending.isEmpty {
            let item = pending.removeFirst()
            let status = await post(item.url, item.event, item.body)
            // a 4xx would be refused again, and a newer push already carries newer state
            let delivered = status.map { (200..<500).contains($0) } ?? false
            if delivered || !pending.isEmpty { continue }
            try? await Task.sleep(for: retryDelay)
            if pending.isEmpty { _ = await post(item.url, item.event, item.body) }
        }
        draining = false
    }

    private func post(_ url: URL, _ event: String, _ body: Data) async -> Int? {
        do {
            let status = try await transport(Self.request(url, body))
            let ok = (200..<300).contains(status)
            note(Report(event: event, status: status, error: ok ? nil : "HTTP \(status)", at: Date()))
            return status
        } catch {
            note(Report(event: event, status: nil, error: error.localizedDescription, at: Date()))
            return nil
        }
    }

    private func note(_ new: Report) { report.withLock { $0 = new } }

    /// Button presses use the same transport, but are never retried: a press must not
    /// arrive twice.
    public func sendOnce(to url: URL, body: Data) async -> Bool {
        guard let status = try? await transport(Self.request(url, body)) else { return false }
        return (200..<300).contains(status)
    }

    private static func request(_ url: URL, _ body: Data) -> URLRequest {
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 5)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = body
        return request
    }

    public static let urlSession: Transport = { request in
        let (_, response) = try await URLSession.shared.data(for: request)
        return (response as? HTTPURLResponse)?.statusCode ?? 0
    }
}
