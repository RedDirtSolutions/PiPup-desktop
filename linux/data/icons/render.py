"""Makes the PNG icons from the two SVG files here: python3 render.py (needs PyGObject and librsvg's gdk-pixbuf loader)"""
import pathlib

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

here = pathlib.Path(__file__).parent
app = "au.com.reddirtsolutions.pipupdesktop"
for size in (16, 22, 24, 32, 48, 64, 128, 256, 512):
    (here / "png").mkdir(exist_ok=True)
    GdkPixbuf.Pixbuf.new_from_file_at_size(str(here / f"{app}.svg"), size, size).savev(str(here / f"png/{app}-{size}.png"), "png", [], [])
    if size in (22, 32, 48, 64):  # only the tray shows this one
        GdkPixbuf.Pixbuf.new_from_file_at_size(str(here / "paused.svg"), size, size).savev(str(here / f"png/paused-{size}.png"), "png", [], [])
