#!/usr/bin/env python3
"""Offline processor for the 12 hand-painted Plant/Hex Draft UI assets.

Reads source PNGs strictly read-only from --source-dir (default $PVZ_ART_SOURCE_DIR or D:\\AI\\PVZ),
trims outer transparent padding while preserving a 2px anti-aliasing feather margin,
exports 2x physical-resolution RGBA8 PNGs into assets/ui/ (and a 64x64 POT
luminance-to-alpha fx_star_sparkle.png), and prints measured normalized sub-region
anchors for C++ layout alignment.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
from PIL import Image


ASSET_SPECS = [
    # (filename, target_2x_width, keep_exact_aspect, fallback_2x_height)
    ("draft_panel_frame.png", 1320, True, 948),
    ("plant_card_bg.png", 388, True, 548),
    ("hex_card_silver.png", 396, True, 610),
    ("hex_card_gold.png", 396, True, 600),
    ("hex_card_prismatic.png", 396, True, 582),
    ("hex_card_amplified.png", 396, True, 610),
    ("hex_card_pact.png", 396, True, 580),
    ("hex_pollution_tray.png", 400, True, 204),
    ("btn_refresh_normal.png", 392, True, 80),
    ("btn_refresh_amplified.png", 396, True, 94),
    ("btn_refresh_pact.png", 396, True, 92),
]


def trim_alpha(img: Image.Image, alpha_thresh: int = 8, pad: int = 2) -> tuple[Image.Image, tuple[int, int, int, int]]:
    rgba = img.convert("RGBA")
    alpha = rgba.getchannel("A")
    mask = alpha.point(lambda a: 255 if a > alpha_thresh else 0)
    bbox = mask.getbbox()
    if bbox is None:
        return rgba, (0, 0, rgba.width, rgba.height)
    x0 = max(0, bbox[0] - pad)
    y0 = max(0, bbox[1] - pad)
    x1 = min(rgba.width, bbox[2] + pad)
    y1 = min(rgba.height, bbox[3] + pad)
    return rgba.crop((x0, y0, x1, y1)), (x0, y0, x1, y1)


def process_sparkle(src_path: Path, dst_path: Path) -> dict:
    img = Image.open(src_path).convert("RGBA")
    w, h = img.size
    pixels = img.load()
    # Luminance-to-alpha while respecting existing source alpha so transparent corners stay alpha=0.
    out = Image.new("RGBA", (w, h), (255, 255, 255, 0))
    out_px = out.load()
    for y in range(h):
        for x in range(w):
            r, g, b, a = pixels[x, y]
            lum = max(r, g, b)
            new_a = (lum * a + 127) // 255
            if new_a > 0:
                out_px[x, y] = (255, 255, 255, new_a)

    # Crop to non-empty content, then pad to centered square so star aspect is 1:1.
    trimmed, _ = trim_alpha(out, alpha_thresh=4, pad=4)
    side = max(trimmed.width, trimmed.height)
    sq = Image.new("RGBA", (side, side), (255, 255, 255, 0))
    sq.paste(trimmed, ((side - trimmed.width) // 2, (side - trimmed.height) // 2))
    final = sq.resize((64, 64), Image.Resampling.LANCZOS)
    # Enforce pure RGB=255 everywhere alpha>0 (no dark/gray halos under additive or alpha blend).
    fp = final.load()
    for y in range(64):
        for x in range(64):
            _, _, _, a = fp[x, y]
            fp[x, y] = (255, 255, 255, a) if a > 0 else (0, 0, 0, 0)
    final.save(dst_path, format="PNG", optimize=True)
    return {
        "name": src_path.name,
        "orig": (w, h),
        "trimmed": (trimmed.width, trimmed.height),
        "out": (64, 64),
        "bytes": dst_path.stat().st_size,
    }


def measure_prismatic_crystals(img: Image.Image) -> dict[str, tuple[float, float]]:
    """Measure centroids of the 4 bright crystal gems in the corners of hex_card_prismatic.png."""
    rgba = img.convert("RGBA")
    w, h = rgba.size
    px = rgba.load()
    quads = {
        "TL": (0, int(w * 0.24), 0, int(h * 0.16)),
        "TR": (int(w * 0.76), w, 0, int(h * 0.16)),
        "BL": (0, int(w * 0.24), int(h * 0.84), h),
        "BR": (int(w * 0.76), w, int(h * 0.84), h),
    }
    centers: dict[str, tuple[float, float]] = {}
    for key, (x0, x1, y0, y1) in quads.items():
        sx = sy = sw = 0.0
        for y in range(y0, y1):
            for x in range(x0, x1):
                r, g, b, a = px[x, y]
                if a < 180:
                    continue
                # Crystal highlights are vivid bright cyan/magenta/white gems.
                sat = max(r, g, b) - min(r, g, b)
                lum = (r + g + b) / 3.0
                if lum > 155 and (sat > 45 or lum > 220):
                    wt = (lum - 140.0) * (1.0 + sat / 120.0)
                    sx += x * wt
                    sy += y * wt
                    sw += wt
        if sw > 0:
            centers[key] = (round((sx / sw) / w, 4), round((sy / sw) / h, 4))
        else:
            centers[key] = (0.105 if "L" in key else 0.895, 0.072 if "T" in key else 0.928)
    return centers


def measure_dark_band(img: Image.Image, x_frac: tuple[float, float], y_frac: tuple[float, float], lum_max: int = 70) -> tuple[float, float, float, float]:
    """Find bounding box of dark inner slate floor within a search window."""
    rgba = img.convert("RGBA")
    w, h = rgba.size
    px = rgba.load()
    x0, x1 = int(w * x_frac[0]), int(w * x_frac[1])
    y0, y1 = int(h * y_frac[0]), int(h * y_frac[1])
    minx, miny, maxx, maxy = w, h, 0, 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            r, g, b, a = px[x, y]
            if a > 220 and max(r, g, b) <= lum_max:
                if x < minx: minx = x
                if x > maxx: maxx = x
                if y < miny: miny = y
                if y > maxy: maxy = y
    if maxx <= minx or maxy <= miny:
        return (x_frac[0], y_frac[0], x_frac[1], y_frac[1])
    return (round(minx / w, 4), round(miny / h, 4), round(maxx / w, 4), round(maxy / h, 4))


def measure_bright_plaque(img: Image.Image, x_frac: tuple[float, float], y_frac: tuple[float, float], mode: str) -> tuple[float, float, float, float]:
    rgba = img.convert("RGBA")
    w, h = rgba.size
    px = rgba.load()
    x0, x1 = int(w * x_frac[0]), int(w * x_frac[1])
    y0, y1 = int(h * y_frac[0]), int(h * y_frac[1])
    minx, miny, maxx, maxy = w, h, 0, 0
    for y in range(y0, y1):
        for x in range(x0, x1):
            r, g, b, a = px[x, y]
            if a < 220:
                continue
            hit = False
            if mode == "gold":
                hit = r > 150 and g > 110 and (r - b) > 45
            elif mode == "cyan_inner":
                hit = b > 75 and g > 65 and r < 90 and max(r, g, b) < 165
            elif mode == "crimson_inner":
                hit = r > 55 and r < 145 and g < 55 and b < 95
            if hit:
                if x < minx: minx = x
                if x > maxx: maxx = x
                if y < miny: miny = y
                if y > maxy: maxy = y
    if maxx <= minx or maxy <= miny:
        return (x_frac[0], y_frac[0], x_frac[1], y_frac[1])
    return (round(minx / w, 4), round(miny / h, 4), round(maxx / w, 4), round(maxy / h, 4))


def main() -> None:
    parser = argparse.ArgumentParser(description="Process 12 hand-painted draft UI PNGs into assets/ui/.")
    parser.add_argument("--source-dir", type=Path, default=Path(os.environ.get("PVZ_ART_SOURCE_DIR") or r"D:\AI\PVZ"))
    parser.add_argument("--output-dir", type=Path, default=Path(__file__).resolve().parents[2] / "assets" / "ui")
    args = parser.parse_args()

    src_dir: Path = args.source_dir
    out_dir: Path = args.output_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    total_bytes = 0
    print("=== Processing 12 Draft UI Assets (Read-Only Source:", src_dir, ") ===")
    for name, target_w, keep_aspect, fallback_h in ASSET_SPECS:
        src = src_dir / name
        if not src.is_file():
            raise FileNotFoundError(f"Missing source asset: {src}")
        img = Image.open(src)
        orig_size = img.size
        trimmed, crop_box = trim_alpha(img, alpha_thresh=8, pad=2)
        tw, th = trimmed.size
        target_h = int(round(target_w * th / tw)) if keep_aspect else fallback_h
        # Keep even pixel dimensions for clean 2x -> 1x sampling
        target_w_even = target_w + (target_w % 2)
        target_h_even = target_h + (target_h % 2)
        resized = trimmed.resize((target_w_even, target_h_even), Image.Resampling.LANCZOS)
        dst = out_dir / name
        resized.save(dst, format="PNG", optimize=True)
        sz = dst.stat().st_size
        total_bytes += sz
        print(f"{name:26s} orig={orig_size[0]}x{orig_size[1]} trim={tw}x{th} -> out={target_w_even}x{target_h_even} ({sz/1024:.1f} KB)")

        if name == "draft_panel_frame.png":
            gold = measure_bright_plaque(resized, (0.28, 0.72), (0.02, 0.18), "gold")
            inner = measure_dark_band(resized, (0.04, 0.96), (0.16, 0.95), lum_max=68)
            print(f"   anchors: goldPlaque={gold} innerSafe={inner}")
        elif name == "plant_card_bg.png":
            top_rec = measure_dark_band(resized, (0.18, 0.82), (0.10, 0.54), lum_max=58)
            bot_rec = measure_dark_band(resized, (0.09, 0.91), (0.66, 0.94), lum_max=62)
            print(f"   anchors: artRecess={top_rec} descRecess={bot_rec}")
        elif name == "hex_card_prismatic.png":
            crystals = measure_prismatic_crystals(resized)
            inner = measure_dark_band(resized, (0.12, 0.88), (0.09, 0.91), lum_max=72)
            print(f"   anchors: innerSafe={inner} crystals={crystals}")
        elif name in ("hex_card_silver.png", "hex_card_gold.png"):
            inner = measure_dark_band(resized, (0.08, 0.92), (0.06, 0.94), lum_max=72)
            print(f"   anchors: innerSafe={inner}")
        elif name == "hex_card_amplified.png":
            plaque = measure_bright_plaque(resized, (0.26, 0.74), (0.02, 0.16), "cyan_inner")
            inner = measure_dark_band(resized, (0.09, 0.91), (0.15, 0.93), lum_max=72)
            print(f"   anchors: topPlaque={plaque} innerSafe={inner}")
        elif name == "hex_card_pact.png":
            plaque = measure_bright_plaque(resized, (0.18, 0.82), (0.08, 0.22), "crimson_inner")
            inner = measure_dark_band(resized, (0.12, 0.88), (0.22, 0.91), lum_max=72)
            print(f"   anchors: topPlaque={plaque} innerSafe={inner}")
        elif name == "hex_pollution_tray.png":
            tab = measure_bright_plaque(resized, (0.30, 0.70), (0.02, 0.20), "crimson_inner")
            floor = measure_dark_band(resized, (0.07, 0.93), (0.20, 0.89), lum_max=65)
            print(f"   anchors: topTab={tab} innerFloor={floor}")
        elif name == "btn_refresh_amplified.png":
            plaque = measure_bright_plaque(resized, (0.36, 0.64), (0.06, 0.34), "cyan_inner")
            print(f"   anchors: topMiniPlaque={plaque}")
        elif name == "btn_refresh_pact.png":
            plaque = measure_bright_plaque(resized, (0.36, 0.64), (0.03, 0.32), "crimson_inner")
            print(f"   anchors: topMiniPlaque={plaque}")

    sparkle_info = process_sparkle(src_dir / "fx_star_sparkle.png", out_dir / "fx_star_sparkle.png")
    total_bytes += sparkle_info["bytes"]
    print(
        f"{sparkle_info['name']:26s} orig={sparkle_info['orig'][0]}x{sparkle_info['orig'][1]} "
        f"trim={sparkle_info['trimmed'][0]}x{sparkle_info['trimmed'][1]} -> "
        f"out={sparkle_info['out'][0]}x{sparkle_info['out'][1]} ({sparkle_info['bytes']/1024:.1f} KB)"
    )
    print(f"=== Total 12 processed PNGs: {total_bytes / (1024 * 1024):.2f} MB ({total_bytes} bytes) ===")


if __name__ == "__main__":
    main()
