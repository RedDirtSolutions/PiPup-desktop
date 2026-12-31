"""What only the Linux app has: its command line, the tray over D-Bus, set-up, and announcing itself with and without Avahi."""
import contextlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

import pytest

from conftest import APP, PORT

pytestmark = pytest.mark.skipif("PIPUP_PRIVATE_DESKTOP" not in os.environ, reason="needs linux-desktop.sh")
HERE = pathlib.Path(__file__).parent


class Copy:
    """A running app with settings of its own."""

    def __init__(self, suite, port=PORT + 2000, **settings):
        self.folder = pathlib.Path(tempfile.gettempdir()) / suite
        self.folder.mkdir()
        (self.folder / "settings.json").write_text(json.dumps({"deviceName": "study", **settings}))
        self.environment = os.environ | {"PIPUP_TEST_SUITE": suite, "PIPUP_TEST_PORT": str(port)}
        self.url = f"http://127.0.0.1:{port}"
        self.process = subprocess.Popen([APP, "--background"], env=self.environment)
        wait_for(self.answers)

    def answers(self):
        try:
            return self.ask("/state")
        except OSError:
            return None

    def ask(self, path, body=None):
        headers = {"Content-Type": "application/json"}
        data = None if body is None else json.dumps(body).encode()
        with urllib.request.urlopen(urllib.request.Request(self.url + path, data, headers), timeout=5) as reply:
            text = reply.read().decode()
        return json.loads(text) if text.startswith("{") else text

    def again(self, *arguments):
        """Opens the app once more, as someone would from the menu."""
        return subprocess.run([APP, *arguments], env=self.environment, timeout=10).returncode

    def has_button(self, label, press=False):
        try:
            return self.ask(f"/test/button?label={urllib.parse.quote(label)}&press={str(press).lower()}", {}) == "ok"
        except urllib.error.HTTPError:
            return False

    def settings(self):
        return json.loads((self.folder / "settings.json").read_text())


def wait_for(what, seconds=8):
    end = time.time() + seconds
    while time.time() < end:
        if answer := what():
            return answer
        time.sleep(0.05)
    pytest.fail("it did not happen")


@pytest.fixture
def copy(request):
    made = Copy(f"pipup-test-linux-{os.getpid()}", **getattr(request, "param", {"didSetUp": True}))
    yield made
    if made.process.poll() is None:
        made.again("--quit")
    assert made.process.wait(10) == 0 and not made.folder.exists()


def titles():
    """Of the app's ordinary windows, asked of the compositor."""
    tree = subprocess.run(["swaymsg", "-rt", "get_tree"], capture_output=True, check=True).stdout.decode()
    return re.findall(r'"name": "([^"]*PiPup-desktop[^"]*)"', tree)


def bus(to, path, method, *arguments):
    call = ["gdbus", "call", "--session", "-d", to, "-o", path, "-m", method, "--", *arguments]
    return subprocess.run(call, capture_output=True, check=True, text=True).stdout


class Tray:
    def __init__(self, process):
        listed = lambda: re.search(rf"org\.kde\.StatusNotifierItem-{process.pid}-\d+", bus("org.freedesktop.DBus", "/", "org.freedesktop.DBus.ListNames"))
        self.name = wait_for(listed).group()

    def lines(self):
        layout = bus(self.name, "/MenuBar", "com.canonical.dbusmenu.GetLayout", "0", "-1", "['label']")
        return {label: number for number, label in re.findall(r"\((\d+), \{'label': <'([^']*)'>", layout)}

    def choose(self, label):
        bus(self.name, "/MenuBar", "com.canonical.dbusmenu.Event", self.lines()[label], "clicked", "<''>", "0")


def test_opening_it_again_shows_the_settings(copy):
    assert titles() == []
    assert copy.again() == 0
    wait_for(lambda: titles() == ["PiPup-desktop settings"])
    assert copy.again() == 0
    time.sleep(0.5)
    assert titles() == ["PiPup-desktop settings"] and copy.process.poll() is None


@pytest.mark.parametrize("copy", [{}], indirect=True)
def test_set_up_comes_first(copy):
    entry = pathlib.Path(os.environ["XDG_CONFIG_HOME"]) / "autostart/au.com.reddirtsolutions.pipupdesktop.desktop"
    copy.again()
    wait_for(lambda: titles() == ["Set up PiPup-desktop"])
    assert not entry.exists() and not copy.settings()["didSetUp"]
    assert copy.has_button("Done", press=True)
    wait_for(lambda: copy.settings()["didSetUp"] and titles() == [])
    assert f'Exec="{APP}" --background' in entry.read_text()
    entry.unlink()
    copy.again()
    wait_for(lambda: titles() == ["PiPup-desktop settings"])


def test_a_shortcut_can_close_popups(copy):
    copy.ask("/notify", {"id": "a", "title": "a", "duration": 60})
    assert copy.again("--dismiss") == 0
    wait_for(lambda: copy.ask("/state")["popups"] == [])


def test_asking_nobody_to_leave_starts_nothing():
    alone = os.environ | {"PIPUP_TEST_SUITE": f"pipup-test-nobody-{os.getpid()}", "PIPUP_TEST_PORT": str(PORT + 2000)}
    for argument in ("--quit", "--dismiss"):
        assert subprocess.run([APP, argument], env=alone, timeout=5).returncode == 0
    assert not (pathlib.Path(tempfile.gettempdir()) / f"pipup-test-nobody-{os.getpid()}").exists()


def test_the_tray_menu(copy):
    tray = Tray(copy.process)
    assert "Waiting for Home Assistant" in tray.lines()
    copy.ask("/notify", {"title": "Front_door", "duration": 60})
    wait_for(lambda: "Front__door" in tray.lines())
    tray.choose("Dismiss all popups")
    wait_for(lambda: copy.ask("/state")["popups"] == [])
    tray.choose("For 1 hour")
    [resume] = wait_for(lambda: [line for line in tray.lines() if line.startswith("Resume popups (paused until ")])
    copy.ask("/notify", {"title": "unseen", "duration": 60})
    assert copy.ask("/test/windows", {})["windows"] == []
    # the menu still shows an earlier one, and popups stay paused
    tray.choose("Front__door")
    wait_for(lambda: copy.ask("/test/windows", {})["windows"])
    assert resume in tray.lines()
    tray.choose(resume)
    wait_for(lambda: "Pause popups" in tray.lines())
    tray.choose("Settings…")
    wait_for(lambda: titles() == ["PiPup-desktop settings"])
    with contextlib.suppress(subprocess.CalledProcessError):  # it may be gone before it answers
        tray.choose("Quit PiPup-desktop")
    assert copy.process.wait(5) == 0


@pytest.mark.parametrize("way", ["own", "avahi"])
def test_announces_itself(way):
    if way == "avahi" and not any(os.access(f"{folder}/avahi-daemon", os.X_OK) for folder in ("/usr/sbin", "/usr/bin")):
        pytest.skip("needs avahi-daemon")
    # a real Home Assistant must not see it, so it gets a network of its own
    done = subprocess.run([HERE / "linux-network.sh", way, sys.executable, HERE / "linux_discovery.py", way],
                          capture_output=True, text=True, timeout=60, env=os.environ | {"PIPUP_TEST_ANNOUNCE": "1"})
    assert done.returncode == 0, done.stdout + done.stderr
