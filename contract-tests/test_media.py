"""Streams and pictures, from a local server that can also misbehave."""
import os
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest
import pytest_socket

from conftest import state
from this_system import SYSTEM
from test_windows import call, clean, edges, notify, png, settled, windows  # noqa: F401


@pytest.fixture(autouse=True)
def verify_cleanup():
    """Replaces Home Assistant's check for stray threads; these tests do not use Home Assistant."""
    yield


@pytest.fixture(scope="module")
def files(tmp_path_factory):
    d = tmp_path_factory.mktemp("media")
    source = ["-f", "lavfi", "-i", "testsrc2=size=640x480:rate=25:duration=6", "-f", "lavfi", "-i", "sine=duration=6"]
    h264 = ["-c:v", SYSTEM.encoder, "-g", "25", "-c:a", "aac", "-shortest"]
    run = lambda *a: subprocess.run(["ffmpeg", "-y", "-v", "error", *a], check=True, cwd=d)
    run(*source, *h264, "-movflags", "faststart", "clip.mp4")
    run(*source, *h264, "-hls_time", "2", "-hls_list_size", "0", "live.m3u8")
    run("-f", "lavfi", "-i", "testsrc2=size=640x480:rate=1:duration=2", "f%d.jpg")
    return d


@pytest.fixture(scope="module")
def media(files):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        mjpeg_open = 0
        refuse = False
        seen = []

        def do_GET(self):
            name = self.path.split("?")[0].lstrip("/")
            Handler.seen.append((self.path, self.headers.get("Authorization")))
            if Handler.refuse:
                return self.reply(503, "text/plain", b"down")
            if name == "mjpeg":
                return self.mjpeg()
            if name == "p.png":
                return self.reply(200, "image/png", png())
            if name == "page":
                return self.reply(200, "text/html", b"<body style='background:#123'>hello")
            if name == "videopage":
                return self.reply(200, "text/html", b"<video src='/clip.mp4' autoplay loop></video>")
            path = files / name
            if not path.exists():
                return self.reply(404, "text/plain", b"no")
            data = path.read_bytes()
            kind = {"mp4": "video/mp4", "m3u8": "application/vnd.apple.mpegurl", "ts": "video/mp2t", "jpg": "image/jpeg"}[name.split(".")[-1]]
            wanted = self.headers.get("Range")
            if wanted:
                first, last = wanted.removeprefix("bytes=").split("-")
                first, last = int(first), min(int(last or len(data) - 1), len(data) - 1)
                return self.reply(206, kind, data[first:last + 1], {"Content-Range": f"bytes {first}-{last}/{len(data)}"})
            self.reply(200, kind, data, {"Accept-Ranges": "bytes"})

        def reply(self, status, kind, body, extra={}):
            self.send_response(status)
            for k, v in {"Content-Type": kind, "Content-Length": len(body), **extra}.items():
                self.send_header(k, str(v))
            self.end_headers()
            self.wfile.write(body)

        def mjpeg(self):
            Handler.mjpeg_open += 1
            self.send_response(200)
            self.send_header("Content-Type", "multipart/x-mixed-replace; boundary=frame")
            self.send_header("Connection", "close")
            self.end_headers()
            try:
                for i in range(300):
                    jpeg = (files / f"f{i % 2 + 1}.jpg").read_bytes()
                    self.wfile.write(b"--frame\r\nContent-Type: image/jpeg\r\nContent-Length: %d\r\n\r\n" % len(jpeg) + jpeg + b"\r\n")
                    time.sleep(0.1)
            except OSError:
                pass
            finally:
                Handler.mjpeg_open -= 1

        def log_message(self, *_):
            pass

    pytest_socket.enable_socket()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    Handler.url = f"http://127.0.0.1:{server.server_port}"
    yield Handler
    server.shutdown()


def playing(key, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        m = windows().get(key, {}).get("media") or {}
        if m.get("playing"):
            return m
        time.sleep(0.1)
    pytest.fail(f"{key} never played: {m}")


@pytest.mark.parametrize("name", ["clip.mp4", "live.m3u8"])
def test_video_plays_and_takes_its_own_shape(media, name):
    notify("v", media={"video": {"uri": f"{media.url}/{name}", "width": 400, "muted": True}})
    m = playing("v")
    assert (m["width"], m["height"]) == (640, 480)
    e = edges(settled()["v"])
    s = state()["lastPopup"]
    assert s["firstFrameMs"] > 0 and s["mediaError"] is None
    # 4:3 picture at the asked width, not the 16:9 it opened with
    assert e["h"] > e["w"] * 0.7


def test_camera_entity_mjpeg_plays_and_closes(media):
    notify("cam", media={"web": {"uri": f"{media.url}/mjpeg?token=a&b=c", "width": 640, "height": 360, "muted": True}})
    playing("cam")
    assert media.mjpeg_open >= 1
    call("/cancel", {"id": "cam"})
    for _ in range(40):
        if media.mjpeg_open == 0:
            break
        time.sleep(0.1)
    assert media.mjpeg_open == 0, "the camera is still being read after the popup closed"


def test_text_change_does_not_restart_the_stream(media):
    stream = {"web": {"uri": f"{media.url}/mjpeg?keep", "width": 320, "height": 240}}
    notify("cam", media=stream)
    playing("cam")
    before = len([p for p, _ in media.seen if "keep" in p])
    notify("cam", media=stream, title="Someone new", message="at the door")
    time.sleep(0.5)
    assert windows()["cam"]["media"]["playing"]
    assert len([p for p, _ in media.seen if "keep" in p]) == before
    notify("cam", media={"image": {"uri": f"{media.url}/p.png", "width": 100}})
    time.sleep(0.5)
    assert windows()["cam"]["media"]["picture"]


@pytest.mark.parametrize("page", ["page", "videopage"])
def test_web_pages(media, page):
    notify("w", media={"web": {"uri": f"{media.url}/{page}", "width": 320, "height": 200, "muted": True}})
    playing("w")


def test_picture_keeps_its_shape_and_poster_shows(media):
    notify("p", media={"image": {"uri": f"{media.url}/p.png", "width": 200}})
    notify("s", position=1, media={"whep": {"uri": "http://127.0.0.1:1/", "width": 320, "height": 240,
                                            "poster": f"{media.url}/p.png", "posterMode": "fit"}})
    time.sleep(1)
    end = time.time() + 5  # Windows tries a refused connection for two seconds
    while not windows()["s"]["media"]["problem"] and time.time() < end:
        time.sleep(0.1)
    w = settled()
    assert w["p"]["media"]["picture"] and edges(w["p"])["h"] > edges(w["p"])["w"]
    assert w["s"]["media"]["poster"] and not w["s"]["media"]["playing"] and w["s"]["media"]["problem"]
    assert state()["lastPopup"]["mediaError"]


def test_password_in_the_address_goes_into_a_header(media):
    notify("p", media={"image": {"uri": f"{media.url.replace('//', '//cam:p%40ss@')}/p.png?auth", "width": 200}})
    time.sleep(0.6)
    assert ("/p.png?auth", "Basic Y2FtOnBAc3M=") in media.seen


def test_video_comes_back_after_the_server_was_down(media):
    media.refuse = True
    notify("v", media={"video": {"uri": f"{media.url}/clip.mp4", "width": 320}})
    time.sleep(1.5)
    assert windows()["v"]["media"]["problem"]
    media.refuse = False
    playing("v")


LIVE = os.environ.get("PIPUP_LIVE_WHEP")  # e.g. http://frigate:1984/api/webrtc?src=


@pytest.mark.skipif(not LIVE, reason="needs PIPUP_LIVE_WHEP and PIPUP_LIVE_CAMERAS")
def test_live_cameras():
    names = os.environ["PIPUP_LIVE_CAMERAS"].split(",")
    for i, name in enumerate(names):
        notify(name, position=2, stack="horizontal", padding=6, titleSize=12,
               media={"whep": {"uri": LIVE + name, "width": 270, "height": 221}})
    notify("wall", position=1, media={"grid": {"items": [{"uri": LIVE + n, "label": n} for n in names], "width": 960, "height": 540}})
    for name in [*names, "wall"]:
        assert playing(name)["width"] > 0
