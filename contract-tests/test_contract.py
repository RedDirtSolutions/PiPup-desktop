import io
import asyncio
import urllib.request
from ipaddress import ip_address

import pytest
from PIL import Image
from homeassistant import config_entries
from homeassistant.helpers import entity_registry as er
from homeassistant.helpers.service_info.zeroconf import ZeroconfServiceInfo
from homeassistant.setup import async_setup_component
from pytest_homeassistant_custom_component.common import async_capture_events

from conftest import PORT, state
from this_system import SYSTEM


async def read_state(hass):
    return await hass.async_add_executor_job(state)


async def wait_for(check, timeout=5):
    async with asyncio.timeout(timeout):
        while not check():
            await asyncio.sleep(0.02)


@pytest.fixture
async def desktop(hass, hass_client_no_auth):
    """The computer, added the way a user does it: discovered, then confirmed."""
    # everything that adds web routes has to be there before the web server starts
    for component in ("http", "webhook", "media_player", "camera"):
        assert await async_setup_component(hass, component, {})
    client = await hass_client_no_auth()
    await hass.config.async_update(internal_url=f"http://127.0.0.1:{client.server.port}")
    s = await read_state(hass)
    found = ZeroconfServiceInfo(
        ip_address=ip_address("127.0.0.1"), ip_addresses=[ip_address("127.0.0.1")], port=PORT, hostname="desktop.local.",
        type="_pipup._tcp.local.", name=f"PiPup {s['name']}._pipup._tcp.local.",
        properties={"id": s["id"], "name": s["name"], "version": s["version"]},
    )
    form = await hass.config_entries.flow.async_init("pipup", context={"source": config_entries.SOURCE_ZEROCONF}, data=found)
    assert form["step_id"] == "zeroconf_confirm", form
    done = await hass.config_entries.flow.async_configure(form["flow_id"], {})
    assert done["type"] == "create_entry", done
    entry = done["result"]
    hass.config_entries.async_update_entry(entry, options={**entry.options, "update_source": "off"})
    await hass.config_entries.async_reload(entry.entry_id)
    await hass.async_block_till_done()
    assert entry.state is config_entries.ConfigEntryState.LOADED
    yield entry
    await hass.services.async_call("pipup", "dismiss", {"all": True, **target(hass)}, blocking=True)
    assert await hass.config_entries.async_remove(entry.entry_id)
    await hass.async_block_till_done()


def entity(hass, domain, key):
    entry = hass.config_entries.async_entries("pipup")[0]
    return er.async_get(hass).async_get_entity_id(domain, "pipup", f"{entry.unique_id}_{key}")


def target(hass):
    return {"entity_id": entity(hass, "binary_sensor", "popup")}


async def show(hass, **data):
    await hass.services.async_call("pipup", "show", {**data, **target(hass)}, blocking=True)


async def test_adds_with_only_the_entities_a_desktop_can_back(hass, desktop):
    s = await read_state(hass)
    assert desktop.unique_id == s["id"]
    assert s["push"]["webhook"] is True
    keys = {e.unique_id.removeprefix(f"{desktop.unique_id}_") for e in er.async_entries_for_config_entry(er.async_get(hass), desktop.entry_id)}
    print(sorted(keys))
    assert {"popup", "connectivity", "screen", "current_popup", "popups_on_screen"} <= keys
    assert not keys & {"screen_power", "media_player", "permissions"}
    assert not hass.states.async_entity_ids("media_player") and not hass.states.async_entity_ids("update")
    assert hass.states.get(entity(hass, "binary_sensor", "connectivity")).state == "on"


async def test_show_and_dismiss_are_pushed(hass, desktop):
    events = async_capture_events(hass, "pipup_event")
    await show(hass, title="Hello", message="From the integration", popup_id="hi", duration=20)
    await wait_for(lambda: hass.states.get(target(hass)["entity_id"]).state == "on")
    assert hass.states.get(entity(hass, "sensor", "current_popup")).state == "hi"
    await hass.services.async_call("pipup", "dismiss", {"popup_id": "hi", **target(hass)}, blocking=True)
    await wait_for(lambda: hass.states.get(target(hass)["entity_id"]).state == "off")
    assert [(e.data["event"], e.data["reason"]) for e in events] == [("popup_shown", None), ("popup_removed", "cancelled")]


async def test_popup_expires(hass, desktop):
    events = async_capture_events(hass, "pipup_event")
    await show(hass, title="Short", popup_id="short", duration=1)
    await wait_for(lambda: any(e.data["reason"] == "expired" for e in events))


FIELDS = [
    *({"position": p} for p in ("top_right", "top_left", "bottom_right", "bottom_left", "center", "top_center",
                                "bottom_center", "center_left", "center_right")),
    *({"urgency": u} for u in ("info", "warning", "critical")),
    *({"animation": a} for a in ("none", "fade", "slide_left", "slide_right", "slide_top", "slide_bottom")),
    *({"stack": s} for s in ("none", "vertical", "horizontal")),
    {"touch": False}, {"padding": 0}, {"opacity": 0.5}, {"bring_to_front": True}, {"popup_width": 400}, {"fullscreen": True},
    {"border_color": "#00E5FF", "border_width": 3, "corner_radius": 12}, {"background_color": "#CC000000"},
    {"title_color": "#0066cc", "title_size": 20, "message_color": "#ffffff", "message_size": 14},
    {"show_progress": True}, {"clock": {"seconds": 3654, "running": True, "max_ahead": 10}, "message": "{clock}"},
    {"sound": "default", "sound_volume": 0}, {"tts": " ", "tts_language": "en-AU"}, {"dismiss_screensaver": False},
    {"icon": "http://127.0.0.1:1/i.png", "icon_position": "right", "icon_width": 64},
    {"buttons": [{"id": "a", "label": "A"}, {"id": "b", "label": "B", "keep_open": True}], "buttons_inline": True,
     "buttons_keep_open": True, "button_size": 12, "button_color": "#40FFFFFF", "button_focus_color": "#66FFFFFF",
     "button_text_color": "#FFFFFF", "button_border_color": "#4DFFFFFF", "button_corner_radius": 8},
    {"image_url": "http://127.0.0.1:1/i.png", "media_width": 320, "media_full_bleed": True},
    {"video_url": "rtsp://127.0.0.1:1/x", "buffer_ms": 200, "software_decoder": True, "media_height": 200},
    {"web_url": "http://127.0.0.1:1/", "transparent": True, "media_width": 320, "media_height": 200},
    {"whep_url": "http://127.0.0.1:1/w", "poster_url": "http://127.0.0.1:1/p.jpg", "poster_mode": "stretch",
     "live_badge": True, "live_badge_color": "#FFA500", "live_badge_position": "top_left", "muted": True},
    {"grid": [{"whep_url": "http://127.0.0.1:1/a", "label": "A"}, {"whep_url": "http://127.0.0.1:1/b"}],
     "grid_columns": 2, "grid_labels": False, "grid_fullscreen": True},
]


async def test_every_show_field_is_accepted(hass, desktop):
    for i, fields in enumerate(FIELDS):
        await show(hass, **{"title": "Field test", "popup_id": f"f{i}", "duration": 5, **fields})
        s = await read_state(hass)
        assert s["lastPopup"]["id"] == f"f{i}" and s["popups"][-1]["id"] == f"f{i}", fields
        media = next((k for k in ("image", "video", "web", "whep", "grid") if k in fields or f"{k}_url" in fields), None)
        assert (s["popups"][-1]["media"]) == media, fields
        await hass.services.async_call("pipup", "dismiss", {"popup_id": f"f{i}", **target(hass)}, blocking=True)


async def test_every_schema_field_is_covered(hass, desktop):
    """Fails when an integration update adds a field nobody looked at."""
    from custom_components.pipup.services import SHOW_SCHEMA
    known = {str(k) for k in SHOW_SCHEMA.schema}
    tested = {k for f in FIELDS for k in f} | {"title", "message", "duration", "popup_id"}
    camera_only = {"camera_entity", "camera_mode"}
    assert known - tested - camera_only == set()


async def test_snapshot_upload(hass, desktop):
    client = hass.config_entries.async_entries("pipup")[0].runtime_data.client
    buffer = io.BytesIO()
    Image.new("RGB", (64, 48), "navy").save(buffer, "JPEG")
    jpeg = buffer.getvalue()
    from custom_components.pipup.api import PiPupError
    with pytest.raises(PiPupError, match="could not decode"):
        await client.notify_image({"title": "Snapshot"}, jpeg[:22])
    await client.notify_image({"title": "Snapshot", "duration": "5", "position": "2", "id": "snap",
                               "dismissScreensaver": "True", "imageWidth": "320"}, jpeg)
    s = await read_state(hass)
    assert s["popups"][-1] | {"elapsed": 0} == {"id": "snap", "duration": 5, "indefinite": False, "elapsed": 0,
                                                "position": "BottomRight", "media": "bitmap"}


async def test_control_is_refused_until_allowed(hass, desktop):
    client = desktop.runtime_data.client
    from custom_components.pipup.api import PiPupError
    for call in (client.launch(SYSTEM.app_id), client.power("off"), client.key("play"), client.volume(level=5),
                 client.apps(), client.media(), client.fix_permission()):
        with pytest.raises(PiPupError, match=SYSTEM.refuses):
            await call
    assert hass.states.async_entity_ids("media_player") == []


async def test_allowed_control_appears_and_works(hass, desktop):
    """Volume is set to what it already is, so running this changes nothing."""
    def allow(on):
        urllib.request.urlopen(f"http://127.0.0.1:{PORT}/test/set?control={on}", data=b"").read()

    await hass.async_add_executor_job(allow, "true")
    try:
        assert await hass.config_entries.async_reload(desktop.entry_id)
        await hass.async_block_till_done()
        [player] = hass.states.async_entity_ids("media_player")
        s = hass.states.get(player)
        assert s.state == "on" and SYSTEM.app_name in s.attributes["source_list"]
        level = s.attributes["volume_level"]
        call = lambda name, **data: hass.services.async_call("media_player", name, {"entity_id": player, **data}, blocking=True)
        await call("volume_set", volume_level=level)
        await call("volume_mute", is_volume_muted=s.attributes["is_volume_muted"])
        assert hass.states.get(player).attributes["volume_level"] == level
        assert any("screen" in e for e in hass.states.async_entity_ids("switch")) == SYSTEM.has_display_power
        if SYSTEM.has_display_power:
            await call("turn_on")
        with pytest.raises(Exception, match="not installed"):
            await desktop.runtime_data.client.launch("no.such.app")
        with pytest.raises(Exception, match="files cannot"):
            await desktop.runtime_data.client.launch(uri=SYSTEM.some_file)
    finally:
        await hass.async_add_executor_job(allow, "false")
        await hass.config_entries.async_reload(desktop.entry_id)


async def test_bad_popup_is_an_error_in_home_assistant(hass, desktop):
    from custom_components.pipup.api import PiPupError
    with pytest.raises(PiPupError, match="400"):
        await desktop.runtime_data.client.notify({"position": 42})


async def test_removing_the_device_unpairs_the_desktop(hass, desktop):
    pass  # the fixture removes it


async def test_unpaired_after_removal(hass):
    assert (await read_state(hass))["push"]["webhook"] is False
