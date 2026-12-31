"""Runs the unmodified PiPup integration in a throwaway Home Assistant against the real app.

PIPUP_INTEGRATION  path to the integration's custom_components/pipup
PIPUP_APP          path to a Debug build of the app
"""
import json, os, pathlib, shutil, time, urllib.request, uuid

import pytest
import pytest_socket

from this_system import SYSTEM

ROOT = pathlib.Path(__file__).parent.parent
INTEGRATION = pathlib.Path(os.environ.get("PIPUP_INTEGRATION", ROOT / "reference/ha-pipup/custom_components/pipup"))
APP = pathlib.Path(os.environ.get("PIPUP_APP", SYSTEM.app))
PORT = int(os.environ.get("PIPUP_TEST_PORT", "17979"))


def state():
    with urllib.request.urlopen(f"http://127.0.0.1:{PORT}/state", timeout=5) as r:
        return json.load(r)


@pytest.fixture(scope="session", autouse=True)
def app():
    pytest_socket.enable_socket()  # the framework blocks sockets before this runs
    pytest_socket.socket_allow_hosts(["127.0.0.1"])
    suite = f"pipup-test-{uuid.uuid4()}"
    process = SYSTEM.start(APP, suite, PORT)
    try:
        for _ in range(100):
            try:
                state()
                break
            except OSError:
                time.sleep(0.1)
        else:
            pytest.fail("the app did not start")
        yield
    finally:
        SYSTEM.stop(process, suite, PORT)


@pytest.fixture
def hass_config_dir(tmp_path):
    shutil.copytree(INTEGRATION, tmp_path / "custom_components/pipup")
    return str(tmp_path)


@pytest.fixture(autouse=True)
def _setup(socket_enabled, enable_custom_integrations):
    """Real sockets, and custom integrations allowed."""


@pytest.fixture(name="mock_bluetooth_adapters")
def _no_bluetooth():
    """The framework's own mock patches functions newer Bluetooth libraries no longer have."""
