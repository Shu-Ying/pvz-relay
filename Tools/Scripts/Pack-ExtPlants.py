"""Stage converted parts and add the animation markers expected by the engine."""
import argparse
from array import array
import importlib.util
import json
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


def validate_action_tracks(root, name, actions):
    total = sum(length for _, length in actions)
    if len(set(label for label, _ in actions)) != len(actions):
        raise ValueError("Duplicate action")
    tracks = root.findall("track")
    if any(len(t.findall("t")) != total for t in tracks):
        raise ValueError(f"{name}: expected {total} frames")
    exact_counts = {}
    by_name = {}
    for t in tracks:
        tname = t.findtext("name", "")
        exact_counts[tname] = exact_counts.get(tname, 0) + 1
        by_name[tname] = t
    existing_exact = set()
    stop = 0
    for label, length in actions:
        start, stop = stop, stop + length
        if length <= 0:
            raise ValueError(f"Missing action {label}")
        has_exact = label in by_name
        has_prefixed = any(t.findtext("name", "").startswith(label + "_") for t in tracks)
        if not (has_exact or has_prefixed):
            raise ValueError(f"Missing action {label}")
        if has_exact:
            if exact_counts[label] != 1:
                raise ValueError(f"{name}: duplicate control track {label}")
            cur_f = 0.0
            for i, frame in enumerate(by_name[label].findall("t")):
                f_node = frame.find("f")
                if f_node is not None and f_node.text is not None:
                    cur_f = float(f_node.text)
                expected_visible = start <= i < stop
                if (cur_f >= 0.0) != expected_visible:
                    raise ValueError(
                        f"{name}: control track {label} mismatch at frame {i} "
                        f"(f={cur_f}, expected {'visible' if expected_visible else 'hidden'})"
                    )
            existing_exact.add(label)
    return existing_exact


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
            existing_exact = validate_action_tracks(root, name, actions)
            # The converter uses a foot pivot. Map it into a logical 80px cell.
            for t in root.findall("track"):
                if t.findtext("name", "") in existing_exact:
                    continue
                for frame in t.findall("t"):
                    for key, offset in (("x", 40), ("y", 76), ("sx", 0), ("sy", 0)):
                        field = frame.find(key)
                        if field is not None:
                            field.text = str(round(float(field.text)*scale + offset, 6))
            stop = 0
            for label, length in actions:
                start, stop = stop, stop + length
                if label in existing_exact:
                    continue
                track = ET.SubElement(root, "track")
                ET.SubElement(track, "name").text = label
                for i in range(total):
                    ET.SubElement(ET.SubElement(track, "t"), "f").text = "0" if start <= i < stop else "-1"
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))


def stage_sage(work, folder):
    folder.mkdir(parents=True)
    plant = work / "plant/solarsage"
    for source, name, actions, count in (
        (plant / "out_final", "Solarsage",
         [("anim_idle", 70), ("anim_shooting", 69), ("anim_intro", 79), ("anim_plantfood", 59)], 74),
        (work / "zombie/solarsage_enlightened/out_final", "SolarsageEnlightened",
         [("anim_eat", 21), ("anim_intro", 31)], 51),
    ):
        path = source / "reanim" / (name + ".reanim")
        root = ET.fromstring("<root>" + path.read_text(encoding="utf8") + "</root>")
        if len(root.findall("track")) > 255 or len(validate_action_tracks(root, name, actions)) != len(actions):
            raise ValueError(name)
        images = {i.text for i in root.iter("i")}
        if name == "Solarsage" and any(key.endswith(("_23X8", "_9X9_2", "_13X13")) for key in images):
            raise ValueError("Solar Sage shadow or guide dot in export")
        if len(images) != count:
            raise ValueError(name)
        for key in images:
            if not key.isidentifier():
                raise ValueError(key)
            png = source / "parts_2x" / (key + ".png")
            with Image.open(png) as image, Image.open(source / "parts_1x" / png.name) as small:
                if image.mode != "RGBA" or image.size != tuple(2 * n for n in small.size):
                    raise ValueError(png)
                image.verify()
            shutil.copyfile(png, folder / png.name)
        for ref in root.iter("i"):
            ref.text = "ext_plants/solarsage/" + ref.text
        for track in root.findall("track"):
            if track.findtext("name").startswith("anim_"):
                continue
            for frame in track.findall("t"):
                for key, delta in (("x", 40), ("y", 76)):
                    value = frame.find(key)
                    if value is not None:
                        value.text = str(float(value.text) + delta)
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))
    icon = plant / "out_final/preview/solarsage_seed_icon_2x.png"
    with Image.open(icon) as image:
        if image.mode != "RGBA" or not image.getbbox():
            raise ValueError(icon)
        print("icon", image.size, image.getbbox())
    shutil.copyfile(icon, folder / "icon.png")
    sounds = folder / "sounds"
    sounds.mkdir()
    for action, ids in (("Intro", (305749144, 451881075)), ("Attack", (52106093, 1041167515)),
                        ("PlantFood", (723040766,)), ("Enlighten", (61925789, 354734089))):
        for i, asset in enumerate(ids, 1):
            wav = plant / "sounds_wwise" / f"Play_Plant_SolarSage_{action}_{asset}.wav"
            with wave.open(str(wav)) as audio:
                if audio.getparams()[:3] != (1, 2, 32000) or wav.stat().st_size >= 512 * 1024:
                    raise ValueError(wav)
            suffix = f"_{i}" if len(ids) > 1 else ""
            shutil.copyfile(wav, sounds / f"{action.lower()}{suffix}.wav")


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


SNAPDRAGON_EFFECT_ATLAS_RECTS = {
    "IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_01": (612, 1, 330, 174),
    "IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_02": (285, 1, 325, 177),
    "IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_03": (605, 348, 318, 172),
    "IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_04": (285, 180, 318, 174),
    "IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_05": (612, 177, 328, 169),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_125X90": (837, 522, 160, 115),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_137X96": (195, 496, 176, 123),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_150X103": (1, 466, 192, 132),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_160X38": (1, 736, 205, 49),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_163X108": (234, 356, 209, 138),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_180X113": (1, 319, 231, 145),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_1X1": (1020, 1, 2, 2),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_1X1_2": (1020, 5, 2, 2),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_1X1_3": (1020, 9, 2, 2),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_203X68": (575, 522, 260, 87),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_220X247": (1, 1, 282, 316),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_33X183": (944, 1, 42, 234),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_34X52": (107, 787, 44, 67),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_38X55": (955, 745, 49, 71),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_40X49": (1, 787, 51, 63),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_40X49_2": (54, 787, 51, 63),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_73X77": (443, 713, 94, 99),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_75X82": (345, 673, 96, 105),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_78X81": (883, 639, 100, 104),
    "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_83X83": (237, 621, 106, 106),
}


def stage_snapdragon(source, folder, repo):
    stage(source, folder, ("Snapdragon",), 40, 41, 1.0)
    work = source.parent
    fire_pam = work / "SNAPDRAGON_FIRE.PAM.json"
    burst_pam = work / "SNAPDRAGON_PLANTFOOD_FIREBALLS.PAM.json"
    atlas_path = work / "PLANTSNAPDRAGON_1536_00.png"
    for req in (fire_pam, burst_pam, atlas_path):
        if not req.is_file():
            raise FileNotFoundError(f"Missing Snapdragon asset: {req}")

    # Slice native flame & fireball textures from the 1536 atlas to exact 2x physical PNGs.
    with Image.open(atlas_path) as atlas:
        if atlas.mode != "RGBA" or atlas.size != (1024, 1024):
            raise ValueError(f"Expected 1024x1024 RGBA atlas, got {atlas.mode} {atlas.size}")
        for pam_path in (fire_pam, burst_pam):
            raw = json.loads(pam_path.read_text(encoding="utf-8"))
            for img in raw["image"]:
                img_id = img["id"]
                if img_id not in SNAPDRAGON_EFFECT_ATLAS_RECTS:
                    raise KeyError(f"Missing atlas rect for {img_id}")
                ax, ay, aw, ah = SNAPDRAGON_EFFECT_ATLAS_RECTS[img_id]
                lw = max(1, int(round(float(img["dimension"]["width"]))))
                lh = max(1, int(round(float(img["dimension"]["height"]))))
                w2, h2 = lw * 2, lh * 2
                if not (0 < w2 <= 4096 and 0 < h2 <= 4096):
                    raise ValueError(f"Invalid 2x dimensions for {img_id}: {w2}x{h2}")
                patch = atlas.crop((ax, ay, ax + aw, ay + ah)).convert("RGBA")
                physical = patch.resize((w2, h2), Image.Resampling.LANCZOS)
                physical.save(folder / f"{img_id}.png")

    p2r_path = repo / "Tools/Scripts/pam2reanim/PAM-to-Reanim.py"
    spec = importlib.util.spec_from_file_location("pam_to_reanim", p2r_path)
    p2r = importlib.util.module_from_spec(spec)
    sys.modules["pam_to_reanim"] = p2r
    spec.loader.exec_module(p2r)

    import math

    def rewrite_and_validate(reanim_path, max_tracks=192):
        root = ET.fromstring("<root>" + reanim_path.read_text(encoding="utf-8") + "</root>")
        tracks = root.findall("track")
        if not (1 <= len(tracks) <= max_tracks):
            raise ValueError(f"{reanim_path.name}: track count {len(tracks)} out of [1, {max_tracks}]")
        frame_counts = {len(t.findall("t")) for t in tracks}
        if len(frame_counts) != 1 or next(iter(frame_counts)) <= 0:
            raise ValueError(f"{reanim_path.name}: inconsistent frame counts {frame_counts}")
        refs = list(root.iter("i"))
        for ref in refs:
            if not ref.text:
                continue
            png = folder / (ref.text + ".png")
            if not png.is_file():
                raise ValueError(f"{reanim_path.name}: missing texture {png.name}")
            with Image.open(png) as part:
                if any(d <= 0 or d > 4096 or d % 2 for d in part.size):
                    raise ValueError(f"Invalid 2x dimensions: {png} {part.size}")
            ref.text = "ext_plants/snapdragon/" + ref.text

        # Validate zero chirality-flip shear / singular collapse across every visible adjacent frame pair.
        for tr in tracks:
            tname = (tr.find("name").text or "") if tr.find("name") is not None else ""
            cur = p2r.ParsedFrame()
            parsed = []
            for node in tr.findall("t"):
                fr = cur.copy()
                for field in p2r.FIELD_ORDER:
                    ch = node.find(field)
                    if ch is not None and ch.text is not None:
                        setattr(fr, field, ch.text if field == "i" else float(ch.text))
                cur = fr
                parsed.append(fr.copy())
            for idx in range(len(parsed) - 1):
                a, b = parsed[idx], parsed[idx + 1]
                if a.f < 0 or b.f < 0 or a.a <= 0.001 or b.a <= 0.001:
                    continue
                if abs(b.kx - a.kx) > 60.0 or abs(b.ky - a.ky) > 60.0:
                    raise ValueError(
                        f"{reanim_path.name}: track {tname!r} frame {idx}->{idx+1} has angle jump "
                        f"dkx={b.kx - a.kx:.1f}, dky={b.ky - a.ky:.1f}"
                    )
                mid = {
                    "x": 0.5 * (a.x + b.x), "y": 0.5 * (a.y + b.y),
                    "sx": 0.5 * (a.sx + b.sx), "sy": 0.5 * (a.sy + b.sy),
                    "kx": 0.5 * (a.kx + b.kx), "ky": 0.5 * (a.ky + b.ky),
                }
                ma = p2r.compose_matrix(a.__dict__)
                mb = p2r.compose_matrix(b.__dict__)
                mm = p2r.compose_matrix(mid)
                da = abs(ma[0] * ma[3] - ma[1] * ma[2])
                db = abs(mb[0] * mb[3] - mb[1] * mb[2])
                dm = abs(mm[0] * mm[3] - mm[1] * mm[2])
                if min(da, db) > 0.01 and dm < 0.35 * min(da, db):
                    raise ValueError(
                        f"{reanim_path.name}: track {tname!r} frame {idx}->{idx+1} collapses "
                        f"(|det| {da:.3f} -> {dm:.3f} -> {db:.3f})"
                    )

        reanim_path.write_bytes(b"".join(ET.tostring(t) for t in root))
        print(f"{reanim_path.name}: {len(tracks)} tracks, {next(iter(frame_counts))} frames, {len({r.text for r in refs if r.text})} textures (0 flip/collapse intervals)")

    def strip_and_split_flip_tracks(cols, total_frames, scale, anchor, drop_suffixes):
        world = p2r.global_matrix(scale, anchor)
        cleaned = {}
        for name, column in cols.items():
            # Drop invisible 1x1 dummy anchors and pale mask overlays.
            first_leaf = next((lf for lf in column if lf is not None), None)
            if first_leaf is None:
                continue
            if any(first_leaf.image_id.endswith(suf) for suf in drop_suffixes):
                continue
            seg = 0
            seg_col = [None] * total_frames
            prev_det = None
            prev_kx = None
            prev_ky = None
            for fi, lf in enumerate(column):
                if lf is None:
                    prev_det = prev_kx = prev_ky = None
                    continue
                mat = p2r.mat_mul(world, lf.mat)
                det = mat[0] * mat[3] - mat[1] * mat[2]
                dec = p2r.decompose_matrix(mat, prev_kx, prev_ky)
                need_split = False
                if prev_det is not None and (det * prev_det < 0.0):
                    need_split = True
                elif prev_kx is not None and (abs(dec["kx"] - prev_kx) > 60.0 or abs(dec["ky"] - prev_ky) > 60.0):
                    need_split = True
                if need_split:
                    if any(x is not None for x in seg_col):
                        cleaned[f"{name}__s{seg}"] = seg_col
                    seg += 1
                    seg_col = [None] * total_frames
                    dec = p2r.decompose_matrix(mat, None, None)
                seg_col[fi] = p2r.Leaf(
                    key=lf.key + (seg,),
                    track_name=f"{name}__s{seg}",
                    image_id=lf.image_id,
                    mat=lf.mat,
                    alpha=lf.alpha,
                    sprite_name=lf.sprite_name,
                )
                prev_det = det
                prev_kx = dec["kx"]
                prev_ky = dec["ky"]
            if any(x is not None for x in seg_col):
                cleaned[f"{name}__s{seg}"] = seg_col
        return cleaned

    def make_linear_track(root_el, track_name, total_frames, frame_fn):
        tr = ET.SubElement(root_el, "track")
        ET.SubElement(tr, "name").text = track_name
        for i in range(total_frames):
            t_el = ET.SubElement(tr, "t")
            spec = frame_fn(i)
            if spec is None:
                ET.SubElement(t_el, "f").text = "-1"
                continue
            x, y, sx, sy, kx, ky, alpha, img_id = spec
            ET.SubElement(t_el, "x").text = str(round(x, 4))
            ET.SubElement(t_el, "y").text = str(round(y, 4))
            ET.SubElement(t_el, "sx").text = str(round(sx, 4))
            ET.SubElement(t_el, "sy").text = str(round(sy, 4))
            ET.SubElement(t_el, "kx").text = str(round(kx, 4))
            ET.SubElement(t_el, "ky").text = str(round(ky, 4))
            ET.SubElement(t_el, "f").text = "0"
            ET.SubElement(t_el, "a").text = str(round(max(0.0, min(1.0, alpha)), 4))
            ET.SubElement(t_el, "i").text = img_id

    orange_jets = [
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_125X90", 125.0, 90.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_137X96", 137.0, 96.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_150X103", 150.0, 103.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_163X108", 163.0, 108.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_180X113", 180.0, 113.0),
    ]
    pf_fireballs = [
        ("IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_01", 258.0, 136.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_02", 254.0, 138.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_03", 248.0, 134.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_04", 248.0, 136.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_PLANTFOOD_FIREBALLS_SNAPDRAGON_PLANTFOOD_FIREBALL_FRAME_05", 256.0, 132.0),
    ]

    # 1) 0-2 star per-row 1x2 breath (25 frames, 100% native organic flame textures, <= 45 tracks):
    #    Drops Flash-mask flat-edged bars (160X38, 203X68, 33X183) and invisible 1X1 anchors so
    #    every row renders rich, organic billowing orange-gold fire sweeping across cols +1..+2.
    fire_doc = p2r.PamDocument(fire_pam, ())
    fire_act = fire_doc.find_label("animation")
    fire_cols = {}
    p2r.build_columns(fire_doc, fire_act, fire_cols, fire_act.frame_count, 0, "")
    fire_scale = 0.46
    fire_anchor = (185.0, 198.0)
    fire_cols = strip_and_split_flip_tracks(
        fire_cols, fire_act.frame_count, fire_scale, fire_anchor,
        ("_1X1", "_1X1_2", "_1X1_3", "_33X183", "_160X38", "_203X68"),
    )
    fire_reanim = folder / "SnapdragonFire.reanim"
    p2r.write_reanim(fire_reanim, fire_doc.fps, fire_cols, {}, fire_scale, fire_anchor)

    fire_root = ET.fromstring("<root>" + fire_reanim.read_text(encoding="utf-8") + "</root>")
    jet_holder = ET.Element("root")
    nf = fire_act.frame_count

    # Organic rich orange-red flame jets (FIRE_125X90..180X113) sweeping smoothly across cols +1..+2 (x in [4..178], y in [-42..+42])
    def regular_jet_plume(i):
        if i >= nf - 1:
            return None
        prog = i / float(nf - 2)
        img_id, lw, lh = orange_jets[(i // 2) % len(orange_jets)]
        sx = 0.46 + 0.24 * math.sin(prog * math.pi)
        sy = 0.50 + 0.24 * math.sin(prog * math.pi)
        x = -2.0 + prog * 44.0
        y = -0.5 * lh * sy + 3.0 * math.sin(prog * math.pi * 2.0)
        alpha = min(1.0, (i + 1) / 3.0) if prog < 0.68 else max(0.0, 1.0 - (prog - 0.68) / 0.32)
        return (x, y, sx, sy, 0.0, 0.0, alpha * 0.90, img_id)

    def regular_jet_main(i):
        if i >= nf - 1:
            return None
        prog = i / float(nf - 2)
        img_id, lw, lh = orange_jets[min(len(orange_jets) - 1, int(prog * len(orange_jets)))]
        sx = 0.52 + 0.28 * math.sin(min(1.0, prog * 1.1) * math.pi * 0.72)
        sy = 0.54 + 0.26 * math.sin(min(1.0, prog * 1.1) * math.pi * 0.72)
        x = 6.0 + prog * 72.0
        y = -0.5 * lh * sy
        alpha = min(1.0, (i + 1) / 2.5) if prog < 0.72 else max(0.0, 1.0 - (prog - 0.72) / 0.28)
        return (x, y, sx, sy, 0.0, 0.0, alpha, img_id)

    def regular_jet_glow(i):
        if i >= nf - 1:
            return None
        prog = i / float(nf - 2)
        s = 0.65 + 0.35 * math.sin(prog * math.pi)
        x = 18.0 + prog * 88.0
        y = -0.5 * 83.0 * s
        alpha = min(1.0, (i + 1) / 3.0) if prog < 0.70 else max(0.0, 1.0 - (prog - 0.70) / 0.30)
        return (x, y, s, s, 0.0, 0.0, alpha * 0.85, "IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_83X83")

    make_linear_track(jet_holder, "snap_orange_jet_glow", nf, regular_jet_glow)
    make_linear_track(jet_holder, "snap_orange_jet_plume", nf, regular_jet_plume)
    make_linear_track(jet_holder, "snap_orange_jet_main", nf, regular_jet_main)
    for offset, tr in enumerate(list(jet_holder)):
        fire_root.insert(1 + offset, tr)
    fire_reanim.write_bytes(b"".join(ET.tostring(t) for t in fire_root))
    rewrite_and_validate(fire_reanim)

    # 2) 3-star per-row 1x3 Explosive Dragon Breath (26 frames, 100% native organic fireballs & plumes):
    #    Strictly 1-row tall (y in [-46..+46]) and 3-cols wide (x in [4..265]) with zero square flash artifacts.
    burst_reanim = folder / "SnapdragonBurst.reanim"
    nb = 26
    burst_root = ET.Element("root")
    ET.SubElement(burst_root, "fps").text = "24"

    # 3 staggered billowing orange flame plumes covering cols +1, +2, +3
    for plume_idx, (start_f, x0, x1, y_off, peak_s) in enumerate((
        (0, 0.0, 74.0, -4.0, 0.72),
        (2, 34.0, 134.0, 4.0, 0.82),
        (4, 72.0, 178.0, -2.0, 0.86),
    )):
        def make_plume_fn(sf=start_f, sx0=x0, sx1=x1, yo=y_off, ps=peak_s, pidx=plume_idx):
            def fn(i):
                if i < sf or i >= nb - 1:
                    return None
                prog = (i - sf) / float(max(1, nb - 2 - sf))
                img_id, lw, lh = orange_jets[(i + pidx) % len(orange_jets)]
                scale = ps * (0.58 + 0.42 * math.sin(min(1.0, prog * 1.1) * math.pi * 0.78))
                x = sx0 + (sx1 - sx0) * prog
                y = yo - 0.5 * lh * scale
                alpha = min(1.0, (i - sf + 1) / 3.0) if prog < 0.74 else max(0.0, 1.0 - (prog - 0.74) / 0.26)
                return (x, y, scale, scale * 0.92, 0.0, 0.0, alpha * 0.94, img_id)
            return fn
        make_linear_track(burst_root, f"burst_orange_plume_{plume_idx}", nb, make_plume_fn())

    # Soft orange glow trails (FIRE_83X83 & FIRE_78X81)
    for glow_idx, (img_id, gw, gh, x0, x1, yo) in enumerate((
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_83X83", 83.0, 83.0, 12.0, 152.0, -4.0),
        ("IMAGE_EFFECTS_SNAPDRAGON_FIRE_SNAPDRAGON_FIRE_78X81", 78.0, 81.0, 48.0, 218.0, 4.0),
    )):
        def make_glow_fn(iid=img_id, h=gh, gx0=x0, gx1=x1, gyo=yo):
            def fn(i):
                if i >= nb - 1:
                    return None
                prog = i / float(nb - 2)
                s = 0.80 + 0.45 * math.sin(prog * math.pi)
                x = gx0 + (gx1 - gx0) * prog
                y = gyo - 0.5 * h * s
                alpha = min(1.0, (i + 1) / 3.0) if prog < 0.72 else max(0.0, 1.0 - (prog - 0.72) / 0.28)
                return (x, y, s, s, 0.0, 0.0, alpha * 0.88, iid)
            return fn
        make_linear_track(burst_root, f"burst_glow_{glow_idx}", nb, make_glow_fn())

    # Primary huge Plant Food dragon fireball sweeping across cols +1..+3
    def burst_fireball_main(i):
        if i >= nb - 1:
            return None
        prog = i / float(nb - 2)
        img_id, lw, lh = pf_fireballs[(i // 2) % len(pf_fireballs)]
        scale = 0.48 + 0.14 * math.sin(prog * math.pi)
        x = 6.0 + prog * 144.0
        y = -0.5 * lh * scale
        alpha = min(1.0, (i + 1) / 2.0) if prog < 0.78 else max(0.0, 1.0 - (prog - 0.78) / 0.22)
        return (x, y, scale, scale, 0.0, 0.0, alpha, img_id)

    make_linear_track(burst_root, "burst_dragon_fireball", nb, burst_fireball_main)

    # Secondary trailing dragon fireball burst at col +2..+3 (organic fireball swell, zero hard square edges)
    def burst_fireball_surge(i):
        if i < 6 or i >= nb - 1:
            return None
        prog = (i - 6) / float(nb - 8)
        img_id, lw, lh = pf_fireballs[((i + 2) // 2) % len(pf_fireballs)]
        scale = 0.42 + 0.18 * math.sin(prog * math.pi * 0.8)
        x = 46.0 + prog * 114.0
        y = -0.5 * lh * scale + 2.0 * math.sin(prog * math.pi * 2.0)
        alpha = min(1.0, (i - 5) / 3.0) if prog < 0.65 else max(0.0, 1.0 - (prog - 0.65) / 0.35)
        return (x, y, scale, scale, 0.0, 0.0, alpha * 0.85, img_id)

    make_linear_track(burst_root, "burst_dragon_fireball_surge", nb, burst_fireball_surge)
    burst_reanim.write_bytes(b"".join(ET.tostring(t) for t in burst_root))
    rewrite_and_validate(burst_reanim)

    # Strictly 5 selected WAVs (never charge_1.wav).
    sounds_src = work / "sounds/sounds_selected"
    for name in ("fire_1.wav", "fire_2.wav", "fire_3.wav", "burst_1.wav", "burst_2.wav"):
        stage_wave(sounds_src / name, folder / "sounds", name)
    if (folder / "sounds/charge_1.wav").exists():
        raise ValueError("charge_1.wav must not be staged")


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
    parser.add_argument("--snapdragon", type=Path, help="Pre-scaled Snapdragon conversion output (requires --base-pak)")
    parser.add_argument("--base-pak", type=Path, help="Replace the selected unit in an existing extension pak")
    parser.add_argument("--runtime-dir", type=Path, help="Copy only to this runtime instead of Release and local resource folders")
    parser.add_argument("--solar-sage", action="store_true", help="Use offline work root as source")
    args = parser.parse_args()
    if args.solar_sage and (not args.base_pak or any(v for k, v in vars(args).items()
            if k not in ("source", "solar_sage", "base_pak", "runtime_dir"))):
        parser.error("--solar-sage requires --base-pak and one target only")
    repo = Path(__file__).resolve().parents[2]
    work = args.source.resolve()
    if work.is_relative_to(repo):
        parser.error("Use an external conversion directory")
    if args.snapdragon and (not args.base_pak or any((args.explorer, args.puppeteer, args.reed_bolts, args.lightning_reed, args.bonkchoy,
                                                      args.primal, args.primal_pea, args.iceberg, args.sounds, args.freeze))):
        parser.error("--snapdragon requires --base-pak and one target only")
    if args.explorer and (not args.base_pak or any((args.puppeteer, args.snapdragon, args.reed_bolts, args.lightning_reed, args.bonkchoy,
                                                    args.primal, args.primal_pea, args.iceberg, args.sounds, args.freeze))):
        parser.error("--explorer requires --base-pak and one target only")
    if args.puppeteer and (not args.base_pak or any((args.explorer, args.snapdragon, args.reed_bolts, args.lightning_reed, args.bonkchoy,
                                                     args.primal, args.primal_pea, args.iceberg, args.sounds, args.freeze))):
        parser.error("--puppeteer requires --base-pak and one target only")
    if args.reed_bolts and (not args.base_pak or args.puppeteer or args.snapdragon or args.lightning_reed or args.bonkchoy or args.primal or args.primal_pea or args.iceberg):
        parser.error("--reed-bolts requires --base-pak and one target only")
    if args.lightning_reed and (not args.base_pak or args.puppeteer or args.snapdragon or args.bonkchoy or args.primal or args.primal_pea or args.iceberg):
        parser.error("--lightning-reed requires a complete --base-pak and one target only")
    if args.bonkchoy and (not args.base_pak or args.puppeteer or args.snapdragon or args.primal or args.primal_pea or args.iceberg):
        parser.error("--bonkchoy requires a complete --base-pak and one target only")
    staging = repo / "local" if args.solar_sage else work
    output = staging / "ext_plants.pak"
    sounds = args.sounds
    if sounds is None and not args.solar_sage:
        for candidate in (work.parent / "sounds", work.parent):
            if (candidate / "throw_1.wav").exists():
                sounds = candidate
                break
    with tempfile.TemporaryDirectory(dir=staging) as tmp:
        folder = Path(tmp) / "ext_plants/bloomerang"
        primal = args.primal or work.parent.parent / "primalsunflower/out"
        if args.solar_sage:
            retain_assets(args.base_pak, Path(tmp), "solarsage")
            for unit in ("bloomerang", "iceberg", "primalsunflower", "primalpeashooter",
                         "bonkchoy", "lightningreed", "snapdragon"):
                if not (folder.parent / unit / "icon.png").is_file():
                    raise ValueError(f"Missing base unit: {unit}")
            for required in ("explorer/ZombieExplorer.reanim", "explorer/ExplorerTorchProj.reanim",
                             "explorer/sounds/burn_plant.wav", "puppeteer/Puppeteer.reanim", "puppeteer/Puppet.reanim"):
                if not (folder.parent / required).is_file():
                    raise ValueError(f"Missing base asset: {required}")
            stage_sage(work, folder.parent / "solarsage")
        elif args.explorer:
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
        elif args.snapdragon:
            retain_assets(args.base_pak, Path(tmp), "snapdragon")
            for unit in ("bloomerang", "iceberg", "primalsunflower", "primalpeashooter", "bonkchoy", "lightningreed"):
                if not (folder.parent / unit / "icon.png").is_file():
                    raise ValueError(f"Missing base unit: {unit}")
            for req in ("explorer/ZombieExplorer.reanim", "explorer/ExplorerTorchProj.reanim", "explorer/sounds/burn_plant.wav",
                        "puppeteer/Puppeteer.reanim", "puppeteer/Puppet.reanim"):
                if not (folder.parent / req).is_file():
                    raise ValueError(f"Missing base asset: {req}")
            stage_snapdragon(args.snapdragon, folder.parent / "snapdragon", repo)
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
        if (args.base_pak and not args.solar_sage and not args.explorer and not args.puppeteer and not args.snapdragon and not args.primal_pea and not args.bonkchoy and not args.lightning_reed and not args.reed_bolts) or (not args.base_pak and (args.primal or primal.is_dir())):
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
            with tempfile.TemporaryDirectory(dir=staging) as check:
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
