"""Stage converted parts and add the animation markers expected by the engine."""
import argparse
from array import array
import sys
from pathlib import Path
import shutil
import tempfile
import wave
import xml.etree.ElementTree as ET

from PIL import Image, ImageOps
from pack_pak import pack_pak, XOR_TABLE, PAK_MAGIC, FILEFLAGS_END


def retain_assets(base, target, replace_unit):
    """Keep every entry outside the unit being replaced, including optional sounds."""
    with base.open("rb") as stream:
        def read(n):
            data = stream.read(n)
            if len(data) != n:
                raise ValueError("Truncated base pak")
            return data.translate(XOR_TABLE)

        if read(8) != PAK_MAGIC.to_bytes(4, "little") + bytes(4):
            raise ValueError("Invalid base pak")
        entries = []
        while read(1)[0] != FILEFLAGS_END:
            path = Path(read(read(1)[0]).decode("latin1").replace("\\", "/"))
            if path.anchor or ".." in path.parts or path.parts[:1] != ("ext_plants",):
                raise ValueError(path)
            entries.append((path, int.from_bytes(read(4), "little")))
            read(8)
        for path, size in entries:
            data = read(size)
            if path.parts[1:2] != (replace_unit,):
                dest = target / path
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as out:
                    out.write(data)
        if stream.read(1):
            raise ValueError("Unexpected trailing data")


def stage_sounds(source, folder):
    folder.mkdir(parents=True, exist_ok=True)
    for action, count in (("hit", 2), ("throw", 3)):
        for n in range(1, count + 1):
            name = f"{action}_{n}.wav"
            stage_wave(source / name, folder, name)


def stage_wave(source, folder, name):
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
    # Rebuild a canonical PCM header, dropping encoder metadata.
    with wave.open(str(folder / name), "wb") as out:
        out.setparams((1, 2, rate, frames, "NONE", "not compressed"))
        out.writeframes(pcm)
    print(f"{name}: {frames} frames, {rate} Hz")


def stage(source, folder, names, idle, attack, scale, extra_actions=()):
    folder.mkdir(parents=True)
    for image in (source / "parts_2x").glob("*.png"):
        with Image.open(image) as part:
            assert all(0 < d <= 4096 and d % 2 == 0 for d in part.size), image
            part.verify()
        shutil.copyfile(image, folder / image.name)
    with Image.open(source / f"preview/{names[0].lower()}_seed_icon_2x.png") as icon:
        icon = icon.convert("RGBA")
        bounds = icon.getchannel("A").getbbox()
        if not bounds or bounds == (0, 0, *icon.size):
            raise ValueError("Seed artwork must be isolated on a transparent background")
        tight = icon.crop(bounds)
        fit = ImageOps.contain(tight, (76, 76), Image.Resampling.LANCZOS)
        canvas = Image.new("RGBA", (88, 88))
        canvas.paste(fit, ((88-fit.width)//2, (88-fit.height)//2))
        canvas.save(folder / "icon.png")
    for name in names:
        path = source / "reanim" / (name + ".reanim")
        if name.endswith("Hit") and not path.exists():
            continue
        root = ET.fromstring("<root>" + path.read_text(encoding="utf8") + "</root>")
        refs = list(root.iter("i"))
        for ref in refs:
            if not (folder / (ref.text + ".png")).is_file():
                raise ValueError(ref.text)
            ref.text = "ext_plants/" + folder.name + "/" + ref.text
        print(f"{name}: {len(refs)} image bindings, {len({ref.text for ref in refs})} unique textures")
        if name == names[0]:
            actions = [("anim_idle", idle), ("anim_shooting", attack), *extra_actions]
            total = sum(length for _, length in actions)
            if len(set(label for label, _ in actions)) != len(actions):
                raise ValueError("Duplicate action")
            for label, length in actions:
                if length <= 0 or not any(t.findtext("name", "").startswith(label + "_") for t in root.findall("track")):
                    raise ValueError(f"Missing action {label}")
            if any(len(t.findall("t")) != total for t in root.findall("track")):
                raise ValueError(f"{name}: expected {total} frames")
            # The converter uses a foot pivot. Map it into a logical 80px cell.
            for t in root.findall("track"):
                for frame in t.findall("t"):
                    for key, offset in (("x", 40), ("y", 76), ("sx", 0), ("sy", 0)):
                        field = frame.find(key)
                        if field is not None:
                            field.text = str(round(float(field.text)*scale + offset, 6))
            stop = 0
            for label, length in actions:
                start, stop = stop, stop + length
                track = ET.SubElement(root, "track")
                ET.SubElement(track, "name").text = label
                for i in range(total):
                    ET.SubElement(ET.SubElement(track, "t"), "f").text = "0" if start <= i < stop else "-1"
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))


def stage_explorer(source, folder):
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
            ref.text = "ext_plants/explorer/" + ref.text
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


def stage_puppeteer(source, folder):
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
            if ref.text.startswith("ext_plants/puppeteer/"):
                stem = ref.text.removeprefix("ext_plants/puppeteer/")
            elif "/" not in ref.text:
                stem = ref.text
            else:
                raise ValueError(f"Unsupported texture prefix in {path}: {ref.text}")
            if not stem or not stem.replace("_", "").isalnum():
                raise ValueError(f"Invalid texture stem in {path}: {ref.text}")
            images.add(stem)
            ref.text = "ext_plants/puppeteer/" + stem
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


def stage_primal_pea(source, folder):
    stage(source, folder, ("PrimalPeashooter",), 31, 31, 0.85)
    work = source.parent
    for name, size in (("rock", "84X75"), ("spike", "114X110"), ("trail", "167X81"), ("chip", "19X22")):
        stem = "T_SPLAT_PEA_ROCK" if name == "chip" else "T_PEA_ROCK_PROJECTILE"
        path = work / "proj_preview/parts_2x" / f"IMAGE_EFFECTS_{stem}_{stem}_{size}.png"
        with Image.open(path) as image:
            if image.size != tuple(2 * int(n) for n in size.split("X")):
                raise ValueError(path)
            image.verify()
        shutil.copyfile(path, folder / (name + ".png"))
    for action, ids in (("shoot", (358355064, 637696791, 970715667)),
                        ("hit", (125001806, 338531042, 354267143, 441163781, 677415462))):
        for i, audio_id in enumerate(ids, 1):
            name = f"{action}_{i}.wav"
            path = work / "sounds_selected" / name
            if not path.exists():
                path, = (work / "sounds_wwise").rglob(f"{audio_id}.wav")
            stage_wave(path, folder / "sounds", name)


def stage_reed_bolts(work, dest):
    # Atlas coordinates are physical pixels, not PAM logical dimensions.
    rects = (
        (185, 645, 190, 55), (1, 361, 191, 82), (1, 445, 190, 81), (1, 770, 191, 49),
        (193, 488, 190, 81), (275, 165, 190, 106), (1, 121, 272, 118), (1, 241, 272, 118),
    )
    if not (dest / "LightningReed.reanim").is_file():
        raise ValueError("Missing Lightning Reed in base pak")
    output = work / "bolt_fx_2x"
    output.mkdir(exist_ok=True)
    with Image.open(work / "PLANTLIGHTNINGREED_1536_00.png") as atlas:
        if atlas.mode != "RGBA" or atlas.size != (512, 1024):
            raise ValueError("Expected 512x1024 RGBA atlas")
        for i, (x, y, w, h) in enumerate(rects):
            name = f"lr_{'ult_' if i >= 4 else ''}bolt_{i % 4 + 1}.png"
            tile = atlas.crop((x, y, x + w, y + h))
            box = tile.getchannel("A").point(lambda a: 255 if a > 8 else 0).getbbox()
            if not box:
                raise ValueError(f"Empty bolt: {name}")
            left, top, right, bottom = box
            # Pillow's right and bottom are exclusive. Round out to the
            # even canvas required by ImageLib::ExtensionImage, never resize.
            left, right = max(0, left - 2), min(w, right + 1)
            height = 2 * ((bottom - top) // 2) + 8
            width = right - left
            canvas = Image.new("RGBA", (width + width % 2, height))
            canvas.paste(tile.crop((left, 0, right, h)), (0, (height - top - bottom + 1) // 2))
            canvas.save(output / name)
            shutil.copyfile(output / name, dest / name)
            print(name, canvas.size)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("--reed-bolts", action="store_true", help="Refresh only the eight bolts from the Lightning Reed atlas")
    parser.add_argument("--sounds", type=Path, help="Directory containing hit_1..2 and throw_1..3 WAVs")
    parser.add_argument("--iceberg", type=Path, help="Iceberg Lettuce conversion output")
    parser.add_argument("--freeze", type=Path, help="Override the source freeze WAV")
    parser.add_argument("--primal", type=Path, help="Primal Sunflower conversion output")
    parser.add_argument("--primal-pea", type=Path, help="Primal Peashooter conversion output")
    parser.add_argument("--lightning-reed", type=Path, help="Pre-scaled Lightning Reed conversion (requires --base-pak)")
    parser.add_argument("--bonkchoy", type=Path, help="Bonk Choy multi-action output (requires --base-pak)")
    parser.add_argument("--explorer", type=Path, help="Explorer conversion root containing out_v3 and slices_2x")
    parser.add_argument("--puppeteer", type=Path, help="Puppeteer offline asset root containing Puppeteer.reanim, Puppet.reanim, and 33 PNGs")
    parser.add_argument("--base-pak", type=Path, help="Replace the selected unit in an existing extension pak")
    parser.add_argument("--runtime-dir", type=Path, help="Copy only to this runtime instead of Release and local resource folders")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[2]
    work = args.source.resolve()
    if work.is_relative_to(repo):
        parser.error("Use an external conversion directory")
    if args.explorer and (not args.base_pak or any((args.puppeteer, args.reed_bolts, args.lightning_reed, args.bonkchoy,
                                                    args.primal, args.primal_pea, args.iceberg, args.sounds, args.freeze))):
        parser.error("--explorer requires --base-pak and one target only")
    if args.puppeteer and (not args.base_pak or any((args.explorer, args.reed_bolts, args.lightning_reed, args.bonkchoy,
                                                     args.primal, args.primal_pea, args.iceberg, args.sounds, args.freeze))):
        parser.error("--puppeteer requires --base-pak and one target only")
    if args.reed_bolts and (not args.base_pak or args.puppeteer or args.lightning_reed or args.bonkchoy or args.primal or args.primal_pea or args.iceberg):
        parser.error("--reed-bolts requires --base-pak and one target only")
    if args.lightning_reed and (not args.base_pak or args.puppeteer or args.bonkchoy or args.primal or args.primal_pea or args.iceberg):
        parser.error("--lightning-reed requires a complete --base-pak and one target only")
    if args.bonkchoy and (not args.base_pak or args.puppeteer or args.primal or args.primal_pea or args.iceberg):
        parser.error("--bonkchoy requires a complete --base-pak and one target only")
    output = work / "ext_plants.pak"
    sounds = args.sounds
    if sounds is None:
        for candidate in (work.parent / "sounds", work.parent):
            if (candidate / "throw_1.wav").exists():
                sounds = candidate
                break
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        folder = Path(tmp) / "ext_plants/bloomerang"
        primal = args.primal or work.parent.parent / "primalsunflower/out"
        if args.explorer:
            retain_assets(args.base_pak, Path(tmp), "explorer")
            for unit in ("bloomerang", "iceberg", "primalsunflower", "primalpeashooter", "bonkchoy", "lightningreed"):
                if not (folder.parent / unit / "icon.png").is_file():
                    raise ValueError(f"Missing base unit: {unit}")
            stage_explorer(args.explorer, folder.parent / "explorer")
        elif args.puppeteer:
            retain_assets(args.base_pak, Path(tmp), "puppeteer")
            for unit in ("bloomerang", "iceberg", "primalsunflower", "primalpeashooter", "bonkchoy", "lightningreed"):
                if not (folder.parent / unit / "icon.png").is_file():
                    raise ValueError(f"Missing base unit: {unit}")
            for req in ("explorer/ZombieExplorer.reanim", "explorer/ExplorerTorchProj.reanim", "explorer/sounds/burn_plant.wav"):
                if not (folder.parent / req).is_file():
                    raise ValueError(f"Missing base explorer asset: {req}")
            stage_puppeteer(args.puppeteer, folder.parent / "puppeteer")
        elif args.reed_bolts:
            retain_assets(args.base_pak, Path(tmp), "")
            stage_reed_bolts(work, folder.parent / "lightningreed")
        elif args.base_pak:
            if args.primal_pea and args.primal:
                parser.error("Choose one unit per incremental update")
            replace = "bonkchoy" if args.bonkchoy else "primalpeashooter" if args.primal_pea else "primalsunflower"
            if args.lightning_reed:
                replace = "lightningreed"
            retain_assets(args.base_pak, Path(tmp), replace)
            if args.lightning_reed:
                dest = folder.parent / replace
                stage(args.lightning_reed, dest, ("LightningReed",), 60, 30, 1.0)
                if (args.lightning_reed.parent / "PLANTLIGHTNINGREED_1536_00.png").exists():
                    stage_reed_bolts(args.lightning_reed.parent, dest)
                for name in ("shoot_1.wav", "shoot_2.wav", "shoot_3.wav"):
                    stage_wave(args.lightning_reed.parent / "sounds_selected" / name, dest / "sounds", name)
            if args.bonkchoy:
                dest = folder.parent / replace
                stage(args.bonkchoy, dest, ("BonkChoy",), 30, 10, 0.80, (
                    ("anim_shooting_back", 10), ("anim_shooting_both", 20),
                    ("anim_uppercut", 15), ("anim_uppercut_back", 15),
                    ("anim_ult_on", 30), ("anim_ult_loop", 30), ("anim_ult_off", 10)))
                for name in ("punch.wav", "ult_hit.wav"):
                    stage_wave(args.bonkchoy.parent / "sounds_selected" / name, dest / "sounds", name)
        else:
            stage(work, folder, ("Bloomerang", "BloomerangProjectile", "BloomerangProjectileHit"), 52, 40, 0.60)
        pea = args.primal_pea or work.parent.parent / "primalpeashooter/out"
        if args.primal_pea or (not args.base_pak and pea.is_dir()):
            stage_primal_pea(pea, folder.parent / "primalpeashooter")
        if (args.base_pak and not args.explorer and not args.puppeteer and not args.primal_pea and not args.bonkchoy and not args.lightning_reed and not args.reed_bolts) or (not args.base_pak and (args.primal or primal.is_dir())):
            stage(primal, folder.parent / "primalsunflower", ("PrimalSunflower",), 47, 51, 0.80)
        iceberg = args.iceberg or work.parent.parent / "iceberg/out"
        if not args.base_pak and (args.iceberg or iceberg.is_dir()):
            dest = folder.parent / "iceberg"
            stage(iceberg, dest, ("IcebergLettuce",), 119, 45, 0.80)
            freeze = args.freeze or iceberg.parent / "sounds/freeze.wav"
            if not args.freeze and not freeze.exists():
                freeze = iceberg.parent / "freeze.wav"
            if args.freeze or freeze.exists():
                stage_wave(freeze, dest / "sounds", "freeze.wav")
            else:
                print("No freeze WAV, using FOLEY_FROZEN")
        if sounds and not args.base_pak:
            stage_sounds(sounds, folder / "sounds")
        packed = Path(tmp) / output.name
        pack_pak(Path(tmp), packed)
        if args.base_pak:
            with tempfile.TemporaryDirectory(dir=work) as check:
                retain_assets(packed, Path(check), "")
                for path in (Path(tmp) / "ext_plants").rglob("*"):
                    if path.is_file() and (Path(check) / path.relative_to(tmp)).read_bytes() != path.read_bytes():
                        raise ValueError(f"Packed entry changed: {path}")
        packed.replace(output)
    runtime = args.runtime_dir or repo / "build/windows/Release"
    runtime.mkdir(parents=True, exist_ok=True)
    shutil.copy2(output, runtime)
    for locale in (() if args.runtime_dir else ("zh-CN", "en-US")):
        target = repo / "local" / locale
        if (target / "main.pak").exists():
            shutil.copy2(output, target)
    print(output, output.stat().st_size)
