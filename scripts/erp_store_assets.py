"""Store images each ERP addon must ship, and the check that they are real pictures.

The addon packagers call `require_store_assets` before writing an archive, so a missing file or a
solid-color placeholder stops the build. Standard library only.
"""

from __future__ import annotations

import struct
import zlib
from functools import lru_cache
from pathlib import Path
from typing import NamedTuple

MAX_PNG_BYTES = 8 * 1024 * 1024
MAX_IMAGE_SIDE = 4096
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
ICON_SIZE = (512, 512)
BANNER_SIZE = (1120, 560)
SCREENSHOT_WIDTH = 1280
MIN_SCREENSHOT_HEIGHT = 720
# A flat fill repeats the same few scanlines; a logo or a captured page does not.
MIN_DISTINCT_SCANLINES = 64
_CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}


class StoreAssets(NamedTuple):
    """Paths relative to the addon root, screenshots in listing order."""

    icon: str
    banner: str
    screenshots: tuple[str, ...]


STORE_ASSETS: dict[str, StoreAssets] = {
    "odoo_zetik_print": StoreAssets(
        "static/description/icon.png",
        "static/description/banner.png",
        (
            "static/description/label_mapper_screenshot.png",
            "static/description/pallet_chatter.png",
            "static/description/print_jobs.png",
            "static/description/edge_node.png",
        ),
    ),
    "odoo_zetik_print_delivery": StoreAssets(
        "static/description/icon.png",
        "static/description/banner.png",
        (
            "static/description/delivery_rule_screenshot.png",
            "static/description/delivery_order.png",
        ),
    ),
    "odoo_zetik_print_mrp": StoreAssets(
        "static/description/icon.png",
        "static/description/banner.png",
        (
            "static/description/weigh_and_label_screenshot.png",
            "static/description/work_center.png",
        ),
    ),
    "odoo_zetik_print_barcode": StoreAssets(
        "static/description/icon.png",
        "static/description/banner.png",
        ("static/description/edge_cockpit_screenshot.png",),
    ),
    "erpnext_zetik_print": StoreAssets(
        "erpnext_zetik_print/public/images/icon.png",
        "erpnext_zetik_print/public/images/banner.png",
        (
            "erpnext_zetik_print/public/images/screenshots/settings.png",
            "erpnext_zetik_print/public/images/screenshots/print_label.png",
            "erpnext_zetik_print/public/images/screenshots/delivery_note.png",
        ),
    ),
    "dolibarr_zetik_print": StoreAssets(
        "img/icon.png",
        "img/banner.png",
        (
            "img/screenshots/pairing.png",
            "img/screenshots/connection_test.png",
            "img/screenshots/print_label.png",
        ),
    ),
}

_ODOO_COMMUNITY_MODULES = ("odoo_zetik_print", "odoo_zetik_print_delivery", "odoo_zetik_print_mrp")
# Which modules exist for which Odoo version. The packager, the mirrors, the release checks and the tests
# all read this list. To release without a version, remove its line. Barcode stops at 19.0.
ODOO_MODULES_BY_MAJOR = {
    16: (*_ODOO_COMMUNITY_MODULES, "odoo_zetik_print_barcode"),
    17: (*_ODOO_COMMUNITY_MODULES, "odoo_zetik_print_barcode"),
    18: (*_ODOO_COMMUNITY_MODULES, "odoo_zetik_print_barcode"),
    19: (*_ODOO_COMMUNITY_MODULES, "odoo_zetik_print_barcode"),
    20: _ODOO_COMMUNITY_MODULES,
}


class PngImage(NamedTuple):
    width: int
    height: int
    scanlines: tuple[bytes, ...]
    """Filter byte plus filtered samples, one entry per row."""


def _read_bounded(path: Path) -> bytes:
    if not path.is_file():
        raise FileNotFoundError(f"store image not found: {path}")
    with path.open("rb") as fh:
        raw = fh.read(MAX_PNG_BYTES + 1)
    if len(raw) > MAX_PNG_BYTES:
        raise ValueError(f"store image exceeds {MAX_PNG_BYTES} bytes: {path}")
    return raw


@lru_cache(maxsize=64)
def parse_png(raw: bytes) -> PngImage:
    if not raw.startswith(PNG_SIGNATURE):
        raise ValueError("not a PNG file")
    chunks: list[tuple[bytes, bytes]] = []
    offset = len(PNG_SIGNATURE)
    while offset < len(raw):
        if offset + 12 > len(raw):
            raise ValueError("truncated PNG")
        (length,) = struct.unpack_from(">I", raw, offset)
        end = offset + 12 + length
        if end > len(raw):
            raise ValueError("truncated PNG")
        kind, data = raw[offset + 4 : offset + 8], raw[offset + 8 : end - 4]
        if zlib.crc32(kind + data) != struct.unpack_from(">I", raw, end - 4)[0]:
            raise ValueError(f"bad checksum in PNG chunk {kind!r}")
        chunks.append((kind, data))
        offset = end
    if not chunks or chunks[0][0] != b"IHDR" or len(chunks[0][1]) != 13 or chunks[-1][0] != b"IEND":
        raise ValueError("incomplete PNG")

    width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", chunks[0][1])
    if not (0 < width <= MAX_IMAGE_SIDE and 0 < height <= MAX_IMAGE_SIDE):
        raise ValueError(f"unsupported PNG size {width}x{height}")
    if depth != 8 or color not in _CHANNELS or interlace:
        raise ValueError("store images must be 8-bit, non-interlaced PNG")
    stride = 1 + width * _CHANNELS[color]
    inflater = zlib.decompressobj()
    try:
        data = inflater.decompress(b"".join(d for k, d in chunks if k == b"IDAT"), stride * height + 1)
    except zlib.error as exc:
        raise ValueError(f"corrupt PNG image data: {exc}") from exc
    if len(data) != stride * height:
        raise ValueError("PNG image data does not match its declared size")
    return PngImage(width, height, tuple(data[i : i + stride] for i in range(0, len(data), stride)))


def load_picture(path: Path) -> PngImage:
    """Parse a PNG and reject anything too uniform to be a logo or a captured page."""
    try:
        image = parse_png(_read_bounded(path))
    except ValueError as exc:
        raise ValueError(f"{path}: {exc}") from exc
    if len(set(image.scanlines)) < MIN_DISTINCT_SCANLINES:
        raise ValueError(f"{path}: looks like a solid-color placeholder, not a real image")
    return image


def require_store_assets(addon_name: str, addon_dir: Path) -> StoreAssets:
    """Return the addon's store images, raising if one is missing, broken, or a placeholder."""
    assets = STORE_ASSETS[addon_name]
    for rel, expected in ((assets.icon, ICON_SIZE), (assets.banner, BANNER_SIZE)):
        image = load_picture(addon_dir / rel)
        if (image.width, image.height) != expected:
            raise ValueError(
                f"{addon_dir / rel}: expected {expected[0]}x{expected[1]}, "
                f"got {image.width}x{image.height}"
            )
    for rel in assets.screenshots:
        image = load_picture(addon_dir / rel)
        if image.width != SCREENSHOT_WIDTH or image.height < MIN_SCREENSHOT_HEIGHT:
            raise ValueError(
                f"{addon_dir / rel}: captures are {SCREENSHOT_WIDTH} px wide and at least "
                f"{MIN_SCREENSHOT_HEIGHT} px high, got {image.width}x{image.height}"
            )
    return assets
