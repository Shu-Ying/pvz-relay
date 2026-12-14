"""Stage converted parts and add the animation markers expected by the engine."""
import argparse
from pathlib import Path
import shutil
import tempfile
import wave
import xml.etree.ElementTree as ET

from PIL import Image, ImageOps
from pack_pak import pack_pak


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
        if (audio.getnchannels(), audio.getsampwidth(), audio.getcomptype()) != (1, 2, "NONE") or rate not in (32000, 44100):
            raise ValueError(f"{name}: expected mono PCM16 at 32000 or 44100 Hz")
        if not 0 < frames <= (512 * 1024 - 44) // 2:
            raise ValueError(f"{name}: outside the runtime WAV size limit")
        pcm = audio.readframes(frames)
        if len(pcm) != frames * 2:
            raise ValueError(f"{name}: truncated PCM")
    # Rebuild a canonical PCM header, dropping encoder metadata.
    with wave.open(str(folder / name), "wb") as out:
        out.setparams((1, 2, rate, frames, "NONE", "not compressed"))
        out.writeframes(pcm)
    print(f"{name}: {frames} frames, {rate} Hz")


def stage(source, folder, names, idle, attack, scale):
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
            total = idle + attack
            if any(len(t.findall("t")) != total for t in root.findall("track")):
                raise ValueError(f"{name}: expected {idle} idle and {attack} attack frames")
            # The converter uses a foot pivot. Map it into a logical 80px cell.
            for t in root.findall("track"):
                for frame in t.findall("t"):
                    for key, offset in (("x", 40), ("y", 76), ("sx", 0), ("sy", 0)):
                        field = frame.find(key)
                        if field is not None:
                            field.text = str(round(float(field.text)*scale + offset, 6))
            for label, start, stop in (("anim_idle", 0, idle), ("anim_shooting", idle, total)):
                track = ET.SubElement(root, "track")
                ET.SubElement(track, "name").text = label
                for i in range(total):
                    ET.SubElement(ET.SubElement(track, "t"), "f").text = "0" if start <= i < stop else "-1"
        (folder / path.name).write_bytes(b"".join(ET.tostring(t) for t in root))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("--sounds", type=Path, help="Directory containing hit_1..2 and throw_1..3 WAVs")
    parser.add_argument("--iceberg", type=Path, help="Iceberg Lettuce conversion output")
    parser.add_argument("--freeze", type=Path, help="Override the source freeze WAV")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[2]
    work = args.source.resolve()
    if work.is_relative_to(repo):
        parser.error("Use an external conversion directory")
    output = work / "ext_plants.pak"
    sounds = args.sounds
    if sounds is None:
        for candidate in (work.parent / "sounds", work.parent):
            if (candidate / "throw_1.wav").exists():
                sounds = candidate
                break
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        folder = Path(tmp) / "ext_plants/bloomerang"
        stage(work, folder, ("Bloomerang", "BloomerangProjectile", "BloomerangProjectileHit"), 52, 40, 0.60)
        iceberg = args.iceberg or work.parent.parent / "iceberg/out"
        if args.iceberg or iceberg.is_dir():
            dest = folder.parent / "iceberg"
            stage(iceberg, dest, ("IcebergLettuce",), 119, 45, 0.80)
            freeze = args.freeze or iceberg.parent / "sounds/freeze.wav"
            if not args.freeze and not freeze.exists():
                freeze = iceberg.parent / "freeze.wav"
            if args.freeze or freeze.exists():
                stage_wave(freeze, dest / "sounds", "freeze.wav")
            else:
                print("No freeze WAV, using FOLEY_FROZEN")
        if sounds:
            stage_sounds(sounds, folder / "sounds")
        pack_pak(Path(tmp), output)
    runtime = repo / "build/windows/Release"
    runtime.mkdir(parents=True, exist_ok=True)
    shutil.copy2(output, runtime)
    for locale in ("zh-CN", "en-US"):
        target = repo / "local" / locale
        if (target / "main.pak").exists():
            shutil.copy2(output, target)
    print(output, output.stat().st_size)
