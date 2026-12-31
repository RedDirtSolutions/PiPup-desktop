import Foundation
import Testing
@testable import PiPupDesktopKit

private func props(_ json: String) throws -> PopupProps { try PopupProps(json: Data(json.utf8)) }

@Suite struct PopupPropsTests {
    @Test func defaultsMatchTheTVApp() throws {
        let p = try props("{}")
        #expect(p.duration == 30 && p.position == .topRight && p.titleSize == 16 && p.messageSize == 12)
        #expect(p.dismissScreensaver && p.media == nil && p.buttons.isEmpty)
    }

    @Test(arguments: zip(0..<9, ["TopRight", "TopLeft", "BottomRight", "BottomLeft", "Center", "TopCenter",
                                 "BottomCenter", "CenterLeft", "CenterRight"]))
    func positionsKeepTheirProtocolOrder(index: Int, name: String) throws {
        #expect(try props("{\"position\": \(index)}").position.name == name)
        #expect(try props("{\"position\": \"\(name)\"}").position.rawValue == index)
    }

    @Test func parsesTheStreetCameraPopup() throws {
        let p = try props("""
        {"duration":600,"position":0,"id":"security_camera","title":"Street, front","padding":6,"titleSize":12,
         "stack":"vertical","somethingNew":{"a":1},
         "media":{"whep":{"uri":"http://go2rtc:1984/api/webrtc?src=ch2_sub","width":360,"height":295,"muted":true,
                          "poster":"http://frigate/latest.jpg"}}}
        """)
        guard case .whep(let s) = p.media else { Issue.record("not whep"); return }
        #expect(s.width == 360 && s.height == 295 && s.muted && s.poster != nil)
        #expect(p.stack == "vertical" && p.padding == 6)
    }

    @Test func gridDropsEmptyTilesAndStopsAtNine() throws {
        let items = (["{\"uri\":\"\"}"] + (1...12).map { "{\"uri\":\"http://x/\($0)\"}" }).joined(separator: ",")
        guard case .grid(let g) = try props("{\"media\":{\"grid\":{\"items\":[\(items)],\"fullscreen\":true}}}").media else {
            Issue.record("not a grid"); return
        }
        #expect(g.items.count == 9 && g.items[0].uri == "http://x/1" && g.fullscreen)
    }

    @Test(arguments: ["[]", "nonsense", "", "{\"position\":9}", "{\"duration\":\"soon\"}", "{\"titleSize\":[1]}",
                      "{\"media\":{\"hologram\":{}}}", "{\"media\":{\"whep\":{}}}", "{\"buttons\":[{\"id\":\"x\"}]}",
                      "{\"duration\":1e300}"])
    func rejectsBadInput(json: String) { #expect(throws: ProtocolError.self) { try props(json) } }

    @Test func resendsWithANewTokenOrClockCountAsTheSamePopup() throws {
        let a = try props(#"{"id":"a","title":"t","duration":5,"callback":"http://h/1","clock":{"seconds":1}}"#)
        let b = try props(#"{"id":"a","title":"t","duration":9,"callback":"http://h/2","clock":{"seconds":4}}"#)
        #expect(a.sameContent(as: b))
        #expect(!a.sameContent(as: try props(#"{"id":"a","title":"other"}"#)))
    }

    @Test func snapshotFormFromPythonText() throws {
        let p = try PopupProps(form: ["duration": "15", "position": "3", "showProgress": "True", "titleSize": "18.0",
                                      "imageWidth": "640", "clock": "{'seconds': 3}", "opacity": "0.5"], image: Data([1]))
        #expect(p.duration == 15 && p.position == .bottomLeft && p.showProgress && p.titleSize == 18 && p.opacity == 0.5)
        #expect(p.media == .upload(Data([1]), width: 640))
    }
}

@Suite struct HTTPParserTests {
    private func run(_ text: String, chunk: Int = .max) -> [HTTPParser.Step] {
        var parser = HTTPParser(), steps: [HTTPParser.Step] = []
        var data = Data(text.utf8)
        repeat {
            parser.append(Data(data.prefix(chunk)))
            data = Data(data.dropFirst(chunk))
            loop: while true {
                let step = parser.next()
                switch step {
                case .needMore: break loop
                case .failure: steps.append(step); return steps
                default: steps.append(step)
                }
            }
        } while !data.isEmpty
        return steps
    }

    @Test(arguments: [1, 7, 10_000]) func parsesHoweverTheBytesArrive(chunk: Int) {
        let steps = run("POST /cancel?id=front%20door&x=a+b HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nhelloGET /state HTTP/1.1\r\n\r\n",
                        chunk: chunk)
        guard steps.count == 2, case .request(let a, true) = steps[0], case .request(let b, true) = steps[1] else {
            Issue.record("\(steps)"); return
        }
        #expect(a.path == "/cancel" && a.query == ["id": "front door", "x": "a b"] && a.body == Data("hello".utf8))
        #expect(b.path == "/state" && b.body.isEmpty)
    }

    @Test(arguments: [("Content-Length: -1", 400), ("Content-Length: 5\r\nContent-Length: 6", 400),
                      ("Transfer-Encoding: chunked", 411), ("Content-Length: 300000", 413), ("nocolon", 400)])
    func refusesBadFraming(header: String, status: Int) {
        guard case .failure(let r)? = run("POST /notify HTTP/1.1\r\n\(header)\r\n\r\n").first else {
            Issue.record("accepted"); return
        }
        #expect(r.status == status)
    }

    @Test func webhookURLSurvivesTheQueryString() {
        #expect(HTTPParser.parseQuery("webhook=http%3A%2F%2F192.168.1.90%3A8123%2Fapi%2Fwebhook%2Fabc")["webhook"]
            == "http://192.168.1.90:8123/api/webhook/abc")
    }

    @Test func multipartKeepsBinaryIntact() throws {
        let image = Data([0xFF, 0xD8, 13, 10, 45, 45, 0, 13, 10])
        var body = Data("--B\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHé\r\n--B\r\nContent-Disposition: form-data; name=\"image\"; filename=\"s.jpg\"\r\n\r\n".utf8)
        body += image + Data("\r\n--B--\r\n".utf8)
        let form = try MultipartForm(body: body, contentType: "multipart/form-data; boundary=B")
        #expect(form.fields == ["title": "Hé"] && form.files["image"] == image)
    }
}
