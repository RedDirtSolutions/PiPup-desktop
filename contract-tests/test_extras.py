"""Clock, countdown, sounds, speech, mute and the Escape key. Sounds run at zero volume."""
import json
import time

import pytest

from this_system import SYSTEM
from test_media import files, media, playing  # noqa: F401
from test_windows import call, clean, edges, notify, screen, settled, verify_cleanup, windows  # noqa: F401


def sounds():
    return json.loads(call("/test/sounds"))


def test_clock_counts_and_corrects():
    clock = lambda s, running=True: {"seconds": s, "running": running, "maxAhead": 3}
    # the first popup of all takes longest, above all without a graphics card, and this is about the clock
    notify("first")
    settled()
    notify("song", title="Song {clock}", clock=clock(59))
    assert windows()["song"]["clock"] == "0:59"
    time.sleep(1.2)
    assert windows()["song"]["clock"] == "1:00"
    time.sleep(3)
    assert windows()["song"]["clock"] == "1:02"  # no further than 3 s past the last report
    notify("song", title="Song {clock}", clock=clock(200, False))
    assert windows()["song"]["clock"] == "3:20"


def test_countdown_bar():
    notify("plain")
    notify("timed", position=1, showProgress=True)
    notify("forever", position=2, showProgress=True, duration=0)
    w = settled()
    assert w["timed"]["countdown"] and not w["forever"]["countdown"]
    assert edges(w["timed"])["h"] > edges(w["plain"])["h"]


def test_sound_and_speech_only_when_new():
    before = len(sounds()["log"])
    log = lambda: sounds()["log"][before:]
    notify("d", sound="default", tts="Someone is at the door", ttsLanguage="en-GB")
    assert log() == ["sound default", SYSTEM.speech("en-GB", "Someone is at the door")]
    notify("d", sound="default", tts="Someone is at the door", ttsLanguage="en-GB", message="update")
    assert len(log()) == 2
    notify("d", sound="default", tts="They left", message="update", ttsLanguage="nl")
    assert log()[2:] == [SYSTEM.speech("nl-NL", "They left")]
    time.sleep(0.3)
    assert sounds()["speaking"]
    call("/test/hover", {"key": "d", "inside": "true"})
    time.sleep(0.2)
    _, _, width, _ = settled()["d"]["frame"]
    call("/test/click", {"key": "d", "x": width - 16, "y": 16})
    time.sleep(0.2)
    assert log()[-1] == "stopped" and not sounds()["speaking"]


def test_mute_all_silences_everything(media):
    notify("v", media={"video": {"uri": f"{media.url}/clip.mp4", "width": 320, "muted": False}})
    assert playing("v")["muted"] is False
    call("/test/set", {"mute": "true"})
    time.sleep(0.2)
    before = len(sounds()["log"])
    assert windows()["v"]["media"]["muted"]
    notify("d", sound="default", tts="Quiet")
    assert len(sounds()["log"]) == before
    call("/test/set", {"mute": "false"})
    time.sleep(0.2)
    assert windows()["v"]["media"]["muted"] is False


def test_mute_button(media):
    notify("v", media={"video": {"uri": f"{media.url}/clip.mp4", "width": 320, "muted": True}})
    playing("v")
    call("/test/hover", {"key": "v", "inside": "true"})
    time.sleep(0.3)
    _, _, width, _ = settled()["v"]["frame"]
    call("/test/click", {"key": "v", "x": width - 42, "y": 16})
    assert windows()["v"]["media"]["muted"] is False


@pytest.mark.skipif(not SYSTEM.can_borrow_escape, reason="no app can borrow a key here")
def test_escape_closes_popups_and_gives_the_key_back():
    notify("a")
    assert not screen()["escape"], "Escape must stay untouched unless switched on"
    call("/test/set", {"escape": "true"})
    try:
        time.sleep(0.1)
        notify("b")
        notify("overlay", duration=0)
        notify("through", touch=False)
        assert screen()["escape"]
        call("/test/escape")
        assert set(settled()) == {"overlay", "through"}
        assert not screen()["escape"], "nothing left to close, so other apps get Escape again"
    finally:
        call("/test/set", {"escape": "false"})
