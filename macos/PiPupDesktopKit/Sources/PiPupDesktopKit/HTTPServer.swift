import Foundation
import Network
import os

let log = Logger(subsystem: "au.com.reddirtsolutions.pipupdesktop", category: "server")

/// The device's web server, which also announces it over mDNS.
///
/// All mutable state is confined to `queue`.
public final class HTTPServer: @unchecked Sendable {
    public typealias Handler = @Sendable (HTTPRequest) async -> HTTPResponse

    public struct Announcement: Sendable, Equatable {
        public var id: String
        public var name: String
        public var version: String
        public init(id: String, name: String, version: String) {
            self.id = id
            self.name = name
            self.version = version
        }
    }

    public enum Status: Sendable, Equatable {
        case starting
        case running(port: UInt16)
        case failed(String)
    }

    public static let defaultPort: UInt16 = 7979
    private static let maxConnections = 64

    private let queue = DispatchQueue(label: "pipup.http")
    private let handler: Handler
    private let onStatus: @Sendable (Status) -> Void
    private let preferredPort: UInt16
    private var announcement: Announcement?
    private var listener: NWListener?
    private var connections: [ObjectIdentifier: Connection] = [:]
    private var stopped = true
    private var attempt = 0

    /// `announcement` nil keeps the server off mDNS (tests).
    public init(port: UInt16 = HTTPServer.defaultPort, announcement: Announcement?,
                onStatus: @escaping @Sendable (Status) -> Void, handler: @escaping Handler) {
        preferredPort = port
        self.announcement = announcement
        self.onStatus = onStatus
        self.handler = handler
    }

    public func start() {
        queue.async { [self] in
            guard stopped else { return }
            stopped = false
            attempt = 0
            listen()
        }
    }

    public func stop() {
        queue.async { [self] in
            stopped = true
            listener?.cancel()
            listener = nil
            connections.values.forEach { $0.close() }
            connections.removeAll()
        }
    }

    /// Announce a changed device name.
    public func update(_ announcement: Announcement) {
        queue.async { [self] in
            self.announcement = announcement
            listener?.service = service()
        }
    }

    private func service() -> NWListener.Service? {
        guard let a = announcement else { return nil }
        // an mDNS instance name holds at most 63 bytes
        var name = "PiPup-desktop \(a.name)"
        while name.utf8.count > 63 { name.removeLast() }
        let txt = NWTXTRecord(["id": a.id, "name": String(a.name.prefix(100)), "version": a.version])
        return NWListener.Service(name: name, type: "_pipup._tcp", txtRecord: txt)
    }

    /// Tries the usual port first, then its neighbours, then any free one. Home Assistant
    /// follows the announced port.
    private func listen() {
        guard !stopped else { return }
        onStatus(.starting)
        let port: NWEndpoint.Port
        switch attempt {
        case 0..<5 where preferredPort != 0: port = NWEndpoint.Port(rawValue: preferredPort + UInt16(attempt)) ?? .any
        default: port = .any
        }
        let parameters = NWParameters.tcp
        parameters.allowLocalEndpointReuse = true
        guard let listener = try? NWListener(using: parameters, on: port) else {
            retry("could not open port \(port)")
            return
        }
        listener.service = service()
        listener.stateUpdateHandler = { [weak self, weak listener] state in
            guard let self, let listener, listener === self.listener else { return }
            switch state {
            case .ready:
                attempt = 0
                onStatus(.running(port: listener.port?.rawValue ?? 0))
            case .failed(let error):
                listener.cancel()
                self.listener = nil
                retry(error.localizedDescription)
            default: break
            }
        }
        listener.newConnectionHandler = { [weak self] in self?.accept($0) }
        self.listener = listener
        listener.start(queue: queue)
    }

    private func retry(_ reason: String) {
        log.error("listener failed: \(reason, privacy: .public)")
        attempt += 1
        if attempt > 5 { onStatus(.failed(reason)) }
        let delay = attempt <= 5 ? 0.2 : min(30, Double(attempt - 5) * 2)
        queue.asyncAfter(deadline: .now() + delay) { [weak self] in self?.listen() }
    }

    private func accept(_ raw: NWConnection) {
        guard connections.count < Self.maxConnections else {
            raw.cancel()
            return
        }
        let connection = Connection(raw, queue: queue, handler: handler) { [weak self] in
            self?.connections[$0] = nil
        }
        connections[ObjectIdentifier(connection)] = connection
        connection.start()
    }
}

/// One client connection. Confined to the server's queue.
private final class Connection: @unchecked Sendable {
    /// Longer than Home Assistant keeps idle connections (15 s), so it is never us who
    /// closes one just as it is being reused.
    private static let idleTimeout = 75.0

    private let raw: NWConnection
    private let queue: DispatchQueue
    private let handler: HTTPServer.Handler
    private let onClose: (ObjectIdentifier) -> Void
    private var parser = HTTPParser()
    private var idle: DispatchWorkItem?
    private var closed = false
    private let remote: String

    init(_ raw: NWConnection, queue: DispatchQueue, handler: @escaping HTTPServer.Handler,
         onClose: @escaping (ObjectIdentifier) -> Void) {
        self.raw = raw
        self.queue = queue
        self.handler = handler
        self.onClose = onClose
        if case .hostPort(let host, _) = raw.endpoint { remote = normalizedAddress(host) } else { remote = "" }
    }

    func start() {
        raw.stateUpdateHandler = { [weak self] state in
            switch state {
            case .failed, .cancelled: self?.close()
            default: break
            }
        }
        raw.start(queue: queue)
        receive()
    }

    func close() {
        guard !closed else { return }
        closed = true
        idle?.cancel()
        raw.cancel()
        onClose(ObjectIdentifier(self))
    }

    private func restartIdleTimer() {
        idle?.cancel()
        let item = DispatchWorkItem { [weak self] in self?.close() }
        idle = item
        queue.asyncAfter(deadline: .now() + Self.idleTimeout, execute: item)
    }

    private func receive() {
        restartIdleTimer()
        raw.receive(minimumIncompleteLength: 1, maximumLength: 256 * 1024) { [weak self] data, _, done, error in
            guard let self, !closed else { return }
            if let data { parser.append(data) }
            if error != nil || (done && data == nil) { return close() }
            process()
        }
    }

    private func process() {
        switch parser.next() {
        case .needMore:
            receive()
        case .sendContinue:
            raw.send(content: Data("HTTP/1.1 100 Continue\r\n\r\n".utf8), completion: .contentProcessed { _ in })
            process()
        case .failure(let response):
            send(response, keepAlive: false)
        case .request(var request, let keepAlive):
            idle?.cancel()
            request.remoteAddress = remote
            Task { [handler, queue, request] in
                let response = await handler(request)
                queue.async { self.send(response, keepAlive: keepAlive) }
            }
        }
    }

    private func send(_ response: HTTPResponse, keepAlive: Bool) {
        guard !closed else { return }
        raw.send(content: response.serialized(keepAlive: keepAlive), completion: .contentProcessed { [weak self] error in
            guard let self else { return }
            // a pipelined request may already be in the buffer
            if error == nil && keepAlive { process() } else { close() }
        })
    }
}

/// "10.0.0.5" for 10.0.0.5, ::ffff:10.0.0.5 and 10.0.0.5%en0 alike.
func normalizedAddress(_ host: NWEndpoint.Host) -> String {
    switch host {
    case .ipv4(let a): return "\(a)".components(separatedBy: "%")[0]
    case .ipv6(let a):
        if let v4 = a.asIPv4 { return "\(v4)".components(separatedBy: "%")[0] }
        return "\(a)".components(separatedBy: "%")[0]
    case .name(let name, _): return name
    @unknown default: return ""
    }
}
