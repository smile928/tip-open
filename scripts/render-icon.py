"""The Tip icon is a cropped raster, not a drawing.

``src-tauri/icons/icon-source.png`` is the masked squircle taken from the
design sheet. ``icon.png`` is that image upscaled to 1024. Regenerating the
Tauri set from the SVG used to overwrite those pixels; this script no longer
does that.
"""

import sys


def main() -> None:
    print("icon-source.png is the icon master; the SVG rasterizer has been removed.")
    sys.exit(0)


if __name__ == "__main__":
    main()
