#!/usr/bin/env python3
"""Pack PvZ2 independent extension zombies into ext_zombies.pak (XOR 0xF7).

Supports two modes:
  * One-shot lossless split from the legacy combined ext_plants.pak:
      --split-from-ext-plants <src> --out-zombies-pak <z> --out-plants-pak <p>
  * Incremental staging of one converted zombie from an external work dir:
      --base-pak <ext_zombies.pak> --explorer <dir> -o <out>
"""

import argparse
import hashlib
import shutil
import sys
import tempfile
import wave
from array import array
from pathlib import Path
import xml.etree.ElementTree as ET

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pack_pak import FILEFLAGS_END, PAK_MAGIC, XOR_TABLE, pack_pak

ZOMBIE_DIRS = ("explorer", "puppeteer")
REQUIRED_ZOMBIE_FILES = {
    "explorer": (
        "ZombieExplorer.reanim",
        "ExplorerTorchProj.reanim",
        "sounds/burn_plant.wav",
    ),
    "puppeteer": (
        "Puppeteer.reanim",
        "Puppet.reanim",
    ),
}
ENLIGHTENED_REANIM = "ext_plants/solarsage/SolarsageEnlightened.reanim"
ENLIGHTENED_PNG_PREFIX = "ext_plants/solarsage/IMAGE_ZOMBIE_SOLARSAGE_ENLIGHTENED_"


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read_pak(pak: Path) -> list[tuple[str, bytes]]:
    """Decode a PopCap pak into ordered (posix path, payload) pairs."""
    entries: list[tuple[str, bytes]] = []
    with pak.open("rb") as stream:
        def read(n: int) -> bytes:
            data = stream.read(n)
            if len(data) != n:
                raise ValueError(f"Truncated pak: {pak}")
            return data.translate(XOR_TABLE)

        if read(8) != PAK_MAGIC.to_bytes(4, "little") + bytes(4):
            raise ValueError(f"Invalid pak header: {pak}")

        index: list[tuple[str, int]] = []
        while True:
            flags = read(1)[0]
            if flags & FILEFLAGS_END:
                break
            name_len = read(1)[0]
            if name_len == 0:
                raise ValueError(f"Empty entry name in {pak}")
            name = read(name_len).decode("latin1").replace("\\", "/")
            rel = Path(name)
            if rel.anchor or ".." in rel.parts or not rel.parts:
                raise ValueError(f"Rejected pak entry: {name}")
            size = int.from_bytes(read(4), "little")
            read(8)  # timestamp
            index.append((rel.as_posix(), size))

        seen: set[str] = set()
        for name, size in index:
            if name in seen:
                raise ValueError(f"Duplicate pak entry: {name}")
            seen.add(name)
            entries.append((name, read(size)))

        if stream.read(1):
            raise ValueError(f"Unexpected trailing data in {pak}")
    return entries


def reanim_track_count(data: bytes, path: str) -> int:
    text = data.decode("utf-8-sig", errors="strict")
    root = ET.fromstring("<root>" + text + "</root>")
    count = len(root.findall("track"))
    if count <= 0:
        raise ValueError(f"{path}: reanim has no tracks")
    return count


def validate_zombie_reanim(rel_path: str, data: bytes) -> int:
    count = reanim_track_count(data, rel_path)
    if count >= 192:
        raise ValueError(f"{rel_path}: zombie reanim has {count} tracks (must be < 192)")
    return count


def write_tree(root: Path, entries: dict[str, bytes]) -> None:
    for rel, data in sorted(entries.items()):
        dest = root / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as out:
            out.write(data)


def pack_and_verify(staging: Path, out_path: Path, payloads: dict[str, bytes]) -> None:
    if not payloads:
        raise RuntimeError(f"No files staged for {out_path.name}")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out_path.parent) as tmp_str:
        packed = Path(tmp_str) / out_path.name
        pack_pak(staging, packed)
        roundtrip = dict(read_pak(packed))
        if set(roundtrip) != set(payloads):
            raise ValueError(
                f"{out_path.name}: round-trip entry set mismatch "
                f"(expected {len(payloads)}, got {len(roundtrip)})"
            )
        for rel, data in payloads.items():
            if roundtrip[rel] != data:
                raise ValueError(f"{out_path.name}: round-trip payload mismatch for {rel}")
        packed.replace(out_path)
    print(f"Verified and wrote: {out_path} ({out_path.stat().st_size:,} bytes, {len(payloads)} entries)")


def split_from_ext_plants(src: Path, out_zombies: Path, out_plants: Path) -> None:
    if out_zombies == out_plants:
        raise ValueError("--out-zombies-pak and --out-plants-pak must differ")
    if out_zombies == src:
        raise ValueError("--out-zombies-pak must not overwrite the source ext_plants.pak")

    source_entries = read_pak(src)
    source_sha = {path: sha256_bytes(data) for path, data in source_entries}

    retained: dict[str, bytes] = {}
    migrated: dict[str, bytes] = {}
    reanim_counts: dict[str, int] = {}

    for path, data in source_entries:
        parts = path.split("/")
        if len(parts) < 3 or parts[0] != "ext_plants":
            raise ValueError(f"Unexpected entry outside ext_plants/: {path}")
        unit = parts[1]
        if unit in ZOMBIE_DIRS:
            mapped = "ext_zombies/" + "/".join(parts[1:])
            if mapped in migrated:
                raise ValueError(f"Duplicate migrated entry: {mapped}")
            if mapped.endswith(".reanim"):
                reanim_counts[mapped] = validate_zombie_reanim(mapped, data)
            migrated[mapped] = data
        else:
            if path in retained:
                raise ValueError(f"Duplicate retained entry: {path}")
            retained[path] = data

    if not migrated:
        raise ValueError("No explorer/puppeteer entries found to migrate")

    for zombie_dir in ZOMBIE_DIRS:
        if not any(path.startswith(f"ext_zombies/{zombie_dir}/") for path in migrated):
            raise ValueError(f"Missing zombie directory in source: ext_plants/{zombie_dir}/")
        for required in REQUIRED_ZOMBIE_FILES[zombie_dir]:
            key = f"ext_zombies/{zombie_dir}/{required}"
            if key not in migrated:
                raise ValueError(f"Missing required zombie asset: {key}")

    # Guard the Solar Sage slot 9 performance actor: it must stay in ext_plants.pak.
    if ENLIGHTENED_REANIM not in retained:
        raise ValueError(f"Expected {ENLIGHTENED_REANIM} to remain in ext_plants.pak")
    if not any(path.startswith(ENLIGHTENED_PNG_PREFIX) for path in retained):
        raise ValueError("Expected SolarsageEnlightened PNG entries to remain in ext_plants.pak")
    for path in retained:
        unit = path.split("/")[1]
        if unit in ZOMBIE_DIRS:
            raise ValueError(f"Zombie entry left in ext_plants.pak: {path}")

    if len(retained) + len(migrated) != len(source_entries):
        raise ValueError("Split entry count does not match source pak")

    # Enforce byte-identical payloads for every retained and migrated entry.
    for path, data in retained.items():
        if sha256_bytes(data) != source_sha[path]:
            raise ValueError(f"Retained payload SHA-256 changed: {path}")
    for mapped, data in migrated.items():
        original = "ext_plants/" + "/".join(mapped.split("/")[1:])
        if sha256_bytes(data) != source_sha[original]:
            raise ValueError(f"Migrated payload SHA-256 changed: {original} -> {mapped}")

    with tempfile.TemporaryDirectory(dir=out_plants.parent) as tmp_str:
        tmp = Path(tmp_str)
        plants_stage = tmp / "plants"
        zombies_stage = tmp / "zombies"
        write_tree(plants_stage, retained)
        write_tree(zombies_stage, migrated)
        pack_and_verify(plants_stage, out_plants, retained)
        pack_and_verify(zombies_stage, out_zombies, migrated)

    print(
        f"Split complete: {len(source_entries)} = {len(retained)} plants + {len(migrated)} zombies"
    )
    for path, count in sorted(reanim_counts.items()):
        print(f"  {path}: {count} tracks (< 192)")
    print(
        f"  Verified {ENLIGHTENED_REANIM} and SolarsageEnlightened PNGs remain in {out_plants.name}"
    )


def retain_zombie_assets(base_pak: Path, target: Path, replace_unit: str) -> None:
    """Keep every ext_zombies/ entry outside replace_unit."""
    entries = read_pak(base_pak)
    for path, payload in entries:
        parts = path.split("/")
        if parts[0] != "ext_zombies" or len(parts) < 3:
            raise ValueError(f"Rejected non-zombie base pak entry: {path}")
        if parts[1] == replace_unit:
            continue
        dest = target / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as out:
            out.write(payload)


def stage_wave(source: Path, folder: Path, name: str) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    with wave.open(str(source), "rb") as audio:
        rate = audio.getframerate()
        frames = audio.getnframes()
        if (audio.getnchannels(), audio.getsampwidth(), audio.getcomptype()) != (1, 2, "NONE") or rate not in (16000, 32000, 44100):
            raise ValueError(f"{name}: expected mono PCM16 at 16000, 32000 or 44100 Hz")
        if not 0 < frames <= (512 * 1024 - 44) // 2:
            raise ValueError(f"{name}: outside the runtime WAV size limit")
        pcm = audio.readframes(frames)
        if len(pcm) != frames * 2:
            raise ValueError(f"{name}: truncated PCM")
    if rate == 16000:
        samples = array("h", pcm)
        if sys.byteorder != "little":
            samples.byteswap()
        doubled = array("h")
        for i, sample in enumerate(samples):
            following = samples[min(i + 1, frames - 1)]
            doubled.extend((sample, (sample + following) // 2))
        if sys.byteorder != "little":
            doubled.byteswap()
        pcm, rate, frames = doubled.tobytes(), 32000, frames * 2
        if len(pcm) + 44 > 512 * 1024:
            raise ValueError(f"{name}: resampled WAV too large")
    with wave.open(str(folder / name), "wb") as out:
        out.setparams((1, 2, rate, frames, "NONE", "not compressed"))
        out.writeframes(pcm)
    print(f"{name}: {frames} frames, {rate} Hz")


def validate_card_png(src: Path) -> None:
    with Image.open(src) as card:
        if card.format != "PNG" or "A" not in card.getbands():
            raise ValueError(f"Expected RGBA PNG for card art: {src}")
        if any(d <= 0 or d > 4096 or d % 2 for d in card.size):
            raise ValueError(f"Invalid 2x card dimensions: {src} {card.size}")
        card.verify()


def stage_explorer(source: Path, folder: Path, card_png: Path | None = None) -> None:
    folder.mkdir(parents=True)
    for name, actions in (
        ("ZombieExplorer", {"anim_idle", "anim_walk", "anim_eat", "anim_death"}),
        ("thrown_torch/ExplorerTorchProj", {"anim_idle"}),
    ):
        path = source / "out_v3" / (name + ".reanim")
        root = ET.fromstring("<root>" + path.read_text(encoding="utf-8-sig") + "</root>")
        tracks = root.findall("track")
        labels = {track.findtext("name") for track in tracks}
        if not actions <= labels or len(tracks) >= 192 or not any(t.startswith("fx_flame_") for t in labels):
            raise ValueError(f"Invalid tracks in {path}")
        images = set()
        for ref in root.iter("i"):
            if not ref.text:
                continue
            if not ref.text.replace("_", "").isalnum():
                raise ValueError(ref.text)
            images.add(ref.text)
            ref.text = "ext_zombies/explorer/" + ref.text
        if not images:
            raise ValueError(f"No textures in {path}")
        for image in sorted(images):
            src = source / "slices_2x" / (image + ".png")
            with Image.open(src) as part:
                if any(d <= 0 or d > 4096 or d % 2 for d in part.size):
                    raise ValueError(src)
                part.verify()
            shutil.copyfile(src, folder / src.name)
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))
        print(f"{name}: {len(tracks)} tracks, {len(images)} textures")
    stage_wave(source / "sounds_selected/burn_plant.wav", folder / "sounds", "burn_plant.wav")
    if card_png is not None:
        validate_card_png(card_png)
        shutil.copyfile(card_png, folder / "explorer_card_2x.png")
        print(f"explorer: staged card portrait {card_png.name}")


def stage_puppeteer(source: Path, folder: Path) -> None:
    folder.mkdir(parents=True)
    png_dir = source / "resources" if (source / "resources").is_dir() else source
    specs = (
        (
            "Puppeteer",
            {
                "anim_enter", "anim_summon", "anim_idle", "anim_idle2", "anim_exposed",
                "anim_exit", "anim_walk", "anim_pull", "anim_death",
                "anchor_controller", "anchor_shoulder", "anchor_head",
            },
            18,
        ),
        (
            "Puppet",
            {
                "anim_idle", "anim_walk", "anim_eat", "anim_death", "anim_return",
                "anchor_controller", "anchor_shoulder", "anchor_head", "anchor_mouth",
                "jaw",
            },
            15,
        ),
    )
    all_images = set()
    for name, required_tracks, expected_textures in specs:
        path = source / (name + ".reanim")
        root = ET.fromstring("<root>" + path.read_text(encoding="utf-8-sig") + "</root>")
        tracks = root.findall("track")
        labels = {track.findtext("name") for track in tracks}
        frame_counts = {len(track.findall("t")) for track in tracks}
        if not required_tracks <= labels or len(tracks) >= 192 or len(frame_counts) != 1 or next(iter(frame_counts)) <= 0:
            raise ValueError(f"Invalid tracks or frame counts in {path}")
        images = set()
        for ref in root.iter("i"):
            if not ref.text:
                continue
            for prefix in ("ext_zombies/puppeteer/", "ext_plants/puppeteer/"):
                if ref.text.startswith(prefix):
                    stem = ref.text.removeprefix(prefix)
                    break
            else:
                if "/" in ref.text:
                    raise ValueError(f"Unsupported texture prefix in {path}: {ref.text}")
                stem = ref.text
            if not stem or not stem.replace("_", "").isalnum():
                raise ValueError(f"Invalid texture stem in {path}: {ref.text}")
            images.add(stem)
            ref.text = "ext_zombies/puppeteer/" + stem
        if len(images) != expected_textures:
            raise ValueError(f"{path}: expected {expected_textures} textures, found {len(images)}")
        all_images.update(images)
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))
        print(f"{name}: {len(tracks)} tracks, {next(iter(frame_counts))} frames, {len(images)} textures")
    found_pngs = {p.stem for p in png_dir.glob("*.png")}
    if len(all_images) != 33 or found_pngs != all_images:
        missing = sorted(all_images - found_pngs)
        extra = sorted(found_pngs - all_images)
        raise ValueError(f"Puppeteer PNG set mismatch (missing={missing}, extra={extra})")
    for stem in sorted(all_images):
        src = png_dir / (stem + ".png")
        with Image.open(src) as part:
            if part.format != "PNG" or "A" not in part.getbands():
                raise ValueError(f"Expected RGBA PNG: {src}")
            if any(d <= 0 or d > 4096 or d % 2 for d in part.size):
                raise ValueError(f"Invalid 2x dimensions: {src} {part.size}")
            part.verify()
        shutil.copyfile(src, folder / src.name)
    print(f"puppeteer: staged {len(all_images)} PNGs + 2 reanims")


def stage_tomb_raiser(source: Path, folder: Path, card_png: Path | None = None) -> None:
    folder.mkdir(parents=True)
    refined = source / "out_refined"
    specs = (
        ("ZombieTombRaiser", {"anim_idle", "anim_walk", "anim_throw", "anim_eat", "anim_death"}, 192),
        ("TombRaiserBoneProj", {"anim_idle"}, 32),
    )
    all_images: set[str] = set()
    for name, actions, max_tracks in specs:
        path = refined / (name + ".reanim")
        root = ET.fromstring("<root>" + path.read_text(encoding="utf-8-sig") + "</root>")
        tracks = root.findall("track")
        labels = {track.findtext("name") for track in tracks}
        if not actions <= labels or len(tracks) >= max_tracks:
            raise ValueError(f"Invalid tracks in {path} (count={len(tracks)}, limit<{max_tracks})")
        images: set[str] = set()
        for ref in root.iter("i"):
            if not ref.text:
                continue
            stem = ref.text
            for prefix in ("ext_zombies/tomb_raiser/", "ext_plants/tomb_raiser/"):
                if stem.startswith(prefix):
                    stem = stem.removeprefix(prefix)
                    break
            if "/" in stem or not stem or not stem.replace("_", "").isalnum():
                raise ValueError(f"Invalid texture ref in {path}: {ref.text}")
            images.add(stem)
            ref.text = "ext_zombies/tomb_raiser/" + stem
        if not images:
            raise ValueError(f"No textures in {path}")
        all_images.update(images)
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))
        print(f"{name}: {len(tracks)} tracks, {len(images)} textures")
    for image in sorted(all_images):
        src = refined / "slices_2x" / (image + ".png")
        with Image.open(src) as part:
            if part.format != "PNG" or "A" not in part.getbands():
                raise ValueError(f"Expected RGBA PNG: {src}")
            if any(d <= 0 or d > 4096 or d % 2 for d in part.size):
                raise ValueError(f"Invalid 2x dimensions: {src} {part.size}")
            part.verify()
        shutil.copyfile(src, folder / src.name)
    if card_png is not None:
        validate_card_png(card_png)
        shutil.copyfile(card_png, folder / "tomb_raiser_card_2x.png")
        print(f"tomb_raiser: staged card portrait {card_png.name}")
    print(f"tomb_raiser: staged {len(all_images)} PNGs + 2 reanims")


def incremental_pack(
    base_pak: Path | None,
    explorer: Path | None,
    puppeteer: Path | None,
    tomb_raiser: Path | None,
    explorer_card: Path | None,
    tomb_raiser_card: Path | None,
    out_path: Path,
    runtime_dirs: list[Path],
) -> None:
    replace_unit = (
        "explorer"
        if explorer
        else ("puppeteer" if puppeteer else ("tomb_raiser" if tomb_raiser else ""))
    )
    with tempfile.TemporaryDirectory(dir=out_path.parent if out_path.parent.exists() else None) as tmp_str:
        tmp = Path(tmp_str)
        staging = tmp / "staging"
        staging.mkdir()
        if base_pak:
            retain_zombie_assets(base_pak.resolve(), staging, replace_unit)
        if explorer:
            stage_explorer(explorer.resolve(), staging / "ext_zombies/explorer", explorer_card.resolve() if explorer_card else None)
        elif puppeteer:
            stage_puppeteer(puppeteer.resolve(), staging / "ext_zombies/puppeteer")
        elif tomb_raiser:
            stage_tomb_raiser(tomb_raiser.resolve(), staging / "ext_zombies/tomb_raiser", tomb_raiser_card.resolve() if tomb_raiser_card else None)
        else:
            if explorer_card:
                src = explorer_card.resolve()
                validate_card_png(src)
                dest = staging / "ext_zombies/explorer/explorer_card_2x.png"
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(src, dest)
                print(f"explorer: updated card portrait {src.name}")
            if tomb_raiser_card:
                src = tomb_raiser_card.resolve()
                validate_card_png(src)
                dest = staging / "ext_zombies/tomb_raiser/tomb_raiser_card_2x.png"
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(src, dest)
                print(f"tomb_raiser: updated card portrait {src.name}")

        payloads: dict[str, bytes] = {}
        for path in sorted(p for p in staging.rglob("*") if p.is_file()):
            rel = path.relative_to(staging).as_posix()
            parts = rel.split("/")
            if parts[0] != "ext_zombies" or len(parts) < 3:
                raise ValueError(f"Unexpected staged path: {rel}")
            data = path.read_bytes()
            if rel.endswith(".reanim"):
                validate_zombie_reanim(rel, data)
            if rel in payloads:
                raise ValueError(f"Duplicate staged entry: {rel}")
            payloads[rel] = data
        pack_and_verify(staging, out_path, payloads)

    for runtime_dir in runtime_dirs:
        dest_dir = runtime_dir.resolve()
        dest_dir.mkdir(parents=True, exist_ok=True)
        dest_file = dest_dir / "ext_zombies.pak"
        shutil.copy2(out_path, dest_file)
        print(f"Copied to runtime dir: {dest_file}")


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Pack PvZ2 independent extension zombies into ext_zombies.pak"
    )
    parser.add_argument("--split-from-ext-plants", type=Path, help="Legacy combined ext_plants.pak to split")
    parser.add_argument("--out-zombies-pak", type=Path, help="Output ext_zombies.pak path (split mode)")
    parser.add_argument("--out-plants-pak", type=Path, help="Output cleaned ext_plants.pak path (split mode)")
    parser.add_argument("--base-pak", type=Path, help="Existing ext_zombies.pak for incremental update")
    parser.add_argument("--explorer", type=Path, help="Explorer conversion root containing out_v3 and slices_2x")
    parser.add_argument("--puppeteer", type=Path, help="Puppeteer offline asset root containing Puppeteer.reanim, Puppet.reanim, and 33 PNGs")
    parser.add_argument("--tomb-raiser", type=Path, help="Tomb Raiser offline asset root containing out_refined/ with reanims and slices_2x")
    parser.add_argument("--explorer-card", type=Path, help="Optional 2x RGBA PNG card portrait for Explorer Zombie")
    parser.add_argument("--tomb-raiser-card", type=Path, help="Optional 2x RGBA PNG card portrait for Tomb Raiser Zombie")
    parser.add_argument("-o", "--out", type=Path, help="Output ext_zombies.pak path (incremental mode)")
    parser.add_argument(
        "--runtime-dir",
        type=Path,
        action="append",
        default=[],
        help="Optional runtime directory to copy output pak(s) into (repeatable)",
    )
    args = parser.parse_args()

    split = args.split_from_ext_plants is not None
    if split:
        if not args.out_zombies_pak or not args.out_plants_pak:
            parser.error("--split-from-ext-plants requires --out-zombies-pak and --out-plants-pak")
        if args.base_pak or args.explorer or args.puppeteer or args.tomb_raiser or args.out:
            parser.error("Split mode cannot be combined with incremental packing options")
        split_from_ext_plants(
            args.split_from_ext_plants.resolve(),
            args.out_zombies_pak.resolve(),
            args.out_plants_pak.resolve(),
        )
        for runtime_dir in args.runtime_dir:
            dest_dir = runtime_dir.resolve()
            dest_dir.mkdir(parents=True, exist_ok=True)
            for src, name in ((args.out_zombies_pak.resolve(), "ext_zombies.pak"),
                              (args.out_plants_pak.resolve(), "ext_plants.pak")):
                dest_file = dest_dir / name
                shutil.copy2(src, dest_file)
                print(f"Copied to runtime dir: {dest_file}")
        return

    if not args.out:
        parser.error("Incremental mode requires -o/--out")
    selected = sum(bool(x) for x in (args.explorer, args.puppeteer, args.tomb_raiser))
    has_cards = bool(args.explorer_card or args.tomb_raiser_card)
    if selected > 1 or (selected == 0 and not (args.base_pak and has_cards)):
        parser.error("Incremental mode requires one of --explorer/--puppeteer/--tomb-raiser, or --base-pak with --explorer-card/--tomb-raiser-card")
    incremental_pack(
        args.base_pak,
        args.explorer,
        args.puppeteer,
        args.tomb_raiser,
        args.explorer_card,
        args.tomb_raiser_card,
        args.out.resolve(),
        args.runtime_dir,
    )


if __name__ == "__main__":
    main()
