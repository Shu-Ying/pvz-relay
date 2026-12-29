#!/usr/bin/env python3
"""Offline PvZ2 PAM -> PvZ-Portable .reanim converter.

Reads a PvZ2 atlas (RESOURCES.json + atlas PNG) and PAM v6 animation JSON files,
then writes, entirely outside the repository:

  * 2x physical-resolution part PNGs (hd.pak style) and their 1x logical bases
  * .reanim XML definitions that the in-repo Reanimator can load directly
  * Transparent seed artwork, numbered attack sheet and GIF previews rendered by reading back the generated .reanim files

Repository facts this script relies on (verified against client/src/PvzpLib):

  * ReanimatorTransform fields: x, y, kx, ky, sx, sy, f, a, i (Definition.cpp).
  * Missing fields inherit the previous frame's value; the initial values are
    x=y=kx=ky=0, sx=sy=1, f=0, a=1 (Reanimator.cpp::ReanimationLoadDefinition).
  * The engine matrix is (angles in DEGREES, negated):
        m00 = cos(kx)*sx      m01 = -sin(ky)*sy      m02 = x
        m10 = sin(kx)*sx      m11 =  cos(ky)*sy      m12 = y
    and the image is drawn from its own (0,0) top-left corner, so the transform
    translation is the image top-left, not its centre (EffectSystem.cpp).
  * f < 0 hides a track; a is a 0..1 alpha multiplier.
  * The definition XML is read as element-with-text fields (no attributes and
    NO root element): <fps>..</fps><track><name>..</name><t>..</t></track>.
  * HD textures are 2x the logical image and use the same 1x coords in .reanim.

Only the script itself lives in the repository. All generated assets stay in
the external work directory's ``out`` folder.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from xml.sax.saxutils import escape

Mat = tuple[float, float, float, float, float, float]
IDENTITY: Mat = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
FIELD_ORDER = ("x", "y", "sx", "sy", "kx", "ky", "f", "a", "i")


# --------------------------------------------------------------------------- #
# 2D affine helpers. Matrix is [a, b, c, d, tx, ty]:
#     x' = a*x + c*y + tx
#     y' = b*x + d*y + ty
# --------------------------------------------------------------------------- #
def mat_mul(left: Mat, right: Mat) -> Mat:
    a, b, c, d, tx, ty = left
    A, B, C, D, TX, TY = right
    return (
        a * A + c * B,
        b * A + d * B,
        a * C + c * D,
        b * C + d * D,
        a * TX + c * TY + tx,
        b * TX + d * TY + ty,
    )


def mat_apply(m: Mat, x: float, y: float) -> tuple[float, float]:
    a, b, c, d, tx, ty = m
    return a * x + c * y + tx, b * x + d * y + ty


def mat_translate(tx: float, ty: float) -> Mat:
    return 1.0, 0.0, 0.0, 1.0, tx, ty


def mat_scale(s: float) -> Mat:
    return s, 0.0, 0.0, s, 0.0, 0.0


def mat_invert(m: Mat) -> Mat:
    a, b, c, d, tx, ty = m
    det = a * d - b * c
    if abs(det) < 1e-12:
        raise ValueError("singular matrix")
    ia, ib, ic, id_ = d / det, -b / det, -c / det, a / det
    return ia, ib, ic, id_, -(ia * tx + ic * ty), -(ib * tx + id_ * ty)


def pam_transform(value: Any) -> Mat:
    """Convert a PAM v6 transform of length 2, 3 or 6 into a 2D affine matrix."""
    if value is None:
        return IDENTITY
    if len(value) == 2:
        return mat_translate(float(value[0]), float(value[1]))
    if len(value) == 3:
        rad, tx, ty = float(value[0]), float(value[1]), float(value[2])
        co, si = math.cos(rad), math.sin(rad)
        return co, si, -si, co, tx, ty
    if len(value) == 6:
        return tuple(float(v) for v in value)  # type: ignore[return-value]
    raise ValueError(f"unsupported PAM transform length: {len(value)}")


def decompose_matrix(m: Mat, prev_kx: float | None = None,
                     prev_ky: float | None = None) -> dict[str, float]:
    """Decompose an affine matrix into the engine's (x, y, sx, sy, kx, ky)."""
    a, b, c, d, tx, ty = m
    sx = math.hypot(a, b)
    sy = math.hypot(c, d)
    # sx/sy are kept positive; a mirror is represented by a 180-degree flip of
    # kx or ky, matching cos/sin directly. No extra half-size pivot is needed
    # because both PAM and Reanimator map the image top-left through the matrix.
    kx = math.degrees(math.atan2(b, a)) if sx > 1e-12 else (prev_kx or 0.0)
    ky = math.degrees(math.atan2(-c, d)) if sy > 1e-12 else (prev_ky or 0.0)
    if prev_kx is not None:
        while kx - prev_kx > 180.0:
            kx -= 360.0
        while prev_kx - kx > 180.0:
            kx += 360.0
    if prev_ky is not None:
        while ky - prev_ky > 180.0:
            ky -= 360.0
        while prev_ky - ky > 180.0:
            ky += 360.0
    return {"x": tx, "y": ty, "sx": sx, "sy": sy, "kx": kx, "ky": ky}


def compose_matrix(f: dict[str, float]) -> Mat:
    """Rebuild the engine matrix from decomposed fields (for error checking)."""
    kx = -math.radians(f["kx"])
    ky = -math.radians(f["ky"])
    return (
        math.cos(kx) * f["sx"],
        -math.sin(kx) * f["sx"],
        math.sin(ky) * f["sy"],
        math.cos(ky) * f["sy"],
        f["x"],
        f["y"],
    )


# --------------------------------------------------------------------------- #
# Data containers
# --------------------------------------------------------------------------- #
@dataclass
class Part:
    image_id: str
    logical_w: float
    logical_h: float
    path_1x: Path
    path_2x: Path
    alpha_bbox: tuple[float, float, float, float]  # in logical (1x) units


@dataclass
class Leaf:
    key: tuple[Any, ...]
    track_name: str
    image_id: str
    mat: Mat
    alpha: float
    sprite_name: str


@dataclass
class Action:
    name: str
    track_name: str
    start: int
    end: int

    @property
    def frame_count(self) -> int:
        return self.end - self.start


# --------------------------------------------------------------------------- #
# PAM document
# --------------------------------------------------------------------------- #
class PamDocument:
    def __init__(self, path: Path, ignore_names: tuple[str, ...],
                 track_prefix: str = "",
                 drop_sprites: tuple[str, ...] = (),
                 drop_images: tuple[str, ...] = ()):
        self.path = path
        raw = json.loads(path.read_text(encoding="utf-8"))
        if raw.get("version") != 6:
            raise ValueError(f"{path.name}: expected PAM version 6, got {raw.get('version')}")
        self.fps = float(raw["frame_rate"])
        self.images: list[dict[str, Any]] = raw["image"]
        self.sprites: list[dict[str, Any]] = raw["sprite"]
        self.main: dict[str, Any] = raw["main_sprite"]
        self.position = raw.get("position", {"x": 0.0, "y": 0.0})
        self.size = raw.get("size", {"width": 0.0, "height": 0.0})
        self.ignore_names = tuple(s.lower() for s in ignore_names if s)
        self.drop_sprites = frozenset(s.lower() for s in drop_sprites if s)
        self.drop_images = frozenset(s.upper() for s in drop_images if s)
        self.track_prefix = track_prefix
        self._state_cache: dict[tuple[int, int], list[tuple[int, dict[str, Any]]]] = {}
        self._name_by_key: dict[tuple[Any, ...], str] = {}
        self._used_names: set[str] = set()

    def ignored(self, sprite_name: str) -> bool:
        low = sprite_name.lower()
        return any(token in low for token in self.ignore_names) or low in self.drop_sprites

    def dropped_image(self, image_id: str) -> bool:
        return image_id.upper() in self.drop_images

    def labels(self, sprite: dict[str, Any] | None = None) -> list[Action]:
        s = sprite if sprite is not None else self.main
        frames = s["frame"]
        starts = [(i, f["label"]) for i, f in enumerate(frames) if f.get("label")]
        result: list[Action] = []
        for n, (start, label) in enumerate(starts):
            end = starts[n + 1][0] if n + 1 < len(starts) else len(frames)
            result.append(Action(label, label, start, end))
        return result

    def find_label(self, label: str, sprite: dict[str, Any] | None = None) -> Action:
        for action in self.labels(sprite):
            if action.name == label:
                return action
        raise KeyError(f"label {label!r} not found in {self.path.name}")

    def state_at(self, sprite_index: int, frame_index: int,
                 sprite: dict[str, Any] | None = None) -> list[tuple[int, dict[str, Any]]]:
        """Replay remove/append/change from frame 0 up to frame_index."""
        cache_key = (sprite_index, frame_index)
        if cache_key in self._state_cache:
            return self._state_cache[cache_key]
        target = sprite if sprite is not None else self.sprites[sprite_index]
        frames = target["frame"]
        fi = max(0, min(frame_index, len(frames) - 1))
        state: dict[int, dict[str, Any]] = {}
        for tick, frame in enumerate(frames[:fi + 1]):
            for index in frame.get("remove", []):
                state.pop(int(index), None)
            for item in frame.get("append", []):
                state[int(item["index"])] = {
                    "resource": int(item["resource"]),
                    "is_sprite": bool(item["sprite"]),
                    "mat": IDENTITY,
                    "color": None,
                    "sprite_frame": int(item.get("preload_frame") or 0),
                    "time_scale": float(item.get("time_scale", 1.0)),
                    "start": tick,
                }
            for item in frame.get("change", []):
                entry = state.get(int(item["index"]))
                if entry is None:
                    continue
                if item.get("transform") is not None:
                    entry["mat"] = pam_transform(item["transform"])
                # color: null means keep the previous frame's colour/alpha.
                if item.get("color") is not None:
                    entry["color"] = item["color"]
                # Sen emits zero even for transform-only changes. Preserve the
                # append clock (including fractional time_scale) in that case.
                seek = int(item.get("sprite_frame_number") or 0)
                if entry["is_sprite"] and seek > 0:
                    entry["sprite_frame"] = seek
                    entry["start"] = tick
        # Advance a nested instance on parent ticks without an explicit seek.
        # Never share a clock between two append indices of the same sprite.
        for entry in state.values():
            if entry["is_sprite"]:
                child = self.sprites[entry["resource"]]
                area = child.get("work_area") or {}
                start = area.get("start", 0)
                duration = area.get("duration") or len(child["frame"])
                elapsed = math.floor((fi - entry["start"]) * entry["time_scale"])
                entry["sprite_frame"] = start + (entry["sprite_frame"] + elapsed) % duration
        ordered = [(idx, state[idx]) for idx in sorted(state)]
        self._state_cache[cache_key] = ordered
        return ordered

    def _track_name(self, leaf: Leaf) -> str:
        image_tag = re.sub(r"^IMAGE_", "", leaf.image_id)
        image_tag = re.sub(r"[^A-Za-z0-9_]+", "_", image_tag).strip("_")
        sprite_tag = re.sub(r"[^A-Za-z0-9_]+", "_", leaf.sprite_name).strip("_")
        path_tag = "_".join(str(v) for v in leaf.key)
        base = f"{self.track_prefix}{sprite_tag}_{image_tag}_{path_tag}"
        name = base
        suffix = 2
        while name in self._used_names:
            name = f"{base}_{suffix}"
            suffix += 1
        self._used_names.add(name)
        return name

    def flatten(self, sprite_index: int, frame_index: int,
                sprite: dict[str, Any] | None = None,
                parent: Mat = IDENTITY, alpha: float = 1.0,
                prefix: tuple[Any, ...] | None = None) -> list[Leaf]:
        """Recursively expand nested sprites into visible image leaves."""
        target = sprite if sprite is not None else self.sprites[sprite_index]
        if sprite_index >= 0 and self.ignored(target.get("name", "")):
            return []
        if prefix is None:
            prefix = ("main",)
        result: list[Leaf] = []
        for index, entry in self.state_at(sprite_index, frame_index, target):
            matrix = mat_mul(parent, entry["mat"])
            colour = entry["color"]
            layer_alpha = alpha * (float(colour[3]) if colour else 1.0)
            key = prefix + (index,)
            if entry["is_sprite"]:
                child_index = entry["resource"]
                child = self.sprites[child_index]
                result.extend(self.flatten(
                    child_index, entry["sprite_frame"], child, matrix, layer_alpha, key))
            else:
                image = self.images[entry["resource"]]
                if self.dropped_image(image["id"]):
                    continue
                leaf = Leaf(
                    key=key,
                    track_name="",
                    image_id=image["id"],
                    mat=mat_mul(matrix, pam_transform(image.get("transform"))),
                    alpha=layer_alpha,
                    sprite_name=target.get("name", ""),
                )
                if key not in self._name_by_key:
                    self._name_by_key[key] = self._track_name(leaf)
                leaf.track_name = self._name_by_key[key]
                result.append(leaf)
        return result


# --------------------------------------------------------------------------- #
# Atlas splitting
# --------------------------------------------------------------------------- #
def load_slice_map(resources_path: Path, group_id: str, atlas_id: str | None = None,
                   atlas_png: Path | None = None, work: Path | None = None) -> dict[str, dict[str, Any]]:
    data = json.loads(resources_path.read_text(encoding="utf-8-sig"))
    group = next((g for g in data["groups"] if g.get("id") == group_id), None)
    if group is None:
        raise KeyError(f"resource group {group_id!r} not found in {resources_path.name}")
    resources = group.get("resources", [])
    atlases = {r["id"]: r for r in resources if r.get("atlas") is True}
    if atlas_id and atlas_id not in atlases:
        raise KeyError(f"{group_id}: unknown atlas {atlas_id}")
    if atlas_png and not atlas_id:
        if len(atlases) != 1:
            raise ValueError("use --atlas-id with --atlas-png for a multi-atlas group")
        atlas_id = next(iter(atlases))

    work = work or resources_path.parent
    pngs = {p.name.casefold(): p for p in work.iterdir() if p.suffix.lower() == ".png"}
    paths = {}
    for parent, atlas in atlases.items():
        if parent == atlas_id and atlas_png:
            paths[parent] = work / atlas_png
            continue
        path = atlas.get("path") or ""
        name = path[-1] if isinstance(path, list) else path.replace("\\", "/").split("/")[-1]
        names = [name, parent.removeprefix("ATLASIMAGE_ATLAS_"), parent]
        candidates = [n if n.lower().endswith(".png") else n + ".png" for n in names if n]
        paths[parent] = next((pngs[n.casefold()] for n in candidates if n.casefold() in pngs),
                             work / candidates[0])

    slices = {}
    for res in resources:
        parent = res.get("parent")
        if parent not in paths or not all(k in res for k in ("ax", "ay", "aw", "ah", "id")):
            continue
        if res["id"] in slices:
            raise ValueError(f"{group_id}: duplicate slice {res['id']}")
        slices[res["id"]] = {**res, "atlas_path": paths[parent]}
    if not slices:
        raise ValueError(f"no atlas slices in group {group_id}")
    return slices


def split_atlas(slices: dict[str, dict[str, Any]], images: list[dict[str, Any]],
                out_dir: Path) -> dict[str, Part]:
    from PIL import Image

    parts_dir = out_dir / "parts_2x"
    base_dir = out_dir / "parts_1x"
    parts_dir.mkdir(parents=True, exist_ok=True)
    base_dir.mkdir(parents=True, exist_ok=True)
    parts: dict[str, Part] = {}
    by_parent: dict[str, list[dict[str, Any]]] = {}
    for image in images:
        image_id = image["id"]
        if image_id not in slices:
            raise KeyError(f"{image_id}: not found in atlas slice map")
        by_parent.setdefault(slices[image_id]["parent"], []).append(image)
    for parent, batch in by_parent.items():
        path = slices[batch[0]["id"]]["atlas_path"]
        if not path.is_file():
            raise FileNotFoundError(f"{parent}: missing atlas {path}")
        with Image.open(path) as atlas:
            for image in batch:
                image_id = image["id"]
                entry = slices[image_id]
                ax, ay, aw, ah = int(entry["ax"]), int(entry["ay"]), int(entry["aw"]), int(entry["ah"])
                if min(ax, ay) < 0 or min(aw, ah) <= 0 or ax + aw > atlas.width or ay + ah > atlas.height:
                    raise ValueError(f"{image_id}: slice outside {path}")
                patch = atlas.crop((ax, ay, ax + aw, ay + ah)).convert("RGBA")
                lw = float(image["dimension"]["width"])
                lh = float(image["dimension"]["height"])
                w2 = max(1, round(lw * 2))
                h2 = max(1, round(lh * 2))
                # The 1536 slice is the sharpest source available; resample it to the
                # exact 2x physical / 1x logical sizes the engine's HD loader expects.
                physical = patch.resize((w2, h2), Image.Resampling.LANCZOS)
                logical = patch.resize((max(1, round(lw)), max(1, round(lh))), Image.Resampling.LANCZOS)
                path_2x = parts_dir / f"{image_id}.png"
                path_1x = base_dir / f"{image_id}.png"
                physical.save(path_2x)
                logical.save(path_1x)
                bbox = logical.getchannel("A").getbbox() or (0, 0, logical.width, logical.height)
                parts[image_id] = Part(
                    image_id=image_id,
                    logical_w=lw,
                    logical_h=lh,
                    path_1x=path_1x,
                    path_2x=path_2x,
                    alpha_bbox=(float(bbox[0]), float(bbox[1]), float(bbox[2]), float(bbox[3])),
                )
    return parts


def leaves_bbox(leaves: list[Leaf], parts: dict[str, Part]) -> tuple[float, float, float, float]:
    xs: list[float] = []
    ys: list[float] = []
    for leaf in leaves:
        part = parts.get(leaf.image_id)
        if part is None or leaf.alpha <= 0.001:
            continue
        x0, y0, x1, y1 = part.alpha_bbox
        for px, py in ((x0, y0), (x1, y0), (x0, y1), (x1, y1)):
            x, y = mat_apply(leaf.mat, px, py)
            xs.append(x)
            ys.append(y)
    if not xs:
        raise ValueError("no visible leaves to measure")
    return min(xs), min(ys), max(xs), max(ys)


def global_matrix(scale: float, anchor: tuple[float, float]) -> Mat:
    return mat_mul(mat_translate(-anchor[0] * scale, -anchor[1] * scale), mat_scale(scale))


# --------------------------------------------------------------------------- #
# .reanim writing
# --------------------------------------------------------------------------- #
def fmt(value: float) -> str:
    text = format(float(value), ".6g")
    return "0" if text == "-0" else text


def write_reanim(path: Path, fps: float, tracks: dict[str, list[Leaf | None]],
                 parts: dict[str, Part], scale: float,
                 anchor: tuple[float, float]) -> float:
    """Write a .reanim fragment and return the max matrix reconstruction error."""
    world = global_matrix(scale, anchor)
    lines = ["<fps>" + fmt(fps) + "</fps>"]
    max_error = 0.0
    # Depth is determined by the PAM display-list indices, never by sprite name.
    for name in sorted(tracks, key=lambda n: next(v.key for v in tracks[n] if v is not None)):
        column = tracks[name]
        lines.append("<track>")
        lines.append("<name>" + escape(name) + "</name>")
        if all(lf is None or not lf.image_id for lf in column):
            for leaf in column:
                lines.append("<t><f>-1</f></t>" if leaf is None else "<t><f>0</f></t>")
            lines.append("</track>")
            continue
        previous: dict[str, Any] = {}
        previous_hidden = True
        for index, leaf in enumerate(column):
            if leaf is None:
                # f = -1 hides the track; other fields keep inheriting.
                lines.append("<t><f>-1</f></t>")
                previous_hidden = True
                continue
            matrix = mat_mul(world, leaf.mat)
            fields = decompose_matrix(
                matrix,
                None if previous_hidden else previous.get("kx"),
                None if previous_hidden else previous.get("ky"),
            )
            fields["f"] = 0.0
            fields["a"] = min(1.0, max(0.0, leaf.alpha))
            if leaf.image_id:
                fields["i"] = leaf.image_id
            rebuilt = compose_matrix(fields)
            error = max(abs(rebuilt[k] - matrix[k]) for k in range(6))
            max_error = max(max_error, error)
            if index == 0 or previous_hidden:
                emit = dict(fields)
            else:
                emit = {}
                for field in FIELD_ORDER:
                    if field not in fields:
                        continue
                    old = previous.get(field)
                    new = fields[field]
                    if old is None or (isinstance(new, str) and old != new) or (
                        isinstance(new, float) and abs(old - new) > 1e-6
                    ):
                        emit[field] = new
            body = "".join(f"<{k}>{escape(str(v)) if k == 'i' else fmt(v)}</{k}>"
                           for k, v in emit.items())
            lines.append(f"<t>{body}</t>")
            previous = fields
            previous_hidden = False
        lines.append("</track>")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    return max_error


def build_columns(doc: PamDocument, action: Action, columns: dict[str, list[Leaf | None]],
                  total_frames: int, offset: int, name_prefix: str = "") -> None:
    """Append one action's layers into a shared track table.

    A PvZ reanim definition holds all tracks in one frame-indexed table; the
    game picks the usable range with SetFramesForLayer / SetFramesForTrack.
    """
    for index in range(action.frame_count):
        for leaf in doc.flatten(-1, action.start + index, doc.main):
            name = f"{name_prefix}{leaf.track_name}" if name_prefix else leaf.track_name
            column = columns.setdefault(name, [None] * total_frames)
            column[offset + index] = leaf


def build_pooled_columns(
    doc: PamDocument,
    action_specs: list[tuple[str, Action, int]],
    total_frames: int,
    drop_sprites: tuple[str, ...] = (),
    drop_images: tuple[str, ...] = (),
    gap: int = 1,
) -> tuple[dict[str, list[Leaf | None]], dict[str, Any]]:
    """Lossless Z-order-safe & interpolation-safe Track Pooling with cross-action overlay."""
    drop_sp_set = {s.lower() for s in drop_sprites}
    drop_img_set = {s.upper() for s in drop_images}

    per_action_tracks: list[tuple[str, int, int, list[dict[str, Any]]]] = []
    stats: dict[str, Any] = {"per_action": {}, "gap": gap}

    for track_label, action, offset in action_specs:
        frame_leaves: list[list[Leaf]] = []
        for fi in range(action.frame_count):
            raw = doc.flatten(-1, action.start + fi, doc.main)
            vis = [
                lf for lf in raw
                if lf.alpha > 0.001
                and abs(lf.mat[0] * lf.mat[3] - lf.mat[1] * lf.mat[2]) > 1e-12
                and lf.sprite_name.lower() not in drop_sp_set
                and lf.image_id.upper() not in drop_img_set
            ]
            frame_leaves.append(vis)

        runs: list[dict[str, Any]] = []
        active: dict[tuple[Any, ...], int] = {}
        for fi, vis in enumerate(frame_leaves):
            seen: set[tuple[Any, ...]] = set()
            for lf in vis:
                seen.add(lf.key)
                if lf.key in active:
                    r = runs[active[lf.key]]
                    r["end"] = fi
                    r["frames"][fi] = lf
                else:
                    runs.append({
                        "key": lf.key, "img": lf.image_id, "sprite": lf.sprite_name,
                        "start": fi, "end": fi, "frames": {fi: lf},
                    })
                    active[lf.key] = len(runs) - 1
            for k in list(active):
                if k not in seen:
                    del active[k]

        runs.sort(key=lambda r: (r["key"], r["start"]))
        tracks: list[dict[str, Any]] = []
        for r in runs:
            max_lt = -1
            min_gt = len(tracks)
            for fi in r["frames"]:
                for ti, tr in enumerate(tracks):
                    k2 = tr["occ"].get(fi)
                    if k2 is not None:
                        if k2 < r["key"]:
                            if ti > max_lt:
                                max_lt = ti
                        else:
                            if ti < min_gt:
                                min_gt = ti
            cands: list[tuple[int, int]] = []
            lo_f = max(0, r["start"] - gap)
            hi_f = min(action.frame_count, r["end"] + 1 + gap)
            for ti in range(max_lt + 1, min_gt):
                tr = tracks[ti]
                if all(fi not in tr["occ"] for fi in range(lo_f, hi_f)):
                    cands.append((abs(tr["last_end"] - r["start"]), ti))
            if cands:
                cands.sort()
                ti = cands[0][1]
                tr = tracks[ti]
                tr["runs"].append(r)
                tr["last_end"] = max(tr["last_end"], r["end"])
                for fi, lf in r["frames"].items():
                    tr["occ"][fi] = r["key"]
                    tr["leaves"][fi] = lf
            else:
                if max_lt + 1 > min_gt:
                    raise RuntimeError(f"Z-order cycle in {track_label}")
                tracks.insert(max_lt + 1, {
                    "runs": [r],
                    "occ": {fi: r["key"] for fi in r["frames"]},
                    "leaves": dict(r["frames"]),
                    "last_end": r["end"],
                })

        for fi, vis in enumerate(frame_leaves):
            got = [tr["occ"][fi] for tr in tracks if fi in tr["occ"]]
            exp = [lf.key for lf in vis]
            if got != exp:
                raise RuntimeError(f"Z-order mismatch in {track_label} frame {fi}")
        for ti, tr in enumerate(tracks):
            sorted_runs = sorted(tr["runs"], key=lambda x: x["start"])
            for a, b in zip(sorted_runs, sorted_runs[1:]):
                if b["start"] - a["end"] <= gap:
                    raise RuntimeError(f"Gap violation in {track_label} track {ti}: {a['end']} -> {b['start']}")

        peak = max((len(v) for v in frame_leaves), default=0)
        stats["per_action"][action.name] = {
            "track_label": track_label,
            "frames": action.frame_count,
            "peak_visible": peak,
            "runs": len(runs),
            "pooled_tracks": len(tracks),
        }
        per_action_tracks.append((track_label, offset, action.frame_count, tracks))

    max_visual = max((len(t) for _, _, _, t in per_action_tracks), default=0)
    columns: dict[str, list[Leaf | None]] = {}
    for slot in range(max_visual):
        tname = f"pool_{slot:03d}"
        col: list[Leaf | None] = [None] * total_frames
        for _, offset, _, tracks in per_action_tracks:
            if slot < len(tracks):
                for fi, lf in tracks[slot]["leaves"].items():
                    col[offset + fi] = Leaf((slot,), tname, lf.image_id, lf.mat, lf.alpha, lf.sprite_name)
        columns[tname] = col

    for cidx, (track_label, offset, fcnt, _) in enumerate(per_action_tracks):
        col = [None] * total_frames
        for fi in range(fcnt):
            col[offset + fi] = Leaf((100000 + cidx,), track_label, "", IDENTITY, 1.0, track_label)
        columns[track_label] = col

    stats["visual_tracks"] = max_visual
    stats["control_tracks"] = len(per_action_tracks)
    stats["total_tracks"] = len(columns)
    return columns, stats


# --------------------------------------------------------------------------- #
# .reanim reader used by the preview renderer
# --------------------------------------------------------------------------- #
@dataclass
class ParsedFrame:
    x: float = 0.0
    y: float = 0.0
    sx: float = 1.0
    sy: float = 1.0
    kx: float = 0.0
    ky: float = 0.0
    f: float = 0.0
    a: float = 1.0
    i: str = ""

    def copy(self) -> "ParsedFrame":
        return ParsedFrame(**self.__dict__)


@dataclass
class ParsedReanim:
    fps: float
    tracks: dict[str, list[ParsedFrame]]


def read_reanim(path: Path) -> ParsedReanim:
    """Read back the generated XML, applying the same inheritance as the engine."""
    from xml.etree import ElementTree

    text = path.read_text(encoding="utf-8")
    root = ElementTree.fromstring("<reanimroot>\n" + text + "\n</reanimroot>")
    fps_node = root.find("fps")
    fps = float(fps_node.text) if fps_node is not None and fps_node.text else 12.0
    tracks: dict[str, list[ParsedFrame]] = {}
    for track in root.findall("track"):
        name_node = track.find("name")
        name = name_node.text if name_node is not None and name_node.text else ""
        frames: list[ParsedFrame] = []
        current = ParsedFrame()
        for node in track.findall("t"):
            frame = current.copy()
            for field in FIELD_ORDER:
                child = node.find(field)
                if child is None or child.text is None:
                    continue
                value: Any = child.text
                if field != "i":
                    value = float(value)
                setattr(frame, field, value)
            # Fields omitted in the XML inherit the previous frame.
            current = frame
            frames.append(frame.copy())
        tracks[name] = frames
    return ParsedReanim(fps=fps, tracks=tracks)


# --------------------------------------------------------------------------- #
# Preview rendering (reads the .reanim back; never touches the source PAM)
# --------------------------------------------------------------------------- #
def render_frame(defn: ParsedReanim, frame_index: int, parts: dict[str, Part],
                 width: int, height: int, origin: tuple[float, float],
                 supersample: int = 3, show_grid: bool = True):
    from PIL import Image, ImageDraw

    canvas = Image.new("RGBA", (width * supersample, height * supersample),
                       (255, 255, 255, 255) if show_grid else (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    ox, oy = origin
    if show_grid:
        sx = lambda v: int(round(v * supersample))
        rect = [sx(ox - 40), sx(oy - 100), sx(ox + 40), sx(oy)]
        draw.rectangle(rect, outline=(150, 150, 150, 255), width=max(1, supersample))
        draw.line([(sx(ox - 50), sx(oy)), (sx(ox + 50), sx(oy))],
                  fill=(170, 170, 170, 255), width=1)
        draw.line([(sx(ox), sx(oy - 110)), (sx(ox), sx(oy + 10))],
                  fill=(170, 170, 170, 255), width=1)

    for name, frames in defn.tracks.items():
        if not frames:
            continue
        frame = frames[min(frame_index, len(frames) - 1)]
        if frame.f < 0 or frame.a <= 0.001 or not frame.i:
            continue
        part = parts.get(frame.i)
        if part is None:
            raise ValueError(f"Unresolved part {frame.i} on track {name}, frame {frame_index}")
        # Engine matrix from transform fields.
        a, b, c, d = compose_matrix(frame.__dict__)[:4]
        k = supersample / 2.0  # 2x source pixels -> 1x logical -> supersampled
        B = (a * k, b * k, c * k, d * k,
             supersample * (ox + frame.x), supersample * (oy + frame.y))
        if abs(B[0] * B[3] - B[1] * B[2]) < 1e-12:
            # Degenerate zero-area transform (zero scale or 90-degree edge-on shear):
            # rasterizes zero pixels in the engine, so skip instead of inverting.
            continue
        patch = Image.open(part.path_2x).convert("RGBA")
        corners = [mat_apply(B, px, py) for px, py in
                   ((0, 0), (patch.width, 0), (0, patch.height), (patch.width, patch.height))]
        x0 = max(0, math.floor(min(p[0] for p in corners)) - 1)
        y0 = max(0, math.floor(min(p[1] for p in corners)) - 1)
        x1 = min(canvas.width, math.ceil(max(p[0] for p in corners)) + 1)
        y1 = min(canvas.height, math.ceil(max(p[1] for p in corners)) + 1)
        if x1 <= x0 or y1 <= y0:
            continue
        inv = mat_invert(B)
        # Pillow's AFFINE data maps output (bbox-local) coords (x, y) to source
        # coords: u = A*x + C*y + TX, v = B*x + D*y + TY. Our Mat tuple order
        # is (A, B, C, D, TX, TY), hence the index mapping below.
        coeffs = (inv[0], inv[2], inv[4] + inv[0] * x0 + inv[2] * y0,
                  inv[1], inv[3], inv[5] + inv[1] * x0 + inv[3] * y0)
        transformed = patch.transform((x1 - x0, y1 - y0), Image.Transform.AFFINE,
                                      coeffs, resample=Image.Resampling.BICUBIC)
        if frame.a < 0.999:
            alpha = transformed.getchannel("A").point(lambda v: int(v * frame.a))
            transformed.putalpha(alpha)
        canvas.alpha_composite(transformed, (x0, y0))

    if show_grid:
        # Draw the foot-origin cross last so sprites cannot hide it.
        sx = lambda v: int(round(v * supersample))
        cross = 5
        draw.line([(sx(ox - cross), sx(oy)), (sx(ox + cross), sx(oy))],
                  fill=(220, 40, 40, 255), width=max(2, supersample))
        draw.line([(sx(ox), sx(oy - cross)), (sx(ox), sx(oy + cross))],
                  fill=(220, 40, 40, 255), width=max(2, supersample))
    return canvas.resize((width, height), Image.Resampling.LANCZOS)


def frame_count(defn: ParsedReanim) -> int:
    return max((len(frames) for frames in defn.tracks.values()), default=1)


def save_gif(path: Path, defn: ParsedReanim, parts: dict[str, Part],
             width: int, height: int, origin: tuple[float, float],
             supersample: int, start: int = 0, end: int | None = None) -> None:
    from PIL import Image

    end = frame_count(defn) if end is None else end
    frames = [render_frame(defn, i, parts, width, height, origin, supersample, True)
              for i in range(start, end)]
    duration = max(1, round(1000.0 / defn.fps))
    path.parent.mkdir(parents=True, exist_ok=True)
    frames[0].convert("RGB").save(
        path, save_all=True, append_images=[f.convert("RGB") for f in frames[1:]],
        duration=duration, loop=0, disposal=2, optimize=False)


def attack_sheet(path: Path, animation: ParsedReanim, parts: dict[str, Part],
                 start: int, end: int, supersample: int,
                 label: str = "attack") -> list[dict]:
    from PIL import Image, ImageDraw

    cols, width, height = 8, 226, 186
    sheet = Image.new("RGB", (width * cols, height * math.ceil((end-start)/cols)), "#162333")
    draw = ImageDraw.Draw(sheet)
    audit = []
    for index in range(start, end):
        row, col = divmod(index-start, cols)
        x, y = col * width, row * height
        draw.rectangle((x+1, y+1, x+width-2, y+height-2), fill="#344759")
        pose = render_frame(animation, index, parts, width-4, height-24, (100, 137), supersample, False)
        sheet.paste(pose, (x+2, y+2), pose)
        draw.text((x+9, y+height-19), f"{label} {index-start:02}    |    PAM {index:03}", fill="#f0f5fa")
        layers = {name: frames[index].i for name, frames in animation.tracks.items()
                  if frames[index].f >= 0 and frames[index].a > 0 and frames[index].i}
        audit.append({"frame": index, "layers": layers})
    sheet.save(path)
    return audit


def _frame_logical_bbox(defn: ParsedReanim, frame_index: int,
                        parts: dict[str, Part]) -> tuple[float, float, float, float] | None:
    xs: list[float] = []
    ys: list[float] = []
    for name, frames in defn.tracks.items():
        if not frames:
            continue
        frame = frames[min(frame_index, len(frames) - 1)]
        if frame.f < 0 or frame.a <= 0.001 or not frame.i:
            continue
        part = parts.get(frame.i)
        if part is None:
            raise ValueError(f"Unresolved part {frame.i} on track {name}, frame {frame_index}")
        m = compose_matrix(frame.__dict__)
        x0, y0, x1, y1 = part.alpha_bbox
        for px, py in ((x0, y0), (x1, y0), (x0, y1), (x1, y1)):
            x, y = mat_apply(m, px, py)
            xs.append(x)
            ys.append(y)
    if not xs:
        return None
    return min(xs), min(ys), max(xs), max(ys)


def save_seed_icon(path: Path, defn: ParsedReanim, parts: dict[str, Part],
                   supersample: int, frame_start: int = 0,
                   frame_end: int | None = None,
                   preferred_frame: int | None = None) -> None:
    from PIL import Image

    total = frame_count(defn)
    start = max(0, min(frame_start, total - 1))
    end = total if frame_end is None else max(start + 1, min(frame_end, total))

    if preferred_frame is not None:
        if preferred_frame < 0 or preferred_frame >= total:
            raise ValueError(
                f"--seed-icon-frame {preferred_frame} out of range [0, {total - 1}]"
            )
        candidates = [preferred_frame]
    else:
        # Try requested action's frames first (starting at frame_start), then fall
        # back to any remaining frame in the reanim if the entire action is blank.
        candidates = list(range(start, end)) + [
            i for i in range(total) if i < start or i >= end
        ]

    default_size = 260
    default_origin = (default_size / 2.0, default_size * 0.72)
    margin = 16
    max_canvas = 2048

    selected_image = None
    selected_bbox = None
    last_canvas_size = (default_size, default_size)
    saw_touching_full_canvas = False

    for frame_index in candidates:
        logical_bbox = _frame_logical_bbox(defn, frame_index, parts)
        if logical_bbox is None:
            continue
        lx0, ly0, lx1, ly1 = logical_bbox
        # Preserve the exact original 260x260 canvas whenever the artwork sits
        # safely inside it with transparent margin, keeping existing plants
        # pixel-identical.
        ox, oy = default_origin
        fits_default = (
            lx0 + ox >= margin and ly0 + oy >= margin
            and lx1 + ox <= default_size - margin
            and ly1 + oy <= default_size - margin
        )
        if fits_default:
            width = height = default_size
            origin = default_origin
        else:
            width = math.ceil(lx1 - lx0) + 2 * margin
            height = math.ceil(ly1 - ly0) + 2 * margin
            if width > max_canvas or height > max_canvas:
                raise ValueError(
                    f"Expected isolated seed artwork on a transparent canvas "
                    f"(artwork exceeds safe canvas limit: {width}x{height} > {max_canvas}; "
                    f"check --reference-frame / --target-height)"
                )
            width = max(default_size, width)
            height = max(default_size, height)
            origin = ((width - (lx0 + lx1)) / 2.0, (height - (ly0 + ly1)) / 2.0)

        image = render_frame(defn, frame_index, parts, width, height, origin,
                             supersample, False)
        bbox = image.getchannel("A").getbbox()
        last_canvas_size = (width, height)
        if not bbox:
            continue
        if bbox == (0, 0, width, height):
            saw_touching_full_canvas = True
            if preferred_frame is not None:
                break
            continue
        selected_image = image
        selected_bbox = bbox
        break

    if selected_image is None or selected_bbox is None:
        if saw_touching_full_canvas:
            raise ValueError(
                f"Expected isolated seed artwork on a transparent canvas "
                f"(canvas {last_canvas_size[0]}x{last_canvas_size[1]} completely covered)"
            )
        raise ValueError("Expected isolated seed artwork on a transparent canvas")

    image = selected_image.crop(selected_bbox)
    image.thumbnail((110, 110), Image.Resampling.LANCZOS)
    square = Image.new("RGBA", (128, 128))
    square.alpha_composite(image, ((128 - image.width) // 2, (128 - image.height) // 2))
    square.save(path)


# --------------------------------------------------------------------------- #
# CLI
# --------------------------------------------------------------------------- #
def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--work-dir", type=Path, default=Path(os.environ.get("PVZ_WORK_DIR") or "D:/pvz2_work/bloomerang"))
    parser.add_argument("--out-dir", type=Path, default=None,
                        help="defaults to <work-dir>/out")
    parser.add_argument("--resources", default="RESOURCES.json")
    parser.add_argument("--group-id", default="PlantBloomerang_1536")
    parser.add_argument("--atlas-id", help="atlas to override in a multi-atlas group")
    parser.add_argument("--atlas-png", type=Path, help="override PNG for the selected atlas")
    parser.add_argument("--main-pam", default="BLOOMERANG.PAM.json")
    parser.add_argument("--main-reanim", default="Bloomerang.reanim")
    parser.add_argument("--projectile-pam", default="T_BLOOMERANG_PROJECTILE.PAM.json")
    parser.add_argument("--projectile-reanim", default="BloomerangProjectile.reanim")
    parser.add_argument("--hit-pam", default="T_BLOOMERANG_PROJECTILE_HIT.PAM.json")
    parser.add_argument("--hit-reanim", default="BloomerangProjectileHit.reanim")
    parser.add_argument("--idle-label", default="idle")
    parser.add_argument("--attack-label", default="attack")
    parser.add_argument("--aux-label", default="animation",
                        help="label exported for projectile and hit animations")
    parser.add_argument("--idle-track", default="anim_idle")
    parser.add_argument("--attack-track", default="anim_shooting")
    parser.add_argument("--extra-action", action="append", default=None, metavar="PAM_LABEL:REANIM_TRACK",
                        help="repeatable; bake an additional main-PAM label into the SAME main "
                             ".reanim as its own track set, e.g. attack3:anim_uppercut")
    parser.add_argument("--ignore-name", action="append", default=None,
                        help="substring of sprite names to skip (default: custom)")
    parser.add_argument("--no-ignore-names", action="store_true")
    parser.add_argument("--target-height", type=float, default=80.0,
                        help="logical height of the plant body in 800x600 space")
    parser.add_argument("--reference-sprite", default="body",
                        help="sprite name substring used to measure body height/anchor")
    parser.add_argument("--reference-frame", type=int, default=None,
                        help="PAM main-sprite frame index used to measure body height/anchor "
                             "(default: first visible frame of --idle-label)")
    parser.add_argument("--seed-icon-action", default=None,
                        help="action name/label/track used for seed icon "
                             "(default: idle; supports idle, attack, or any --extra-action)")
    parser.add_argument("--seed-icon-frame", type=int, default=None,
                        help="0-based frame offset within --seed-icon-action "
                             "(default: first non-empty frame)")
    parser.add_argument("--supersample", type=int, default=3)
    parser.add_argument("--preview-width", type=int, default=200)
    parser.add_argument("--preview-height", type=int, default=180)
    parser.add_argument("--pool-tracks", action="store_true",
                        help="enable lossless Z-order & interpolation-safe track pooling with cross-action overlay")
    parser.add_argument("--drop-sprite", action="append", default=None,
                        help="repeatable; exact case-insensitive sprite name to drop (also excluded from height/anchor)")
    parser.add_argument("--drop-image", action="append", default=None,
                        help="repeatable; exact case-insensitive image ID to drop (also excluded from height/anchor)")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    preview_prefix = Path(args.main_reanim).stem.lower()
    work = args.work_dir.resolve()
    out = (args.out_dir or work / "out").resolve()
    if work not in out.parents:
        raise ValueError("output directory must be below the work directory")
    ignore: tuple[str, ...] = () if args.no_ignore_names else tuple(
        args.ignore_name if args.ignore_name is not None else ["custom"])

    resources_path = work / args.resources
    for path in (resources_path, work / args.main_pam):
        if not path.is_file():
            raise FileNotFoundError(path)

    drop_sprites = tuple(args.drop_sprite or ())
    drop_images = tuple(args.drop_image or ())
    main_doc = PamDocument(work / args.main_pam, ignore, "",
                           drop_sprites=drop_sprites, drop_images=drop_images)
    slices = load_slice_map(resources_path, args.group_id, args.atlas_id, args.atlas_png, work)
    images = list(main_doc.images)
    aux_docs: list[tuple[PamDocument, str, str]] = []
    for pam_name, reanim_name in ((args.projectile_pam, args.projectile_reanim),
                                  (args.hit_pam, args.hit_reanim)):
        path = work / pam_name
        if path.is_file():
            prefix = re.sub(r"[^A-Za-z0-9_]", "_", Path(reanim_name).stem) + "_"
            aux_docs.append((PamDocument(path, ignore, prefix,
                                         drop_sprites=drop_sprites, drop_images=drop_images),
                             pam_name, reanim_name))
            images.extend(aux_docs[-1][0].images)

    print("[1/5] Splitting atlas ...")
    parts = split_atlas(slices, images, out)
    print(f"      {len(parts)} part images -> {out / 'parts_2x'}")

    all_labels = main_doc.labels()
    print("[2/5] Detected labels in " + args.main_pam)
    for action in all_labels:
        print(f"      {action.name:<20} frames {action.start:>3}-{action.end - 1:>3} "
              f"({action.frame_count:>3} frames, {action.frame_count / main_doc.fps:.3f}s)")
    for doc, name, _ in aux_docs:
        print(f"      [{name}] fps={doc.fps:g}")
        for action in doc.labels():
            print(f"        {action.name:<18} frames {action.start:>3}-{action.end - 1:>3} "
                  f"({action.frame_count:>3} frames, {action.frame_count / doc.fps:.3f}s)")

    reanim_dir = out / "reanim"
    idle = main_doc.find_label(args.idle_label)
    attack = main_doc.find_label(args.attack_label)

    if args.reference_frame is not None:
        reference_frame = args.reference_frame
        reference_leaves = main_doc.flatten(-1, reference_frame, main_doc.main)
    else:
        reference_frame = idle.start
        reference_leaves = []
        for fi in range(idle.start, idle.end):
            candidate = main_doc.flatten(-1, fi, main_doc.main)
            if any(leaf.alpha > 0.001 and leaf.image_id in parts for leaf in candidate):
                reference_frame = fi
                reference_leaves = candidate
                break
        if not reference_leaves:
            reference_leaves = main_doc.flatten(-1, idle.start, main_doc.main)

    if args.reference_sprite:
        focused = [leaf for leaf in reference_leaves
                   if args.reference_sprite.lower() in leaf.sprite_name.lower()
                   and leaf.alpha > 0.001 and leaf.image_id in parts]
        if focused:
            reference_leaves = focused
    bbox = leaves_bbox(reference_leaves, parts)
    reference_height = max(1.0, bbox[3] - bbox[1])
    scale = args.target_height / reference_height
    anchor = ((bbox[0] + bbox[2]) / 2.0, bbox[3])
    print(f"[3/5] Layout: reference frame {reference_frame} height {reference_height:.2f} PAM units -> "
          f"{args.target_height:g} logical px, scale={scale:.6f}, "
          f"foot anchor=({anchor[0]:.2f}, {anchor[1]:.2f})")

    main_total = idle.frame_count + attack.frame_count

    # Optional extra actions are appended to the SAME main .reanim timeline.
    # Each gets its own prefixed track set; write_reanim already emits f=-1 for
    # every frame a track does not own, which is the on/off switch the engine
    # uses to select a single action. With no --extra-action this block is a
    # no-op and total_frames == main_total, preserving byte-identical output.
    extras: list[tuple[str, str, Action]] = []  # (pam_label, reanim_track, action)
    if args.extra_action:
        seen_labels: set[str] = set()
        seen_tracks: set[str] = set()
        for spec in args.extra_action:
            if ":" not in spec:
                raise ValueError(f"--extra-action expects PAM_LABEL:REANIM_TRACK, got {spec!r}")
            pam_label, reanim_track = (part.strip() for part in spec.split(":", 1))
            if not pam_label or not reanim_track:
                raise ValueError(f"--extra-action has an empty label or track: {spec!r}")
            if pam_label in seen_labels:
                raise ValueError(f"duplicate --extra-action PAM label: {pam_label}")
            if reanim_track in seen_tracks:
                raise ValueError(f"duplicate --extra-action track: {reanim_track}")
            seen_labels.add(pam_label)
            seen_tracks.add(reanim_track)
            extras.append((pam_label, reanim_track, main_doc.find_label(pam_label)))

    extra_offsets: list[tuple[str, str, int, int]] = []  # (label, track, start, end)
    total_frames = main_total + sum(action.frame_count for _, _, action in extras)
    main_columns: dict[str, list[Leaf | None]] = {}
    pool_stats: dict[str, Any] | None = None
    cursor = main_total
    for pam_label, reanim_track, action in extras:
        extra_offsets.append((pam_label, reanim_track, cursor, cursor + action.frame_count))
        cursor += action.frame_count
    if args.pool_tracks:
        action_specs = [
            (args.idle_track, idle, 0),
            (args.attack_track, attack, idle.frame_count),
        ] + [
            (reanim_track, action, start)
            for (_, reanim_track, action), (_, _, start, _) in zip(extras, extra_offsets)
        ]
        main_columns, pool_stats = build_pooled_columns(
            main_doc, action_specs, total_frames, gap=1,
        )
        print(f"      [POOL] visual={pool_stats['visual_tracks']} + "
              f"ctrl={pool_stats['control_tracks']} = {pool_stats['total_tracks']} tracks")
    else:
        build_columns(main_doc, idle, main_columns, total_frames, 0, args.idle_track + "_")
        build_columns(main_doc, attack, main_columns, total_frames,
                      idle.frame_count, args.attack_track + "_")
        for (pam_label, reanim_track, action), (_, _, start, _) in zip(extras, extra_offsets):
            build_columns(main_doc, action, main_columns, total_frames,
                          start, reanim_track + "_")
    main_path = reanim_dir / args.main_reanim
    max_error = write_reanim(main_path, main_doc.fps, main_columns, parts, scale, anchor)
    main_reanim = read_reanim(main_path)
    print(f"      {args.idle_track}: frames 0-{idle.frame_count - 1}, "
          f"{args.attack_track}: frames {idle.frame_count}-{main_total - 1} "
          f"-> {main_path.name} ({len(main_columns)} tracks)")
    for pam_label, reanim_track, start, end in extra_offsets:
        print(f"      {reanim_track} [{pam_label}]: frames {start}-{end - 1} "
              f"({end - start} frames) -> {main_path.name}")

    reanim_entries: list[tuple[str, Path]] = [("main", main_path)]
    preview_entries: dict[str, tuple[ParsedReanim, int, int]] = {
        "idle": (main_reanim, 0, idle.frame_count),
        "attack": (main_reanim, idle.frame_count, main_total),
    }
    for doc, _, reanim_name in aux_docs:
        aux_anchor = (doc.position["x"] + doc.size["width"] / 2.0,
                      doc.position["y"] + doc.size["height"] / 2.0)
        action = doc.find_label(args.aux_label)
        columns: dict[str, list[Leaf | None]] = {}
        build_columns(doc, action, columns, action.frame_count, 0, "")
        path = reanim_dir / reanim_name
        error = write_reanim(path, doc.fps, columns, parts, scale, aux_anchor)
        max_error = max(max_error, error)
        reanim_entries.append((reanim_name, path))
        preview_entries[reanim_name] = (read_reanim(path), 0, action.frame_count)
        print(f"      {reanim_name}: {action.frame_count} frames -> {path.name}")

    print(f"      max matrix reconstruction error = {max_error:.3e}")

    print("[4/5] Rendering previews by re-reading generated .reanim files ...")
    preview = out / "preview"
    origin = (args.preview_width / 2.0, args.preview_height * 2.0 / 3.0)
    preview_jobs = [
        (f"{preview_prefix}_idle.gif", "idle"),
        (f"{preview_prefix}_attack.gif", "attack"),
        (f"{preview_prefix}_projectile.gif", args.projectile_reanim),
    ]
    produced_previews: list[Path] = []
    for filename, key in preview_jobs:
        entry = preview_entries.get(key)
        if entry is None:
            continue
        path = preview / filename
        save_gif(path, entry[0], parts, args.preview_width, args.preview_height,
                 origin, args.supersample, entry[1], entry[2])
        produced_previews.append(path)
        print(f"      {path}")
    sheet = preview / f"{preview_prefix}_attack_sheet.png"
    audit = attack_sheet(sheet, main_reanim, parts, idle.frame_count, main_total, args.supersample)
    produced_previews.append(sheet)
    # One GIF + one frame sheet per extra track, rendered by re-reading the
    # very same main .reanim (which already carries the f=-1 on/off frames).
    extra_reports: list[dict] = []
    for pam_label, reanim_track, start, end in extra_offsets:
        egif = preview / f"{preview_prefix}_{reanim_track}.gif"
        esheet = preview / f"{preview_prefix}_{reanim_track}_sheet.png"
        save_gif(egif, main_reanim, parts, args.preview_width, args.preview_height,
                 origin, args.supersample, start, end)
        produced_previews.append(egif)
        print(f"      {egif}")
        eaudit = attack_sheet(esheet, main_reanim, parts, start, end,
                              args.supersample, label=reanim_track)
        produced_previews.append(esheet)
        print(f"      {esheet}")
        extra_reports.append({"pam_label": pam_label, "reanim_track": reanim_track,
                              "start": start, "end": end,
                              "gif": str(egif), "sheet": str(esheet),
                              "frame_audit": eaudit})
    seed = preview / f"{preview_prefix}_seed_icon_2x.png"
    seed_action_spans: dict[str, tuple[int, int]] = {
        args.attack_label: (idle.frame_count, main_total),
        args.attack_track: (idle.frame_count, main_total),
        "attack": (idle.frame_count, main_total),
        args.idle_label: (0, idle.frame_count),
        args.idle_track: (0, idle.frame_count),
        "idle": (0, idle.frame_count),
    }
    for pam_label, reanim_track, start, end in extra_offsets:
        seed_action_spans[pam_label] = (start, end)
        seed_action_spans[reanim_track] = (start, end)
    if args.seed_icon_action is None:
        seed_start, seed_end = 0, idle.frame_count
    else:
        if args.seed_icon_action not in seed_action_spans:
            raise KeyError(
                f"--seed-icon-action {args.seed_icon_action!r} not in exported actions: "
                f"{sorted(seed_action_spans)}"
            )
        seed_start, seed_end = seed_action_spans[args.seed_icon_action]
    if args.seed_icon_frame is None:
        seed_preferred = None
    else:
        span_len = seed_end - seed_start
        if args.seed_icon_frame < 0 or args.seed_icon_frame >= span_len:
            raise ValueError(
                f"--seed-icon-frame {args.seed_icon_frame} out of range [0, {span_len - 1}] "
                f"for action {args.seed_icon_action or 'idle'!r}"
            )
        seed_preferred = seed_start + args.seed_icon_frame
    save_seed_icon(seed, main_reanim, parts, args.supersample,
                   frame_start=seed_start, frame_end=seed_end,
                   preferred_frame=seed_preferred)
    print(f"      {seed}")

    report = {
        "work_dir": str(work),
        "out_dir": str(out),
        "atlas_group": args.group_id,
        "part_count": len(parts),
        "attack_audit": audit,
        "label_intervals": {
            "main": [a.__dict__ for a in all_labels],
            "auxiliary": {
                name: [a.__dict__ for a in doc.labels()]
                for doc, name, _ in aux_docs
            },
        },
        "scale": scale,
        "anchor_pam": list(anchor),
        "reference_frame_pam": reference_frame,
        "reference_height_pam": reference_height,
        "max_matrix_reconstruction_error": max_error,
        "fps": {"main": main_doc.fps, **{name: doc.fps for doc, name, _ in aux_docs}},
        "reanim_files": [str(path) for _, path in reanim_entries],
        "preview_files": [str(p) for p in produced_previews] + [str(seed)],
    }
    if pool_stats is not None:
        report["pool_stats"] = pool_stats
    if extra_reports:
        report["extra_actions"] = extra_reports
        report["extra_total_frames"] = total_frames
    report_path = out / "conversion_report.json"
    report_path.write_text(json.dumps(report, ensure_ascii=False, indent=2),
                           encoding="utf-8", newline="\n")
    print(f"[5/5] Report: {report_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
