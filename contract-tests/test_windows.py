"""What popups do on screen: places, stacks, dragging, clicking. Drives the real app."""
import json
import struct
import threading
import time
import zlib
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

import pytest

from conftest import PORT, state
from this_system import SYSTEM


@pytest.fixture(autouse=True)
def verify_cleanup():
    """Replaces Home Assistant's check for stray threads; these tests do not use Home Assistant."""
    yield


def call(path, query=None, body=None):
    url = f"http://127.0.0.1:{PORT}{path}" + (f"?{urllib.parse.urlencode(query)}" if query else "")
    data = json.dumps(body).encode() if body is not None else b""
    request = urllib.request.Request(url, data=data, method="POST", headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=10) as r:
        return r.read()


def notify(id, **fields):
    call("/notify", body={"id": id, "title": id, "duration": 60, **fields})


def screen():
    return json.loads(call("/test/windows"))


def windows():
    return {w["key"]: w for w in screen()["windows"]}


def settled(timeout=3):
    """Window frames once nothing is moving any more."""
    end, last = time.time() + timeout, None
    while time.time() < end:
        now = windows()
        if now == last:
            return now
        last = now
        time.sleep(0.12)
    pytest.fail("windows never came to rest")


def edges(w):
    x, y, width, height = w["frame"]
    return {"left": x, "right": x + width, "bottom": y, "top": y + height, "w": width, "h": height}


@pytest.fixture(autouse=True)
def clean(app):
    call("/test/reset")
    yield
    call("/cancel", {"all": "true"})
    call("/test/reset")
    call("/test/size", {"factor": 1})
    call("/test/look", {"look": "native"})


def test_floats_above_everything_on_every_space():
    notify("a")
    w = settled()["a"]
    assert w["visible"] and w["alpha"] == 1 and SYSTEM.is_on_top(w) and w["allSpaces"]


def test_stack_closes_the_gap_and_keeps_its_order():
    for id in "abc":
        notify(id, position=0, stack="vertical")
    s, w = screen(), settled()
    gap = 12 * s["scale"]
    assert edges(w["a"])["top"] == pytest.approx(s["area"][1] + s["area"][3] - 20 * s["scale"], abs=1)
    assert edges(w["b"])["top"] == pytest.approx(edges(w["a"])["bottom"] - gap, abs=1.5)
    assert edges(w["c"])["top"] == pytest.approx(edges(w["b"])["bottom"] - gap, abs=1.5)
    # an update keeps the popup's place even when it grows, and moves the ones after it
    notify("b", position=0, stack="vertical", message="now with a second line")
    w2 = settled()
    assert edges(w2["b"])["top"] == edges(w["b"])["top"] and edges(w2["b"])["h"] > edges(w["b"])["h"]
    assert edges(w2["c"])["top"] < edges(w["c"])["top"]
    call("/cancel", {"id": "a"})
    w3 = settled()
    assert edges(w3["b"])["top"] == edges(w["a"])["top"]


def test_the_camera_layout_fits_this_screen():
    media = lambda w, h: {"whep": {"uri": "http://127.0.0.1:1/", "width": w, "height": h}}
    notify("big", position=0, media=media(720, 540))
    for i in range(6):
        notify(f"tile{i}", position=2, stack="horizontal", padding=6, titleSize=12, media=media(270, 221))
    s, w = screen(), settled()
    ax, ay, aw, ah = s["area"]
    boxes = [edges(v) for v in w.values()]
    assert len(boxes) == 7
    for b in boxes:
        assert b["left"] >= ax and b["right"] <= ax + aw and b["bottom"] >= ay and b["top"] <= ay + ah
    for i, a in enumerate(boxes):
        for b in boxes[i + 1:]:
            assert a["right"] <= b["left"] or b["right"] <= a["left"] or a["top"] <= b["bottom"] or b["top"] <= a["bottom"]


def test_drag_moves_a_popup_and_it_stays_there():
    for id in "ab":
        notify(id, position=0, stack="vertical")
    before = settled()
    call("/test/drag", {"key": "a", "x": 20, "y": 20, "dx": -400, "dy": -200})
    after = settled()
    x, y, *_ = before["a"]["frame"]
    assert after["a"]["moved"] and after["a"]["frame"][:2] == [x - 400, y - 200]
    # the rest of the stack closes up
    assert edges(after["b"])["top"] == edges(before["a"])["top"]
    # an update leaves it where it is, a new popup with the same id opens there too
    notify("a", position=0, stack="vertical", title="updated")
    assert edges(settled()["a"])["top"] == edges(after["a"])["top"]
    call("/cancel", {"id": "a"})
    settled()
    notify("a", position=0, stack="vertical")
    assert settled()["a"]["frame"] == after["a"]["frame"]
    call("/test/reset")
    back = settled()
    assert not back["a"]["moved"] and edges(back["b"])["top"] == edges(before["a"])["top"]


def test_dropping_off_screen_brings_it_back():
    notify("a", position=0)
    settled()
    call("/test/drag", {"key": "a", "x": 20, "y": 20, "dx": 5000, "dy": 5000})
    s, w = screen(), edges(settled()["a"])
    ax, ay, aw, ah = s["area"]
    assert w["right"] <= ax + aw and w["top"] <= ay + ah


# a 40 x 80 px picture, so it is taller than the text beside it
def png(width=40, height=80):
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = (b"\0" + b"\x40\x80\xff" * width) * height
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


class Callbacks:
    """A stand-in for Home Assistant: collects button presses and serves a slow picture."""

    def __init__(self):
        self.seen = seen = []

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                time.sleep(0.6)
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.end_headers()
                self.wfile.write(png())

            def do_POST(self):
                seen.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
                self.send_response(200)
                self.end_headers()

            def log_message(self, *_):
                pass

        self.server = HTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}/cb"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


@pytest.fixture
def callbacks():
    c = Callbacks()
    yield c
    c.server.shutdown()


def test_stack_makes_room_when_a_picture_arrives_late(callbacks):
    notify("a", position=0, stack="vertical", icon=callbacks.url, iconWidth=100)
    notify("b", position=0, stack="vertical")
    early = settled()
    time.sleep(1)
    late = settled()
    assert edges(late["a"])["h"] > edges(early["a"])["h"]
    assert edges(late["a"])["top"] == edges(early["a"])["top"]
    assert edges(late["b"])["top"] == pytest.approx(edges(late["a"])["bottom"] - 12 * screen()["scale"], abs=1.5)


def button_popup(callbacks, **extra):
    # no title, so the only thing in the popup is the button
    call("/notify", body={"id": "door", "duration": 60, "callback": callbacks.url,
                          "buttons": [{"id": "open", "label": "Open the front door"}], **extra})
    _, _, w, h = settled()["door"]["frame"]
    return {"key": "door", "x": 30 * screen()["scale"] + 15, "y": h / 2}


def test_click_presses_a_button_once(callbacks):
    call("/test/click", button_popup(callbacks))
    time.sleep(0.5)
    assert [c["button"] for c in callbacks.seen] == ["open"]
    assert "door" not in settled()


def test_keep_open_button_leaves_the_popup(callbacks):
    where = button_popup(callbacks, buttonsKeepOpen=True)
    call("/test/click", where)
    call("/test/click", where)
    time.sleep(0.5)
    assert len(callbacks.seen) == 2 and "door" in settled()


def test_drag_that_starts_on_a_button_does_not_press_it(callbacks):
    call("/test/drag", {**button_popup(callbacks), "dx": -200, "dy": -100})
    time.sleep(0.5)
    assert callbacks.seen == [] and settled()["door"]["moved"]


def test_close_button_appears_under_the_pointer():
    notify("a")
    _, _, w, _ = settled()["a"]["frame"]
    call("/test/click", {"key": "a", "x": w - 16, "y": 16})
    assert "a" in settled()
    call("/test/hover", {"key": "a", "inside": "true"})
    time.sleep(0.2)
    call("/test/click", {"key": "a", "x": w - 16, "y": 16})
    assert "a" not in settled()


@pytest.mark.parametrize("name", ["none", "fade", "slide_left", "slide_right", "slide_top", "slide_bottom"])
def test_animations_end_at_rest(name):
    notify("plain", position=4)
    rest = settled()["plain"]["frame"][0:2]
    call("/cancel", {"all": "true"})
    notify("plain", position=4, animation=name)
    w = settled()["plain"]
    assert w["frame"][0:2] == rest and w["alpha"] == 1


def test_opacity_and_click_through():
    notify("a", opacity=0.5, touch=False)
    notify("b", touch=False, position=1, buttons=[{"id": "x", "label": "X"}])
    w = settled()
    assert w["a"]["alpha"] == pytest.approx(0.5, abs=0.01) and w["a"]["clickThrough"]
    assert not w["b"]["clickThrough"]


def test_size_setting_applies_to_popups_on_screen():
    notify("a", width=400)
    before = settled()["a"]["frame"][2]
    call("/test/size", {"factor": 1.5})
    time.sleep(0.2)
    assert settled()["a"]["frame"][2] == pytest.approx(before * 1.5, abs=2)


def test_popups_on_screen_never_leak_windows():
    for i in range(30):
        notify("same", title=str(i), bringToFront=i % 3 == 0)
    assert list(settled()) == ["same"] and len(state()["popups"]) == 1
