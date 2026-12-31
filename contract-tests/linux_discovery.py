"""Run by test_linux.py on a network of its own: is the app found there, as Home Assistant would, and does it find Home Assistant?"""
import os
import shutil
import socket
import sys

from zeroconf import IPVersion, ServiceBrowser, ServiceInfo, ServiceStateChange, Zeroconf

from test_linux import Copy, wait_for

HERE, KIND, OTHER = "192.0.2.10", "_pipup._tcp.local.", "PiPup-desktop study pc"
network = Zeroconf(interfaces=[HERE])
found = {}
app = None


def changed(zeroconf, service_type, name, state_change):
    if state_change is ServiceStateChange.Removed:
        found.pop(name.removesuffix("." + KIND), None)
    elif info := zeroconf.get_service_info(service_type, name):
        found[name.removesuffix("." + KIND)] = info


def offer(kind, name, port, **texts):
    network.register_service(ServiceInfo(kind, f"{name}.{kind}", addresses=[socket.inet_aton(HERE)], port=port, properties=texts))


try:
    # another PC has the same name already
    offer(KIND, OTHER, 1)
    offer("_home-assistant._tcp.local.", "Home", 8123, internal_url=f"http://{HERE}:8123", base_url="")
    ServiceBrowser(network, KIND, handlers=[changed])
    app = Copy(f"pipup-test-discovery-{sys.argv[1]}-{os.getpid()}", 18999, deviceName="study.pc", deviceId="an-id")
    mine = wait_for(lambda: next((n for n, i in found.items() if i.port == 18999), None), 12)
    info = found[mine]
    assert mine.startswith(OTHER) and mine != OTHER, mine
    assert info.parsed_addresses(IPVersion.V4Only) == [HERE], info
    assert (info.server == "pipup-test.local.") == (sys.argv[1] == "avahi"), info.server
    texts = {key.decode(): value.decode() for key, value in info.properties.items()}
    assert texts["id"] == "an-id" and texts["name"] == "study.pc" and texts["version"], texts

    app.again()
    wait_for(lambda: app.has_button("Open Home Assistant"), 10)
    app.again("--quit")
    app.process.wait(5)
    wait_for(lambda: not any(i.port == 18999 for i in found.values()), 5)
finally:
    network.close()  # its threads would keep this running
    if app and app.process.poll() is None:
        app.process.kill()
        shutil.rmtree(app.folder)
