#!/usr/bin/env python3
"""Offline processor for the 4 weather/water VFX textures in assets/vfx/.

Reads source images strictly read-only from --source-dir or $PVZ_ART_SOURCE_DIR,
checks/removes bottom-right watermarks and chromatic speckles, converts white-bg
sheets into cleanly feathered, white-halo-free RGBA8 PNGs sized for GpuAtlasPool
(<= 512) or exact POT GL_REPEAT (1024x256 for aurora), and emits an optional
dark-background verification preview.
"""

from __future__ import annotations

import argparse
from collections import deque
import math
import os
from pathlib import Path
from PIL import Image, ImageDraw


def clamp_u8(v: float) -> int:
    if v <= 0.0:
        return 0
    if v >= 255.0:
        return 255
    return int(round(v))


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    if edge1 <= edge0:
        return 1.0 if x >= edge1 else 0.0
    t = (x - edge0) / (edge1 - edge0)
    if t <= 0.0:
        return 0.0
    if t >= 1.0:
        return 1.0
    return t * t * (3.0 - 2.0 * t)


def inspect_image(name: str, img: Image.Image) -> None:
    w, h = img.size
    px = img.load()
    corners = [px[0, 0], px[w - 1, 0], px[0, h - 1], px[w - 1, h - 1]]
    c0 = corners[0]
    br_x0 = max(0, w - max(80, w // 10))
    br_y0 = max(0, h - max(80, h // 10))
    nonbg = 0
    total = 0
    for y in range(br_y0, h):
        for x in range(br_x0, w):
            total += 1
            v = px[x, y]
            if isinstance(v, tuple):
                diff = sum(abs(v[i] - c0[i]) for i in range(min(3, len(v))))
            else:
                diff = abs(v - c0)
            if diff > 18:
                nonbg += 1
    print(f"[INSPECT] {name}: {w}x{h} mode={img.mode} corners={corners} BR_nonbg={nonbg}/{total}")


def clean_chromatic_speckles(rgba: Image.Image) -> int:
    """Remove isolated 1-2px magenta/green/red AI noise dots on cyan/blue water/ice sprites."""
    w, h = rgba.size
    src = rgba.copy()
    spx = src.load()
    dpx = rgba.load()
    fixed = 0
    for y in range(1, h - 1):
        for x in range(1, w - 1):
            r, g, b, a = spx[x, y]
            # Isolated magenta (r & b >> g), pure green (g >> b+25), or strong red (r > b+20)
            is_magenta = (r > g + 26 and b > g + 20)
            is_green_dot = (g > b + 28 and g > r + 28)
            is_red_dot = (r > b + 25 and r > g + 18)
            if is_magenta or is_green_dot or is_red_dot:
                rs, gs, bs, als = [], [], [], []
                for ny in range(y - 1, y + 2):
                    for nx in range(x - 1, x + 2):
                        if nx == x and ny == y:
                            continue
                        nr, ng, nb, na = spx[nx, ny]
                        if (nr > ng + 26 and nb > ng + 20) or (ng > nb + 28 and ng > nr + 28) or (nr > nb + 25 and nr > ng + 18):
                            continue
                        rs.append(nr)
                        gs.append(ng)
                        bs.append(nb)
                        als.append(na)
                if rs:
                    rs.sort()
                    gs.sort()
                    bs.sort()
                    als.sort()
                    m = len(rs) // 2
                    dpx[x, y] = (rs[m], gs[m], bs[m], als[m])
                    fixed += 1
    return fixed


def has_real_alpha(img: Image.Image) -> bool:
    if "A" not in img.getbands():
        return False
    lo, _ = img.getchannel("A").getextrema()
    return lo < 250


def decontaminate_white(r: int, g: int, b: int, a_norm: float, glow_rgb: tuple[float, float, float]) -> tuple[int, int, int]:
    """Recover true foreground RGB from observation over pure white (255,255,255)."""
    if a_norm <= 0.002:
        return (int(glow_rgb[0]), int(glow_rgb[1]), int(glow_rgb[2]))
    denom = max(a_norm, 0.14)
    fr = (r - 255.0 * (1.0 - a_norm)) / denom
    fg = (g - 255.0 * (1.0 - a_norm)) / denom
    fb = (b - 255.0 * (1.0 - a_norm)) / denom
    # At very low alpha, blend smoothly toward the natural glow hue to avoid quantization noise or white halo.
    blend = smoothstep(0.05, 0.35, a_norm)
    out_r = glow_rgb[0] * (1.0 - blend) + max(0.0, min(255.0, fr)) * blend
    out_g = glow_rgb[1] * (1.0 - blend) + max(0.0, min(255.0, fg)) * blend
    out_b = glow_rgb[2] * (1.0 - blend) + max(0.0, min(255.0, fb)) * blend
    return (clamp_u8(out_r), clamp_u8(out_g), clamp_u8(out_b))


def extract_snowflake_cell(cell: Image.Image) -> Image.Image:
    """Remove white background from a single snowflake cell while preserving opaque icy-white interiors."""
    rgba = cell.convert("RGBA")
    if has_real_alpha(cell):
        clean_chromatic_speckles(rgba)
        return rgba

    clean_chromatic_speckles(rgba)
    w, h = rgba.size
    px = rgba.load()

    # Exterior + pure neutral white enclosed-cutout flood fill.
    # Solid blue crystal outlines have 255 - min(r,g,b) >= 52, forming a closed barrier around bright icy interiors.
    visited = bytearray(w * h)
    q: deque[tuple[int, int]] = deque()

    def try_seed(x: int, y: int) -> None:
        idx = y * w + x
        if visited[idx]:
            return
        r, g, b, _ = px[x, y]
        if 255 - min(r, g, b) < 52:
            visited[idx] = 1
            q.append((x, y))

    for x in range(w):
        try_seed(x, 0)
        try_seed(x, h - 1)
    for y in range(h):
        try_seed(0, y)
        try_seed(w - 1, y)

    # Also seed enclosed pure-neutral-white cutouts (between snowflake spokes):
    # Icy crystal highlights carry a blue tint (b - r >= 4 or min < 251), whereas canvas cutouts are pure white.
    for y in range(1, h - 1):
        for x in range(1, w - 1):
            r, g, b, _ = px[x, y]
            if r >= 252 and g >= 252 and b >= 252 and (max(r, g, b) - min(r, g, b)) <= 2:
                idx = y * w + x
                if not visited[idx]:
                    visited[idx] = 1
                    q.append((x, y))

    while q:
        cx, cy = q.popleft()
        for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
            if 0 <= nx < w and 0 <= ny < h:
                nidx = ny * w + nx
                if not visited[nidx]:
                    r, g, b, _ = px[nx, ny]
                    # Stop at the solid sky-blue crystal outline.
                    if 255 - min(r, g, b) < 52:
                        visited[nidx] = 1
                        q.append((nx, ny))

    # Build feathered RGBA output.
    out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    opx = out.load()
    glow_rgb = (176.0, 220.0, 255.0)
    for y in range(h):
        row_off = y * w
        for x in range(w):
            r, g, b, _ = px[x, y]
            if not visited[row_off + x]:
                # Interior of crystal: fully opaque, preserve icy-white highlights intact.
                opx[x, y] = (r, g, b, 255)
            else:
                # Exterior soft blue glow / anti-aliased fringe over white.
                d = 255.0 - min(r, g, b)
                a_norm = smoothstep(3.0, 56.0, d)
                a_u8 = clamp_u8(a_norm * 255.0)
                if a_u8 == 0:
                    opx[x, y] = (0, 0, 0, 0)
                else:
                    dr, dg, db = decontaminate_white(r, g, b, a_norm, glow_rgb)
                    opx[x, y] = (dr, dg, db, a_u8)
    return out


def trim_rgba(img: Image.Image, thresh: int = 6, pad: int = 2) -> Image.Image:
    alpha = img.getchannel("A")
    mask = alpha.point(lambda a: 255 if a > thresh else 0)
    bbox = mask.getbbox()
    if bbox is None:
        return img
    x0 = max(0, bbox[0] - pad)
    y0 = max(0, bbox[1] - pad)
    x1 = min(img.width, bbox[2] + pad)
    y1 = min(img.height, bbox[3] + pad)
    return img.crop((x0, y0, x1, y1))


def fit_centered(img: Image.Image, cell_w: int, cell_h: int, pad_x: int, pad_y: int, bottom_align_y: int | None = None) -> Image.Image:
    avail_w = max(1, cell_w - pad_x * 2)
    avail_h = max(1, cell_h - pad_y * 2)
    scale = min(avail_w / max(1, img.width), avail_h / max(1, img.height))
    nw = max(1, int(round(img.width * scale)))
    nh = max(1, int(round(img.height * scale)))
    resized = img.resize((nw, nh), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (cell_w, cell_h), (0, 0, 0, 0))
    dx = (cell_w - nw) // 2
    if bottom_align_y is not None:
        dy = max(pad_y, min(cell_h - pad_y - nh, bottom_align_y - nh))
    else:
        dy = (cell_h - nh) // 2
    canvas.paste(resized, (dx, dy), resized)
    return canvas


def process_snowflakes(src_path: Path, dst_path: Path) -> Image.Image:
    src = Image.open(src_path)
    inspect_image(src_path.name, src)
    w, h = src.size
    cw = w // 3
    ch = h // 3
    sheet = Image.new("RGBA", (384, 384), (0, 0, 0, 0))
    for row in range(3):
        for col in range(3):
            x0 = col * cw
            y0 = row * ch
            x1 = w if col == 2 else (col + 1) * cw
            y1 = h if row == 2 else (row + 1) * ch
            cell = src.crop((x0, y0, x1, y1))
            extracted = extract_snowflake_cell(cell)
            trimmed = trim_rgba(extracted, thresh=6, pad=4)
            fitted = fit_centered(trimmed, 128, 128, pad_x=10, pad_y=10)
            sheet.paste(fitted, (col * 128, row * 128), fitted)
    sheet.save(dst_path, format="PNG", optimize=True)
    print(f"[OUT] {dst_path.name}: {sheet.size} {sheet.mode} ({dst_path.stat().st_size / 1024:.1f} KB)")
    return sheet


def extract_translucent_aqua_whitebg(img: Image.Image, peak_dist: float, preserve_specular: bool, brighten_tint: bool = False) -> Image.Image:
    """Convert white-background translucent aqua/ice water art into clean feathered RGBA8."""
    rgba = img.convert("RGBA")
    speckles = clean_chromatic_speckles(rgba)
    if speckles:
        print(f"  cleaned {speckles} chromatic speckles")
    if has_real_alpha(img):
        return rgba

    w, h = rgba.size
    px = rgba.load()

    # Optional enclosed specular highlight protection: BFS from image borders through pixels where 255-r < 24.
    interior_spec = bytearray(w * h)
    if preserve_specular:
        visited = bytearray(w * h)
        q: deque[tuple[int, int]] = deque()

        def seed(x: int, y: int) -> None:
            idx = y * w + x
            if not visited[idx]:
                r, g, b, _ = px[x, y]
                if (255 - min(r, g, b)) < 26:
                    visited[idx] = 1
                    q.append((x, y))

        for x in range(w):
            seed(x, 0)
            seed(x, h - 1)
        for y in range(h):
            seed(0, y)
            seed(w - 1, y)
        while q:
            cx, cy = q.popleft()
            for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
                if 0 <= nx < w and 0 <= ny < h:
                    nidx = ny * w + nx
                    if not visited[nidx]:
                        r, g, b, _ = px[nx, ny]
                        if (255 - min(r, g, b)) < 26:
                            visited[nidx] = 1
                            q.append((nx, ny))
        for i in range(w * h):
            if not visited[i]:
                interior_spec[i] = 1

    out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    opx = out.load()
    glow_rgb = (210.0, 242.0, 255.0) if brighten_tint else (165.0, 236.0, 248.0)

    for y in range(h):
        row_off = y * w
        for x in range(w):
            r, g, b, _ = px[x, y]
            # For cyan/aqua water on white, red drops most strongly.
            d = float(255 - min(r, g, b))
            a_norm = smoothstep(3.0, peak_dist, d)
            if preserve_specular and interior_spec[row_off + x]:
                # Keep enclosed glossy white highlights luminous and solid.
                a_norm = max(a_norm, 0.85)
            a_u8 = clamp_u8(a_norm * 255.0)
            if a_u8 == 0:
                opx[x, y] = (0, 0, 0, 0)
            else:
                dr, dg, db = decontaminate_white(r, g, b, a_norm, glow_rgb)
                if brighten_tint:
                    # Keep bright neutral-cool RGB so DrawAcidRain colorize (173,234,104) stays luminous.
                    dr = max(dr, 215)
                    dg = max(dg, 235)
                    db = max(db, 248)
                opx[x, y] = (dr, dg, db, a_u8)
    return out


def process_lilypad_ripple(src_path: Path, dst_path: Path) -> Image.Image:
    src = Image.open(src_path)
    inspect_image(src_path.name, src)
    extracted = extract_translucent_aqua_whitebg(src, peak_dist=88.0, preserve_specular=True, brighten_tint=False)
    trimmed = trim_rgba(extracted, thresh=6, pad=12)
    out = fit_centered(trimmed, 256, 128, pad_x=8, pad_y=6)
    out.save(dst_path, format="PNG", optimize=True)
    print(f"[OUT] {dst_path.name}: {out.size} {out.mode} ({dst_path.stat().st_size / 1024:.1f} KB)")
    return out


def boost_vfx_alpha_and_brighten(rgba: Image.Image, alpha_gamma: float, min_rgb: tuple[int, int, int]) -> Image.Image:
    """Lift translucent water alpha so downscaled thin streaks/ripples stay crisp, and brighten RGB for clean colorize."""
    out = rgba.copy()
    w, h = out.size
    px = out.load()
    lut = [0] + [clamp_u8((pow(i / 255.0, alpha_gamma)) * 255.0) for i in range(1, 256)]
    mr, mg, mb = min_rgb
    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            if a <= 2:
                px[x, y] = (0, 0, 0, 0)
            else:
                na = lut[a]
                # Keep bright clean white-cyan base RGB so acid-rain green colorize stays vivid.
                nr = max(mr, min(255, int(r * 0.35 + 255 * 0.65)))
                ng = max(mg, min(255, int(g * 0.35 + 255 * 0.65)))
                nb = max(mb, min(255, int(b * 0.35 + 255 * 0.65)))
                px[x, y] = (nr, ng, nb, na)
    return out


def extract_masked_components(rgba: Image.Image, alpha_thresh: int = 12, dilate_px: int = 10, min_area: int = 800) -> list[tuple[Image.Image, int, int, int, int]]:
    """Extract each connected component as a clean masked sprite (zero neighboring-sprite corner bleed)."""
    w, h = rgba.size
    ds = 4
    sw = max(1, w // ds)
    sh = max(1, h // ds)
    small_a = rgba.getchannel("A").resize((sw, sh), Image.Resampling.BILINEAR)
    spx = small_a.load()

    rad = max(1, dilate_px // ds)
    mask = bytearray(sw * sh)
    for y in range(sh):
        for x in range(sw):
            if spx[x, y] > alpha_thresh:
                for ny in range(max(0, y - rad), min(sh, y + rad + 1)):
                    off = ny * sw
                    for nx in range(max(0, x - rad), min(sw, x + rad + 1)):
                        mask[off + nx] = 1

    labels = [0] * (sw * sh)
    cur_label = 0
    comps: list[tuple[int, int, int, int, int, int]] = []
    for y in range(sh):
        for x in range(sw):
            idx = y * sw + x
            if not mask[idx] or labels[idx]:
                continue
            cur_label += 1
            q: deque[tuple[int, int]] = deque([(x, y)])
            labels[idx] = cur_label
            minx = maxx = x
            miny = maxy = y
            area = 0
            while q:
                cx, cy = q.popleft()
                area += 1
                if cx < minx: minx = cx
                if cx > maxx: maxx = cx
                if cy < miny: miny = cy
                if cy > maxy: maxy = cy
                for nx, ny in ((cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)):
                    if 0 <= nx < sw and 0 <= ny < sh:
                        nidx = ny * sw + nx
                        if mask[nidx] and not labels[nidx]:
                            labels[nidx] = cur_label
                            q.append((nx, ny))
            if area * ds * ds >= min_area:
                comps.append((cur_label, minx, miny, maxx, maxy, area * ds * ds))

    src_px = rgba.load()
    results: list[tuple[Image.Image, int, int, int, int]] = []
    for lbl, minx, miny, maxx, maxy, area in comps:
        x0 = max(0, minx * ds - 4)
        y0 = max(0, miny * ds - 4)
        x1 = min(w, (maxx + 1) * ds + 4)
        y1 = min(h, (maxy + 1) * ds + 4)
        cw = x1 - x0
        ch = y1 - y0
        sprite = Image.new("RGBA", (cw, ch), (0, 0, 0, 0))
        dpx = sprite.load()
        peak_a = 0
        for yy in range(ch):
            sy = y0 + yy
            ly = min(sh - 1, sy // ds) * sw
            for xx in range(cw):
                sx = x0 + xx
                lx = min(sw - 1, sx // ds)
                if labels[ly + lx] == lbl:
                    p = src_px[sx, sy]
                    dpx[xx, yy] = p
                    if p[3] > peak_a:
                        peak_a = p[3]
        trimmed = trim_rgba(sprite, thresh=5, pad=4)
        results.append((trimmed, (x0 + x1) // 2, (y0 + y1) // 2, area, peak_a))
    return results


def process_rain_sheet(src_path: Path, dst_path: Path) -> Image.Image:
    src = Image.open(src_path)
    inspect_image(src_path.name, src)
    w, h = src.size

    x_rain_end = int(w * 0.36)
    x_splash_end = int(w * 0.64)

    rain_region = extract_translucent_aqua_whitebg(src.crop((0, 0, x_rain_end, h)), peak_dist=62.0, preserve_specular=False, brighten_tint=True)
    splash_region = extract_translucent_aqua_whitebg(src.crop((x_rain_end, 0, x_splash_end, h)), peak_dist=62.0, preserve_specular=True, brighten_tint=True)
    ripple_region = extract_translucent_aqua_whitebg(src.crop((x_splash_end, 0, w, h)), peak_dist=52.0, preserve_specular=False, brighten_tint=True)

    # 1. Masked connected components for rain streaks (eliminates corner bleed from neighboring diagonal streaks).
    rain_comps = extract_masked_components(rain_region, alpha_thresh=10, dilate_px=8, min_area=1500)
    # Keep bold streaks (peak alpha >= 160), sorted by height descending.
    strong_rain = [c for c in rain_comps if c[4] >= 160]
    if len(strong_rain) < 4:
        strong_rain = sorted(rain_comps, key=lambda c: c[4] * c[3], reverse=True)
    strong_rain.sort(key=lambda c: c[0].height, reverse=True)
    print(f"  rain streaks detected: {len(rain_comps)} (strong={len(strong_rain)})")
    if len(strong_rain) >= 4:
        picks = [
            strong_rain[0][0],
            strong_rain[1][0],
            strong_rain[len(strong_rain) // 2][0],
            strong_rain[-1][0],
        ]
    else:
        picks = [c[0] for c in strong_rain]
    rain_sprites = [boost_vfx_alpha_and_brighten(sp, alpha_gamma=0.72, min_rgb=(218, 238, 250)) for sp in picks]

    # 2. Masked connected components for splashes (eliminates top-edge sliver bleed between rows).
    splash_comps = extract_masked_components(splash_region, alpha_thresh=10, dilate_px=28, min_area=3000)
    print(f"  splash components detected: {len(splash_comps)}")
    # Sort splashes by (row_band, col_side) and pick 4 progressive stages:
    # smallest burst -> medium crown -> full crown -> dispersing droplets.
    splash_comps.sort(key=lambda c: (c[2] // max(1, splash_region.height // 4), c[1]))
    if len(splash_comps) >= 4:
        # Pick smallest area (initial burst), 2 mid-large crowns, and top-right dispersing burst
        by_area = sorted(splash_comps, key=lambda c: c[3])
        small_burst = by_area[0][0]
        full_crown = by_area[-1][0]
        mid_crown = by_area[len(by_area) // 2][0]
        # Dispersing burst is typically upper-right or second-smallest wide burst
        disp_burst = by_area[1][0]
        splash_sprites = [
            boost_vfx_alpha_and_brighten(sp, alpha_gamma=0.72, min_rgb=(220, 240, 252))
            for sp in (small_burst, mid_crown, full_crown, disp_burst)
        ]
    else:
        splash_sprites = [
            boost_vfx_alpha_and_brighten(c[0], alpha_gamma=0.72, min_rgb=(220, 240, 252))
            for c in splash_comps
        ]

    # 3. Extract the 3 elliptical pool ripples from the right column and boost alpha so thin rings stay crisp at 160x128.
    rw, rh = ripple_region.size
    rip_h = rh // 3
    ripple_sprites = []
    for i in range(3):
        ry0 = i * rip_h
        ry1 = rh if i == 2 else (i + 1) * rip_h
        sub = trim_rgba(ripple_region.crop((0, ry0, rw, ry1)), thresh=4, pad=8)
        sub = boost_vfx_alpha_and_brighten(sub, alpha_gamma=0.45, min_rgb=(215, 242, 252))
        ripple_sprites.append(sub)

    # Assemble deterministic 512x512 POT RGBA8 sheet (<= 512 -> GpuAtlasPool auto-packed!).
    sheet = Image.new("RGBA", (512, 512), (0, 0, 0, 0))

    # Row 0 (y=0..255): 4 x 128x256 rain streaks
    for i in range(4):
        sp = rain_sprites[i % max(1, len(rain_sprites))]
        cell = fit_centered(sp, 128, 256, pad_x=10, pad_y=10)
        sheet.paste(cell, (i * 128, 0), cell)

    # Row 1 (y=256..383): 4 x 128x128 splash crown frames (base aligned at y=108 inside cell)
    for i in range(4):
        sp = splash_sprites[i % max(1, len(splash_sprites))]
        cell = fit_centered(sp, 128, 128, pad_x=8, pad_y=8, bottom_align_y=108)
        sheet.paste(cell, (i * 128, 256), cell)

    # Row 2 (y=384..511): 3 x 160x128 elliptical pool ripples
    for i in range(3):
        sp = ripple_sprites[i]
        cell = fit_centered(sp, 160, 128, pad_x=8, pad_y=8)
        sheet.paste(cell, (i * 160, 384), cell)

    sheet.save(dst_path, format="PNG", optimize=True)
    a_ch = sheet.getchannel("A")
    stats = []
    for i in range(4):
        _, mx = a_ch.crop((i * 128, 0, (i + 1) * 128, 256)).getextrema()
        stats.append(f"rain{i}={mx}")
    for i in range(4):
        _, mx = a_ch.crop((i * 128, 256, (i + 1) * 128, 384)).getextrema()
        stats.append(f"splash{i}={mx}")
    for i in range(3):
        _, mx = a_ch.crop((i * 160, 384, (i + 1) * 160, 512)).getextrema()
        stats.append(f"ripple{i}={mx}")
    print(f"[OUT] {dst_path.name}: {sheet.size} {sheet.mode} ({dst_path.stat().st_size / 1024:.1f} KB) peakAlpha=[{', '.join(stats)}]")
    return sheet


def process_aurora(src_path: Path, dst_path: Path) -> Image.Image:
    src = Image.open(src_path).convert("RGB")
    inspect_image(src_path.name, src)
    # Resize to exact POT 1024x256 for GLES 2.0 GL_REPEAT compatibility (mMaxTotalU == 1.0).
    tw, th = 1024, 256
    img = src.resize((tw, th), Image.Resampling.LANCZOS)
    px = img.load()

    # Check horizontal seam difference before wrapping.
    diffs = [sum(abs(px[0, y][c] - px[tw - 1, y][c]) for c in range(3)) for y in range(th)]
    mean_diff = sum(diffs) / (3.0 * th)
    print(f"  aurora LR seam mean L1 before wrap = {mean_diff:.2f}")

    if mean_diff > 2.0:
        # Make horizontally seamless: blend left/right edges over a 10% overlap band via half-shift cosine crossfade.
        half = tw // 2
        band = int(tw * 0.10)
        shifted = Image.new("RGB", (tw, th))
        shifted.paste(img.crop((half, 0, tw, th)), (0, 0))
        shifted.paste(img.crop((0, 0, half, th)), (tw - half, 0))
        spx = shifted.load()
        orig_copy = shifted.copy()
        opx = orig_copy.load()
        for y in range(th):
            for i in range(-band, band + 1):
                x = half + i
                t = 0.5 * (1.0 - math.cos(math.pi * (i + band) / (2.0 * band)))
                # Blend from right-side continuation into left-side continuation across seam.
                src_l = opx[(x - band) % tw, y]
                src_r = opx[(x + band) % tw, y]
                cur = opx[x, y]
                # Weight original near edges of band, blended average at center.
                w_seam = math.sin(math.pi * (i + band) / (2.0 * band))
                blended = (
                    clamp_u8(cur[0] * (1.0 - w_seam) + (src_l[0] * (1.0 - t) + src_r[0] * t) * w_seam),
                    clamp_u8(cur[1] * (1.0 - w_seam) + (src_l[1] * (1.0 - t) + src_r[1] * t) * w_seam),
                    clamp_u8(cur[2] * (1.0 - w_seam) + (src_l[2] * (1.0 - t) + src_r[2] * t) * w_seam),
                )
                spx[x, y] = blended
        # Shift back
        img = Image.new("RGB", (tw, th))
        img.paste(shifted.crop((tw - half, 0, tw, th)), (0, 0))
        img.paste(shifted.crop((0, 0, tw - half, th)), (half, 0))
        px = img.load()
        diffs2 = [sum(abs(px[0, y][c] - px[tw - 1, y][c]) for c in range(3)) for y in range(th)]
        print(f"  aurora LR seam mean L1 after wrap  = {sum(diffs2) / (3.0 * th):.2f}")

    # Fade top 12 rows & bottom 12 rows smoothly to pure black (0,0,0) so GL_REPEAT on T never bleeds.
    fade_rows = 12
    for y in range(th):
        factor = 1.0
        if y < fade_rows:
            factor = smoothstep(0.0, float(fade_rows), float(y))
        elif y >= th - fade_rows:
            factor = smoothstep(0.0, float(fade_rows), float(th - 1 - y))
        for x in range(tw):
            r, g, b = px[x, y]
            # Clamp near-black JPEG floor (< 5) to exact 0 so additive blending stays crystal clean.
            if r <= 4 and g <= 4 and b <= 4:
                px[x, y] = (0, 0, 0)
            elif factor < 1.0:
                px[x, y] = (clamp_u8(r * factor), clamp_u8(g * factor), clamp_u8(b * factor))

    img.save(dst_path, format="PNG", optimize=True)
    print(f"[OUT] {dst_path.name}: {img.size} {img.mode} ({dst_path.stat().st_size / 1024:.1f} KB)")
    return img


def build_preview(out_path: Path, snow: Image.Image, lily: Image.Image, rain: Image.Image, aurora: Image.Image) -> None:
    """Generate dark-navy composite preview to visually verify clean alpha, zero white halos, and seamless aurora."""
    pw, ph = 1100, 920
    bg = Image.new("RGBA", (pw, ph), (14, 27, 46, 255))
    draw = ImageDraw.Draw(bg)

    # Top: 2x horizontally tiled aurora (scaled to 1024x180) showing seam at x=512
    au_small = aurora.resize((512, 160), Image.Resampling.LANCZOS).convert("RGBA")
    bg.paste(au_small, (20, 20))
    bg.paste(au_small, (532, 20))
    draw.line([(532, 16), (532, 184)], fill=(255, 220, 90, 120), width=1)

    # Bottom-left: 384x384 snowflakes over dark navy
    bg.alpha_composite(snow, (20, 200))
    draw.rectangle([20, 200, 404, 584], outline=(80, 130, 180, 255))

    # Below snowflakes: 256x128 lilypad ripple arc
    bg.alpha_composite(lily, (20, 610))
    draw.rectangle([20, 610, 276, 738], outline=(80, 180, 200, 255))

    # Right: 512x512 rain/splash/ripple sheet (untinted + acid-green tinted)
    bg.alpha_composite(rain, (440, 200))
    draw.rectangle([440, 200, 952, 712], outline=(120, 220, 120, 255))
    # Draw cell grid lines on preview
    for i in range(1, 4):
        draw.line([(440 + i * 128, 200), (440 + i * 128, 584)], fill=(90, 130, 90, 180))
    draw.line([(440, 456), (952, 456)], fill=(90, 130, 90, 180))
    draw.line([(440, 584), (952, 584)], fill=(90, 130, 90, 180))
    for i in range(1, 3):
        draw.line([(440 + i * 160, 584), (440 + i * 160, 712)], fill=(90, 130, 90, 180))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    bg.save(out_path, format="PNG")
    print(f"[PREVIEW] saved {out_path}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Preprocess 4 weather/water VFX assets into assets/vfx/.")
    parser.add_argument("--source-dir", type=Path, default=os.environ.get("PVZ_ART_SOURCE_DIR") or None)
    parser.add_argument("--output-dir", type=Path, default=Path(__file__).resolve().parents[2] / "assets" / "vfx")
    parser.add_argument("--preview", type=Path, default=None)
    args = parser.parse_args()
    if args.source_dir is None:
        parser.error("provide --source-dir or set PVZ_ART_SOURCE_DIR to the source image directory")

    args.output_dir.mkdir(parents=True, exist_ok=True)
    snow = process_snowflakes(args.source_dir / "vfx_snowflakes_sheet_3x3.png", args.output_dir / "vfx_snowflakes_sheet_3x3.png")
    lily = process_lilypad_ripple(args.source_dir / "vfx_lilypad_ripple_arc.png", args.output_dir / "vfx_lilypad_ripple_arc.png")
    rain = process_rain_sheet(args.source_dir / "vfx_rain_splash_ripple_sheet.png", args.output_dir / "vfx_rain_splash_ripple_sheet.png")
    aurora = process_aurora(args.source_dir / "vfx_aurora_ribbon.jpg", args.output_dir / "vfx_aurora_ribbon.png")

    if args.preview:
        build_preview(args.preview, snow, lily, rain, aurora)


if __name__ == "__main__":
    main()
