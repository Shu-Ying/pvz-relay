#!/usr/bin/env python3
"""Pack PvZ2 extension map 2x backdrop slices into ext_maps.pak (XOR 0xF7)."""

import argparse
import shutil
import sys
import tempfile
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pack_pak import FILEFLAGS_END, PAK_MAGIC, XOR_TABLE, pack_pak

EXPECTED_SLICES = (
    ("bg_slice_0.png", (960, 1200)),
    ("bg_slice_1.png", (960, 1200)),
    ("bg_slice_2.png", (880, 1200)),
)

EXPECTED_THEME_SPRITES: dict[str, tuple[str, ...]] = {
    "ancient_egypt": (
        "gravestone_0.png",
        "gravestone_1.png",
        "gravestone_2.png",
    ),
}


def retain_map_assets(
    base_pak: Path,
    target_dir: Path,
    replace_themes: set[str],
    replace_entries: set[str] | None = None,
) -> list[Path]:
    """Decode base ext_maps.pak and keep every entry outside replace_themes/replace_entries."""
    retained: list[Path] = []
    skip_entries = replace_entries or set()
    with base_pak.open("rb") as stream:
        def read(n: int) -> bytes:
            data = stream.read(n)
            if len(data) != n:
                raise ValueError(f"Truncated base pak: {base_pak}")
            return data.translate(XOR_TABLE)

        if read(8) != PAK_MAGIC.to_bytes(4, "little") + bytes(4):
            raise ValueError(f"Invalid base pak header: {base_pak}")

        entries: list[tuple[Path, int]] = []
        while read(1)[0] != FILEFLAGS_END:
            name_len = read(1)[0]
            rel = Path(read(name_len).decode("latin1").replace("\\", "/"))
            if rel.anchor or ".." in rel.parts or rel.parts[:1] != ("ext_maps",):
                raise ValueError(f"Rejected base pak entry: {rel}")
            size = int.from_bytes(read(4), "little")
            read(8)  # timestamp
            entries.append((rel, size))

        for rel, size in entries:
            data = read(size)
            theme = rel.parts[1] if len(rel.parts) >= 2 else ""
            rel_posix = rel.as_posix()
            if theme not in replace_themes and rel_posix not in skip_entries:
                dest = target_dir / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as out:
                    out.write(data)
                retained.append(rel)

        if stream.read(1):
            raise ValueError(f"Unexpected trailing data in base pak: {base_pak}")
    return retained


def resolve_slices_dir(source: Path) -> Path:
    slices = source / "slices_2x"
    return slices if slices.is_dir() else source


def resolve_props_dir(source: Path, required_file: str) -> Path | None:
    for candidate in (source / "props" / "gravestone_2x", source / "gravestone_2x", source):
        if (candidate / required_file).is_file():
            return candidate
    return None


def stage_theme_sprites(theme_name: str, props_dir: Path, staging_root: Path) -> list[str]:
    expected = EXPECTED_THEME_SPRITES.get(theme_name)
    if not expected:
        raise ValueError(f"No sprite manifest defined for theme '{theme_name}'")
    if not props_dir.is_dir():
        raise FileNotFoundError(f"[{theme_name}] Props directory not found: {props_dir}")

    dest_dir = staging_root / "ext_maps" / theme_name
    dest_dir.mkdir(parents=True, exist_ok=True)

    staged: list[str] = []
    for filename in expected:
        src = props_dir / filename
        if not src.is_file():
            raise FileNotFoundError(f"[{theme_name}] Missing required sprite: {src}")
        with Image.open(src) as img:
            fmt = img.format
            mode = img.mode
            w, h = img.size
            if fmt != "PNG":
                raise ValueError(f"[{theme_name}] {src.name}: expected PNG format, got {fmt!r}")
            if mode != "RGBA":
                raise ValueError(f"[{theme_name}] {src.name}: expected RGBA mode, got {mode!r}")
            if w <= 0 or h <= 0 or (w % 2 != 0) or (h % 2 != 0):
                raise ValueError(f"[{theme_name}] {src.name}: expected positive even 2x dimensions, got {w}x{h}")
            img.verify()
        shutil.copyfile(src, dest_dir / filename)
        rel_posix = f"ext_maps/{theme_name}/{filename}"
        staged.append(rel_posix)
        print(f"  [OK] {rel_posix} ({w}x{h} RGBA PNG, {src.stat().st_size:,} B)")
    return staged


def stage_theme(theme_name: str, source_dir: Path, staging_root: Path) -> list[str]:
    slices_dir = resolve_slices_dir(source_dir)
    if not slices_dir.is_dir():
        raise FileNotFoundError(f"[{theme_name}] Slices directory not found: {slices_dir}")

    dest_dir = staging_root / "ext_maps" / theme_name
    dest_dir.mkdir(parents=True, exist_ok=True)

    staged: list[str] = []
    for filename, expected_size in EXPECTED_SLICES:
        src = slices_dir / filename
        if not src.is_file():
            raise FileNotFoundError(f"[{theme_name}] Missing required slice: {src}")
        with Image.open(src) as img:
            fmt = img.format
            mode = img.mode
            size = img.size
            if fmt != "PNG":
                raise ValueError(f"[{theme_name}] {src.name}: expected PNG format, got {fmt!r}")
            if mode != "RGB":
                raise ValueError(f"[{theme_name}] {src.name}: expected RGB mode, got {mode!r}")
            if size != expected_size:
                raise ValueError(
                    f"[{theme_name}] {src.name}: expected size {expected_size[0]}x{expected_size[1]}, "
                    f"got {size[0]}x{size[1]}"
                )
            img.verify()
        shutil.copyfile(src, dest_dir / filename)
        rel_posix = f"ext_maps/{theme_name}/{filename}"
        staged.append(rel_posix)
        print(f"  [OK] {rel_posix} ({expected_size[0]}x{expected_size[1]} RGB PNG, {src.stat().st_size:,} B)")
    return staged


def sandstorm_entries(root: Path) -> dict[str, Path]:
    import wave
    import xml.etree.ElementTree as ET
    from PIL import Image

    final = root / "final"
    sounds = root / "sounds_selected"
    if not sounds.exists():
        sounds = root / "sounds/sounds_selected"
    prefix = "ext_maps/ancient_egypt/sandstorm/"
    files = {}
    for png in final.glob("*.png"):
        with Image.open(png) as im:
            if im.mode != "RGBA" or png.read_bytes()[24] != 8 or max(im.size) > 512 or any(d % 2 for d in im.size):
                raise ValueError(png)
            if im.getchannel("A").getbbox() is None:
                raise ValueError(png)
            l, t, r, b = im.getchannel("A").getbbox()
            if min(l, t, im.width-r, im.height-b) < 2:
                raise ValueError(png)
        files[prefix + png.name] = png
    if len(files) != 9:
        raise ValueError("Expected nine sandstorm sprites")
    for layer in ("rear", "top"):
        path = final / f"sandstorm_{layer}.reanim"
        xml = ET.fromstring("<root>" + path.read_text(encoding="utf8") + "</root>")
        tracks = xml.findall("track")
        if not 1 <= len(tracks) <= 192 or any(len(t.findall("t")) != 60 for t in tracks):
            raise ValueError(path)
        if any(i.text + ".png" not in files for i in xml.iter("i")):
            raise ValueError("Unbound sandstorm image")
        files[prefix + path.name] = path
    for stem in ("storm", "end"):
        count = len(list(sounds.glob(stem + "_*.wav")))
        if count != 3:
            raise ValueError(f"ExtensionAudio requires exactly 3 {stem} WAV variants, found {count}")
        for index in range(1, count + 1):
            path = sounds / f"{stem}_{index}.wav"
            with wave.open(str(path)) as wav:
                n = wav.getnframes()
                if not n or wav.getcomptype() != "NONE" or len(wav.readframes(n)) != n * wav.getsampwidth() * wav.getnchannels():
                    raise ValueError(path)
                print(path.name, n, wav.getframerate())
            files[prefix + "sounds/" + path.name] = path
    return files


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Pack PvZ2 2x map slices (ancient_egypt / dark_ages) into ext_maps.pak"
    )
    parser.add_argument("--egypt", type=Path, help="Path to ancient_egypt root or slices_2x directory")
    parser.add_argument("--egypt-props", type=Path, help="Path to ancient_egypt 2x gravestone sprite directory")
    parser.add_argument("--dark-ages", type=Path, help="Path to dark_ages root or slices_2x directory")
    parser.add_argument("--base-pak", type=Path, help="Existing ext_maps.pak for incremental update")
    parser.add_argument("-o", "--out", type=Path, required=True, help="Output ext_maps.pak path")
    parser.add_argument(
        "--runtime-dir",
        type=Path,
        action="append",
        default=[],
        help="Optional runtime directory to copy ext_maps.pak into (repeatable)",
    )
    parser.add_argument("--sandstorm", type=Path, help="Sandstorm directory containing final/ and sounds_selected/")
    args = parser.parse_args()
    storm = sandstorm_entries(args.sandstorm) if args.sandstorm else {}

    theme_sources: list[tuple[str, Path]] = []
    if args.egypt:
        theme_sources.append(("ancient_egypt", args.egypt.resolve()))
    if args.dark_ages:
        theme_sources.append(("dark_ages", args.dark_ages.resolve()))

    sprite_sources: list[tuple[str, Path]] = []
    if args.egypt_props:
        sprite_sources.append(("ancient_egypt", args.egypt_props.resolve()))
    elif args.egypt:
        auto_props = resolve_props_dir(args.egypt.resolve(), EXPECTED_THEME_SPRITES["ancient_egypt"][0])
        if auto_props is not None:
            sprite_sources.append(("ancient_egypt", auto_props))

    if not theme_sources and not sprite_sources and not storm and not args.base_pak:
        parser.error("Provide at least one of --egypt, --egypt-props, --dark-ages, --sandstorm, or --base-pak")

    out_path = args.out.resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    replace_entries: set[str] = set(storm)
    for theme_name, _ in theme_sources:
        for fname, _ in EXPECTED_SLICES:
            replace_entries.add(f"ext_maps/{theme_name}/{fname}")
    for theme_name, _ in sprite_sources:
        for fname in EXPECTED_THEME_SPRITES.get(theme_name, ()):
            replace_entries.add(f"ext_maps/{theme_name}/{fname}")

    with tempfile.TemporaryDirectory(dir=out_path.parent) as tmp_str:
        tmp_dir = Path(tmp_str)
        staging = tmp_dir / "staging"
        staging.mkdir()

        if args.base_pak:
            base_path = args.base_pak.resolve()
            retained = retain_map_assets(base_path, staging, set(), replace_entries)
            print(f"Retained {len(retained)} entries from base pak: {base_path}")

        for theme_name, src_dir in theme_sources:
            print(f"Staging theme '{theme_name}' from {src_dir}:")
            stage_theme(theme_name, src_dir, staging)

        for theme_name, props_dir in sprite_sources:
            print(f"Staging sprites for '{theme_name}' from {props_dir}:")
            stage_theme_sprites(theme_name, props_dir, staging)

        for key, src in storm.items():
            dst = staging / key
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, dst)

        staged_files = sorted(p for p in (staging / "ext_maps").rglob("*") if p.is_file())
        if not staged_files:
            raise RuntimeError("No files staged under ext_maps/")

        packed = tmp_dir / out_path.name
        pack_pak(staging, packed)

        # Round-trip byte-for-byte verification
        verify_dir = tmp_dir / "verify"
        verify_dir.mkdir()
        verified_entries = retain_map_assets(packed, verify_dir, set())
        if len(verified_entries) != len(staged_files):
            raise ValueError(
                f"Round-trip entry count mismatch: expected {len(staged_files)}, got {len(verified_entries)}"
            )
        for staged_file in staged_files:
            rel = staged_file.relative_to(staging)
            if (verify_dir / rel).read_bytes() != staged_file.read_bytes():
                raise ValueError(f"Round-trip payload mismatch for {rel.as_posix()}")

        packed.replace(out_path)

    final_size = out_path.stat().st_size
    print(f"Verified and wrote: {out_path} ({final_size:,} bytes, {final_size / (1024 * 1024):.2f} MB)")

    for runtime_dir in args.runtime_dir:
        dest_dir = runtime_dir.resolve()
        dest_dir.mkdir(parents=True, exist_ok=True)
        dest_file = dest_dir / out_path.name
        shutil.copy2(out_path, dest_file)
        print(f"Copied to runtime dir: {dest_file}")


if __name__ == "__main__":
    main()
