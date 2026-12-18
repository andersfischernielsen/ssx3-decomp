# /// script
# requires-python = ">=3.11"
# dependencies = ["resvg-py>=0.2", "pillow>=11"]
# ///
"""Renders the launcher's icon files from icon.svg, each size drawn from the vector.

    uv run tools/launcher/icon/render.py

AppIcon.icns goes into the macOS app, icon.ico into the Windows executable (build.rs) and
icon.png is what the Linux desktop entry shows.
"""

import io
from pathlib import Path

import resvg_py
from PIL import Image

HERE = Path(__file__).resolve().parent
SVG = HERE / "icon.svg"


def render(size: int) -> Image.Image:
    png = bytes(resvg_py.svg_to_bytes(svg_path=str(SVG), width=size, height=size))
    return Image.open(io.BytesIO(png)).convert("RGBA")


def main() -> None:
    icns = [render(n) for n in (1024, 512, 256, 128, 64, 32, 16)]
    icns[0].save(HERE / "AppIcon.icns", format="ICNS", append_images=icns[1:])
    ico = [render(n) for n in (256, 128, 64, 48, 32, 24, 16)]
    ico[0].save(
        HERE / "icon.ico",
        format="ICO",
        sizes=[im.size for im in ico],
        append_images=ico[1:],
    )
    render(256).save(HERE / "icon.png", optimize=True)


if __name__ == "__main__":
    main()
