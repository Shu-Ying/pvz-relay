"""Extract plant WEMs from unpacked Wwise banks (Python 3.10+).

Run with --help for inputs. Each event gets one WAV per media ID.
index.csv keeps separate rows for different actions and HIRC paths.
Control actions describe references, not playback triggers.
"""

import argparse
import csv
import json
import mmap
import os
import re
import shutil
import subprocess
import sys
import tempfile
import wave
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path


VGMSTREAM = Path(
    os.environ.get("PVZ_VGMSTREAM_CLI")
    or shutil.which("vgmstream-cli")
    or r"D:\pvz2_work\win-x64\thirdapp\vgmstream\vgmstream-cli.exe"
)
REPO = Path(__file__).resolve().parents[2]
CONTAINERS = {
    "sound_playlist_container": "playlist",
    "sound_switch_container": "switch",
    "sound_blend_container": "layer",
    "sound_layer_container": "layer",
    "actor_mixer": "actor_mixer",
}
TOKEN = re.compile(rb"(?:Play|SFX)_[A-Za-z0-9_]+", re.I)


def fnv1(name: str) -> int:
    result = 2166136261
    for byte in name.lower().encode("utf-8"):
        result = ((result * 16777619) ^ byte) & 0xFFFFFFFF
    return result


def extra_names(root: Path):
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        try:
            # Search binary packets as well as text without splitting identifiers.
            with path.open("rb") as stream:
                if not path.stat().st_size:
                    continue
                with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
                    for match in TOKEN.finditer(data):
                        yield match[0].decode("ascii")
        except OSError as exc:
            print(f"Warning: {exc}", file=sys.stderr)


def templates(bank: Path):
    raw = re.sub(r"^PLANT_", "", bank.stem, flags=re.I)
    words = re.findall(r"[a-zA-Z0-9]+", raw)
    suffixes = """
        Attack Fire Shoot Throw Impact Hit PF PlantFood Idle Freeze Explode
        Launch Return Catch Boomerang Projectile Projectile_Hit Attack_Start
        Attack_End Attack_Loop Attack_Impact Attack_Hit Special Power PowerUp
        Plant_Food PlantFood_Attack PlantFood_Fire PlantFood_Start PlantFood_End
        PF_Attack PF_Fire PF_Start PF_End Plant Planted Place Spawn Grow Ready
        Charge Windup Release Loop Start End Death Die Hurt Eat Explosion
    """.split()
    for plant in dict.fromkeys(("_".join(words).title(), "".join(words).title())):
        if not plant:
            continue
        for prefix in ("Play_Plant_", "Play_", "SFX_Plant_", "SFX_",
                       "Play_SFX_Plant_", "Play_SFX_", "Play_Plants_"):
            yield prefix + plant
            for suffix in suffixes:
                yield f"{prefix}{plant}_{suffix}"


def lookup_names(bank, extra, event_ids):
    # Prefer spelling from assets. Keep distinct colliding candidates in CSV.
    matches = defaultdict(dict)
    for source in (extra_names(extra) if extra else (), templates(bank)):
        for name in source:
            key = fnv1(name)
            if key in event_ids:
                matches[key].setdefault(name.lower(), name)
    return {key: list(names.values()) for key, names in matches.items()}


@dataclass(frozen=True)
class Route:
    event: int | None
    action: int | None
    operation: str
    containers: tuple[int, ...]
    sound: int | None


class Hierarchy:
    def __init__(self, nodes):
        self.values = {}
        self.types = {}
        self.sounds = defaultdict(list)
        self.children = {}
        self.groups = {}
        for node in nodes:
            key, kind, value = int(node["id"]), node["type"], node["value"]
            if key in self.values:
                raise ValueError(f"Duplicate HIRC ID {key}")
            self.values[key] = value
            self.types[key] = kind
            if kind in CONTAINERS or kind == "event":
                self.children[key] = tuple(map(int, value.get("child") or []))
            elif kind == "sound":
                source = value["source"]
                media = source.get("resource") or source.get("media_id") or source.get("source")
                if media:
                    self.sounds[int(media)].append(key)

    def label(self, key):
        kind = CONTAINERS[self.types[key]]
        if kind == "playlist":
            settings = self.values[key].get("playback_setting") or {}
            kind = settings.get("type", kind)
        return f"{kind}#{key}"

    def reverse_index(self, wanted):
        parents = defaultdict(list)
        actions = defaultdict(list)
        for key, children in self.children.items():
            if self.types[key] == "event":
                for action in children:
                    if self.types.get(action) != "event_action":
                        continue
                    value = self.values[action]
                    operation = (value.get("property") or {}).get("type", "unknown")
                    actions[int(value["target"])].append((key, action, operation))
            else:
                for child in children:
                    parents[child].append(key)

        index = defaultdict(list)
        # Walk upward from each Sound, retaining shared subtrees and direct targets.
        for media in wanted:
            for sound in self.sounds[media]:
                pending = [(sound, ())]
                found = False
                while pending:
                    key, path = pending.pop()
                    for event, action, op in actions[key]:
                        index[media].append(Route(event, action, op, path, sound))
                        found = True
                    for parent in parents[key]:
                        if parent not in path:
                            pending.append((parent, (parent,) + path))
                if not found:
                    index[media].append(Route(None, None, "", (), sound))
            if not index[media]:
                index[media].append(Route(None, None, "", (), None))
        return index

    def group(self, route, media):
        # A direct Sound target can still belong to a playlist in the bank.
        parent = route.containers[-1] if route.containers else int(
            self.values.get(route.sound, {}).get("parent") or 0
        )
        if self.types.get(parent) not in CONTAINERS or self.types[parent] == "actor_mixer":
            return "", []
        if parent not in self.groups:
            seen = set()
            pending = [parent]
            while pending:
                key = pending.pop()
                if key not in seen:
                    seen.add(key)
                    pending.extend(self.children.get(key, ()))
            self.groups[parent] = sorted(
                mid for mid, sounds in self.sounds.items() if not seen.isdisjoint(sounds)
            )
        return self.label(parent), [mid for mid in self.groups[parent] if mid != media]


def decode(cli, wem, wav):
    if not wem.is_file():
        raise FileNotFoundError(f"Missing {wem}")
    result = subprocess.run(
        [str(cli), "-o", str(wav), str(wem)], cwd=wav.parent,
        capture_output=True, text=True, errors="replace",
    )
    if result.returncode or not wav.is_file():
        detail = (result.stderr or result.stdout).strip()
        raise ValueError(f"vgmstream exit {result.returncode}: {detail}")
    with wave.open(str(wav), "rb") as audio:
        frames, rate = audio.getnframes(), audio.getframerate()
        if frames <= 0 or rate <= 0:
            raise ValueError("Invalid WAV duration")
        return frames, rate


def external(path):
    path = path.resolve()
    if path.is_relative_to(REPO):
        raise ValueError(f"Output must be outside {REPO}: {path}")
    return path


def extract(args):
    out = external(args.out_dir)
    bank = args.plant_bnk_dir.resolve()
    cli = args.vgmstream.resolve()
    if not cli.is_file():
        raise FileNotFoundError(f"Missing vgmstream CLI: {cli}")
    if args.extra_strings_dir and not args.extra_strings_dir.is_dir():
        raise NotADirectoryError(str(args.extra_strings_dir))
    with (bank / "data.json").open(encoding="utf-8-sig") as stream:
        media_ids = sorted(set(map(int, json.load(stream)["media"])))
    with args.global_bnk_json.open(encoding="utf-8-sig") as stream:
        nodes = json.load(stream)["hierarchy"]
    if not media_ids or not nodes:
        raise ValueError("Expected non-empty plant media and global hierarchy")
    graph = Hierarchy(nodes)
    if not graph.sounds:
        raise ValueError("No Sound media IDs found in the global hierarchy")
    index = graph.reverse_index(media_ids)
    events = {r.event for routes in index.values() for r in routes if r.event is not None}
    names = lookup_names(bank, args.extra_strings_dir, events)
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    failed = set()
    with tempfile.TemporaryDirectory(dir=out) as temp:
        for mid in media_ids:
            wav = Path(temp) / f"{mid}.wav"
            frames = rate = duration = error = ""
            try:
                frames, rate = decode(cli, bank / "media" / f"{mid}.wem", wav)
                duration = f"{frames / rate:.9f}"
            except (OSError, ValueError, wave.Error, EOFError) as exc:
                error = str(exc) or type(exc).__name__
                failed.add(mid)
                print(f"{mid}: {error}", file=sys.stderr)

            saved = set()
            for route in index[mid]:
                event = route.event
                candidates = names.get(event, [])
                name = "unmapped" if event is None else f"event_{event}"
                if len(candidates) == 1:
                    name = candidates[0]
                folder = name if len(name) <= 160 else f"event_{event}"
                target = out / folder / wav.name
                if not error and target not in saved:
                    external(target)
                    target.parent.mkdir(exist_ok=True)
                    staging = Path(temp) / "copy.wav"
                    shutil.copyfile(wav, staging)
                    staging.replace(target)
                    saved.add(target)
                group, siblings = graph.group(route, mid)
                rows.append({
                    "event_name": name, "event_id": event, "operation": route.operation,
                    "action_id": route.action,
                    "container_path": " > ".join(map(graph.label, route.containers)),
                    "group": group, "variant_count": 1 + len(siblings),
                    "sibling_media_ids": "|".join(map(str, siblings)),
                    "sound_id": route.sound, "media_id": mid, "seconds": duration,
                    "sample_rate": rate, "frames": frames,
                    "wav": "" if error else target.relative_to(out).as_posix(),
                    "name_candidates": "|".join(candidates), "error": error,
                })
            wav.unlink(missing_ok=True)
        rows.sort(key=lambda r: (r["event_name"], r["container_path"], r["media_id"]))
        report = Path(temp) / "index.csv"
        with report.open("w", encoding="utf-8-sig", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)
        report.replace(out / "index.csv")

    print("Event\tEvent ID\tAction\tContainer path\tGroup\tVariants\tSiblings\tMedia ID\tSeconds\tHz")
    for row in rows:
        print(row["event_name"], row["event_id"], row["operation"],
              row["container_path"] or "direct", row["group"] or "-",
              row["variant_count"], row["sibling_media_ids"] or "-", row["media_id"],
              row["seconds"] or "ERROR", row["sample_rate"], sep="\t")
    print(f"{len(media_ids) - len(failed)}/{len(media_ids)} decoded, "
          f"{len(events)} events, {len(rows)} references. Report: {out / 'index.csv'}")
    return int(bool(failed))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--global-bnk-json", type=Path, required=True, help="GLOBAL_DATA data.json")
    parser.add_argument("--plant-bnk-dir", type=Path, required=True, help="Unpacked plant .soundbank")
    parser.add_argument("--vgmstream", type=Path, default=VGMSTREAM, help="Decoder (default: %(default)s)")
    parser.add_argument("--out-dir", type=Path, required=True, help="External WAV and CSV directory")
    parser.add_argument("--extra-strings-dir", type=Path, help="Scan recursively for Play_* and SFX_*")
    try:
        return extract(parser.parse_args())
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as exc:
        parser.error(f"{type(exc).__name__}: {exc}")


if __name__ == "__main__":
    sys.exit(main())
