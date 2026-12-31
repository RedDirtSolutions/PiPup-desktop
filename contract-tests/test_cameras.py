"""WebRTC cameras, against the pretend one that comes with the Linux app: cargo build --example whep_camera"""
import os
import pathlib
import subprocess
import time
import urllib.request

import pytest

from conftest import APP, PORT
from test_media import playing
from test_windows import call, clean, notify, settled, verify_cleanup, windows  # noqa: F401

CAMERA = pathlib.Path(os.environ.get("PIPUP_WHEP_CAMERA", APP.parent / "examples/whep_camera"))
pytestmark = pytest.mark.skipif(not CAMERA.exists(), reason="needs the pretend camera")
URL = f"http://127.0.0.1:{PORT + 1000}"


def ask(what):
    return urllib.request.urlopen(f"{URL}/{what}", timeout=5).read().decode()


@pytest.fixture(autouse=True)
def camera():
    process = subprocess.Popen([CAMERA, str(PORT + 1000)])
    for _ in range(50):
        try:
            ask("count")
            break
        except OSError:
            time.sleep(0.1)
    yield
    process.kill()
    process.wait()


def problem():
    return windows()["cam"]["media"]["problem"]


def test_plays():
    notify("cam", media={"whep": {"uri": f"{URL}/front", "width": 400, "height": 225}})
    m = playing("cam")
    assert (m["width"], m["height"]) == (640, 360) and m["muted"]


def test_a_wall_of_cameras():
    notify("cam", media={"grid": {"items": [{"uri": f"{URL}/{i}", "label": f"Camera {i}"} for i in range(4)], "width": 640, "height": 360}})
    playing("cam")
    time.sleep(1.5)
    assert ask("count") == "4" and problem() == ""


def test_comes_back_after_the_camera_dropped_out():
    notify("cam", media={"whep": {"uri": f"{URL}/front", "width": 400, "height": 225}})
    playing("cam")
    ask("drop")
    end = time.time() + 14
    while ask("count") == "1" and time.time() < end:
        time.sleep(0.2)
    time.sleep(1.5)
    assert ask("count") == "2" and problem() == ""


def test_sound_is_asked_for_when_someone_wants_to_hear_it():
    notify("cam", media={"whep": {"uri": f"{URL}/front", "width": 400, "height": 225}})
    playing("cam")
    call("/test/hover", {"key": "cam", "inside": "true"})
    time.sleep(0.2)
    _, _, width, _ = settled()["cam"]["frame"]
    call("/test/click", {"key": "cam", "x": width - 42, "y": 16})
    time.sleep(1.5)
    assert windows()["cam"]["media"]["muted"] is False and problem() == "" and ask("count") == "2"


def test_says_when_there_is_no_camera():
    notify("cam", media={"whep": {"uri": "http://127.0.0.1:1/", "width": 400, "height": 225}})
    time.sleep(0.8)
    assert problem()
