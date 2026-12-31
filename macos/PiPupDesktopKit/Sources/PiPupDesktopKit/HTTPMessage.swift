import Foundation

public struct HTTPRequest: Sendable {
    public var method: String
    public var path: String
    public var query: [String: String]
    /// Header names are lower case.
    public var headers: [String: String]
    public var body: Data
    /// Numeric address of the sender, without interface scope or IPv4 mapping.
    public var remoteAddress: String

    public init(method: String, path: String, query: [String: String] = [:], headers: [String: String] = [:],
                body: Data = Data(), remoteAddress: String = "127.0.0.1") {
        self.method = method
        self.path = path
        self.query = query
        self.headers = headers
        self.body = body
        self.remoteAddress = remoteAddress
    }
}

public struct HTTPResponse: Sendable, Equatable {
    public var status: Int
    public var contentType: String
    public var body: Data

    public init(status: Int, contentType: String, body: Data) {
        self.status = status
        self.contentType = contentType
        self.body = body
    }

    public static func text(_ status: Int = 200, _ message: String = "") -> HTTPResponse {
        HTTPResponse(status: status, contentType: "text/plain; charset=utf-8", body: Data(message.utf8))
    }

    public static func json(_ value: JSONValue, status: Int = 200) -> HTTPResponse {
        HTTPResponse(status: status, contentType: "application/json", body: value.encoded())
    }

    static func invalid(_ message: String) -> HTTPResponse { .text(400, "invalid request: \(message)") }

    private var reason: String {
        switch status {
        case 200: "OK"
        case 400: "Bad Request"
        case 403: "Forbidden"
        case 411: "Length Required"
        case 413: "Content Too Large"
        case 431: "Request Header Fields Too Large"
        case 501: "Not Implemented"
        default: "Error"
        }
    }

    func serialized(keepAlive: Bool) -> Data {
        var head = "HTTP/1.1 \(status) \(reason)\r\n"
        head += "Content-Type: \(contentType)\r\nContent-Length: \(body.count)\r\n"
        head += "Connection: \(keepAlive ? "keep-alive" : "close")\r\n\r\n"
        return Data(head.utf8) + body
    }
}

/// Incremental HTTP/1.1 request parser. Feed it bytes, take complete requests out.
struct HTTPParser {
    static let maxHeader = 64 * 1024
    static let maxBody = 256 * 1024
    static let maxUpload = 32 * 1024 * 1024

    enum Step {
        case needMore
        /// The client waits for "100 Continue" before it sends the body.
        case sendContinue
        case request(HTTPRequest, keepAlive: Bool)
        case failure(HTTPResponse)
    }

    private struct Head {
        var request: HTTPRequest
        var length: Int
        var keepAlive: Bool
    }

    private var buffer = Data()
    private var head: Head?

    mutating func append(_ data: Data) { buffer.append(data) }

    mutating func next() -> Step {
        if head == nil {
            // tolerate blank lines between requests
            while buffer.starts(with: Data("\r\n".utf8)) { buffer = Data(buffer.dropFirst(2)) }
            guard let end = buffer.range(of: Data("\r\n\r\n".utf8)) else {
                return buffer.count > Self.maxHeader ? .failure(.text(431, "headers too large")) : .needMore
            }
            guard end.lowerBound <= Self.maxHeader else { return .failure(.text(431, "headers too large")) }
            switch Self.parseHead(buffer[..<end.lowerBound]) {
            case .failure(let error): return .failure(error.response)
            case .success(let parsed):
                buffer = Data(buffer[end.upperBound...])
                head = parsed
                if parsed.request.headers["expect"]?.lowercased() == "100-continue", buffer.count < parsed.length {
                    return .sendContinue
                }
            }
        }
        guard let h = head, buffer.count >= h.length else { return .needMore }
        var request = h.request
        request.body = Data(buffer.prefix(h.length))
        buffer = Data(buffer.dropFirst(h.length))
        head = nil
        return .request(request, keepAlive: h.keepAlive)
    }

    private struct Failure: Error { let response: HTTPResponse }

    private static func parseHead(_ data: Data) -> Result<Head, Failure> {
        func fail(_ r: HTTPResponse) -> Result<Head, Failure> { .failure(Failure(response: r)) }
        guard let text = String(data: data, encoding: .utf8) else { return fail(.invalid("headers are not text")) }
        var lines = text.components(separatedBy: "\r\n")
        let parts = lines.removeFirst().split(separator: " ")
        guard parts.count == 3, parts[2].hasPrefix("HTTP/1.") else { return fail(.invalid("bad request line")) }

        var headers: [String: String] = [:]
        for line in lines {
            guard let colon = line.firstIndex(of: ":") else { return fail(.invalid("bad header")) }
            let name = line[..<colon].lowercased()
            let value = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
            // two different lengths are a request smuggling trick, never a real client
            if name == "content-length", let old = headers[name], old != value {
                return fail(.invalid("conflicting content-length"))
            }
            headers[name] = value
        }
        if headers["transfer-encoding"] != nil {
            return fail(.text(411, "chunked bodies are not supported; send Content-Length"))
        }
        var length = 0
        if let raw = headers["content-length"] {
            guard let n = Int(raw), n >= 0 else { return fail(.invalid("bad content-length")) }
            length = n
        }
        let upload = headers["content-type"]?.lowercased().hasPrefix("multipart/form-data") == true
        guard length <= (upload ? maxUpload : maxBody) else { return fail(.text(413, "body too large")) }

        let target = parts[1].split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        let request = HTTPRequest(method: String(parts[0]), path: String(target[0]),
                                  query: target.count > 1 ? parseQuery(String(target[1])) : [:], headers: headers)
        let connection = headers["connection"]?.lowercased()
        let keepAlive = parts[2] == "HTTP/1.1" ? connection != "close" : connection == "keep-alive"
        return .success(Head(request: request, length: length, keepAlive: keepAlive))
    }

    static func parseQuery(_ query: String) -> [String: String] {
        func decode(_ s: Substring) -> String {
            let spaced = s.replacingOccurrences(of: "+", with: " ")
            return spaced.removingPercentEncoding ?? spaced
        }
        var out: [String: String] = [:]
        for pair in query.split(separator: "&") {
            let kv = pair.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            let key = decode(kv[0])
            if out[key] == nil { out[key] = kv.count > 1 ? decode(kv[1]) : "" }
        }
        return out
    }
}

/// `multipart/form-data`: text fields plus the uploaded snapshot.
struct MultipartForm {
    var fields: [String: String] = [:]
    var files: [String: Data] = [:]

    init(body: Data, contentType: String) throws {
        guard let boundary = Self.parameter("boundary", in: contentType), !boundary.isEmpty else {
            throw ProtocolError("multipart body without a boundary")
        }
        // a leading CRLF makes the first delimiter look like every other one
        let data = Data("\r\n".utf8) + body
        let delimiter = Data("\r\n--\(boundary)".utf8)
        guard var cursor = data.range(of: delimiter)?.upperBound else { throw ProtocolError("empty multipart body") }
        while let next = data.range(of: delimiter, in: cursor..<data.endIndex) {
            try add(part: data[cursor..<next.lowerBound])
            cursor = next.upperBound
        }
    }

    private mutating func add(part: Data) throws {
        guard let split = part.range(of: Data("\r\n\r\n".utf8)),
              let head = String(data: part[..<split.lowerBound], encoding: .utf8) else {
            throw ProtocolError("malformed multipart part")
        }
        let disposition = head.components(separatedBy: "\r\n")
            .first { $0.lowercased().hasPrefix("content-disposition:") } ?? ""
        guard let name = Self.parameter("name", in: disposition) else { return }
        let content = Data(part[split.upperBound...])
        if Self.parameter("filename", in: disposition) != nil {
            files[name] = content
        } else {
            fields[name] = String(decoding: content, as: UTF8.self)
        }
    }

    private static func parameter(_ name: String, in header: String) -> String? {
        for piece in header.split(separator: ";").dropFirst() {
            let kv = piece.split(separator: "=", maxSplits: 1)
            guard kv.count == 2, kv[0].trimmingCharacters(in: .whitespaces).lowercased() == name else { continue }
            return kv[1].trimmingCharacters(in: CharacterSet(charactersIn: " \"\t"))
        }
        return nil
    }
}
