"""RTSP, against a pretend camera; with PIPUP_LIVE_RTSP also against a real one."""
import os
import time

import pytest
import pytest_socket

from rtsp_camera import Camera
from test_media import playing
from test_windows import call, clean, edges, notify, settled, verify_cleanup, windows  # noqa: F401


@pytest.fixture
def camera(request, tmp_path_factory):
    pytest_socket.enable_socket()
    made = []

    def make(**options):
        made.append(Camera(tmp_path_factory.getbasetemp(), **options))
        return made[-1]

    yield make
    for c in made:
        c.close()


def show(url, **options):
    notify("cam", media={"video": {"uri": url, "width": 400, "muted": True, **options}})


def test_plays_and_closes_the_connection(camera):
    c = camera()
    show(c.url)
    m = playing("cam")
    assert (m["width"], m["height"]) == (640, 480)
    e = edges(settled()["cam"])
    assert e["h"] > e["w"] * 0.7
    call("/cancel", {"id": "cam"})
    end = time.time() + 2
    while c.open and time.time() < end:
        time.sleep(0.05)
    assert c.open == 0, "the camera is still being read after the popup closed"


def test_login(camera):
    c = camera(login="admin:p%40ss")
    c.login = "admin:p@ss"
    show(c.url)
    playing("cam")


def test_a_refused_login_is_not_tried_again(camera):
    c = camera(login="admin:right")
    show(c.url.replace("right", "wrong"))
    time.sleep(4)
    assert "login" in windows()["cam"]["media"]["problem"]
    assert c.connections == 1 and c.logins == 1


def test_comes_back_after_the_camera_dropped_out(camera):
    c = camera()
    show(c.url)
    playing("cam")
    c.drop = True
    time.sleep(0.6)
    assert windows()["cam"]["media"]["problem"]
    c.drop = False
    end = time.time() + 6
    while windows()["cam"]["media"]["problem"] and time.time() < end:
        time.sleep(0.1)
    assert windows()["cam"]["media"]["problem"] == "" and c.connections >= 2


def test_sound_can_be_switched_on(camera):
    c = camera()
    show(c.url)
    playing("cam")
    call("/test/hover", {"key": "cam", "inside": "true"})
    time.sleep(0.3)
    _, _, width, _ = settled()["cam"]["frame"]
    call("/test/click", {"key": "cam", "x": width - 42, "y": 16})
    time.sleep(1)
    m = windows()["cam"]["media"]
    assert m["muted"] is False and m["problem"] == "" and c.connections == 1


def test_popups_can_close_while_connecting():
    for _ in range(5):
        show("rtsp://10.255.255.1/none")
        time.sleep(0.05)
        call("/cancel", {"id": "cam"})
    assert windows() == {}


LIVE = os.environ.get("PIPUP_LIVE_RTSP")


@pytest.mark.skipif(not LIVE, reason="needs PIPUP_LIVE_RTSP")
def test_live_cameras():
    urls = LIVE.split(",")
    for i, url in enumerate(urls):
        notify(f"live{i}", position=2, stack="horizontal", media={"video": {"uri": url, "width": 270, "muted": True}})
    for i in range(len(urls)):
        assert playing(f"live{i}")["width"] > 0
