"""What the tests have to know about the Mac app and the Windows app; everything else is the same for both.

Home Assistant does not run on Windows itself, so there the tests run in WSL, in its mirrored network mode, and
start the app on the Windows side.
"""
import os
import pathlib
import subprocess
import sys
import urllib.request

ROOT = pathlib.Path(__file__).parent.parent


class Mac:
    app = ROOT / "macos/build/Build/Products/Debug/PiPup-desktop.app"
    encoder = "h264_videotoolbox"
    refuses = "this Mac|macOS"
    # an app everybody has: its id and its name
    app_id, app_name = "com.apple.Safari", "Safari"
    some_file = "file:///System/Applications/Calculator.app"

    @staticmethod
    def start(app, suite, port):
        subprocess.run(["defaults", "write", suite, "didSetUp", "-bool", "true"], check=True)
        return subprocess.Popen([app / "Contents/MacOS/PiPup-desktop"],
                                env={**os.environ, "PIPUP_TEST_SUITE": suite, "PIPUP_TEST_PORT": str(port)})

    @staticmethod
    def stop(process, suite, port):
        process.terminate()
        process.wait(5)
        subprocess.run(["defaults", "delete", suite], check=False)
        (pathlib.Path.home() / f"Library/Preferences/{suite}.plist").unlink(missing_ok=True)

    @staticmethod
    def is_on_top(window):
        return window["level"] == 25

    @staticmethod
    def speech(language, text):
        return f"speech {language} {text}"


class Windows:
    app = ROOT / "windows/App/bin/Debug/net10.0-windows10.0.26100.0/win-x64/PiPup-desktop.exe"
    encoder = "libx264"
    refuses = "this PC|Windows"
    app_id, app_name = "Notepad.000000", "Notepad"
    some_file = "file:///C:/Windows/System32/calc.exe"

    @staticmethod
    def start(app, suite, port):
        # WSLENV names what the Windows side gets to see
        return subprocess.Popen([app], env={**os.environ, "PIPUP_TEST_SUITE": suite, "PIPUP_TEST_PORT": str(port),
                                            "WSLENV": "PIPUP_TEST_SUITE:PIPUP_TEST_PORT"})

    @staticmethod
    def stop(process, suite, port):
        # ending the process here would leave the one on the Windows side; this also deletes its settings
        urllib.request.urlopen(f"http://127.0.0.1:{port}/test/quit", data=b"", timeout=5).read()
        process.wait(10)

    @staticmethod
    def is_on_top(window):
        return window["topmost"]

    @staticmethod
    def speech(language, text):
        """Which languages Windows speaks depends on what is installed."""
        class Spoken(str):
            __hash__ = None

            def __eq__(self, other):
                return other.startswith("speech ") and other.endswith(" " + text)
        return Spoken(text)


SYSTEM = Mac if sys.platform == "darwin" else Windows
