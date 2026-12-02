#!/usr/bin/env python3
import argparse
import json
import re
import runpy
import shutil
import tempfile
import zipfile
from pathlib import Path, PurePosixPath
from xml.etree import ElementTree

from PIL import Image, ImageFont


ROOT = Path(__file__).resolve().parents[2]
COMPAT = runpy.run_path(str(ROOT / "client/scripts/make-compat-overrides.py"))


def write_strings(source, properties):
    text = source.read_text(encoding="gbk")
    # The patch has a stray B immediately before this key.
    text = text.replace("\nB[CLICK_TO_START]", "\n[CLICK_TO_START]")
    strings = COMPAT["parse_strings"](text)
    overrides = COMPAT["build_overrides"](strings)
    # default.xml is in English and is loaded after LawnStrings.txt.
    overrides.update({
        key: strings[key]
        for key in ("DIALOG_BUTTON_YES", "DIALOG_BUTTON_NO", "DIALOG_BUTTON_OK", "DIALOG_BUTTON_CANCEL")
    })
    overrides.update({
        "NOT_ENCOUNTERED_YET": "（尚未遇到）",
        "ZEN_SELL_HEADER": "确定出售？",
        "ZOMBATAR_PAGE": "第 %d / %d 页",
    })
    with (ROOT / "config/relay-zh-CN.json").open(encoding="utf-8") as translations:
        overrides.update(json.load(translations))
    (properties / "LawnStrings.txt").write_text(text, encoding="utf-8", newline="\n")
    COMPAT["write_overrides"](overrides, properties / "pvz-portable.xml", False)
    return sorted({
        char for char in text + "".join(overrides.values())
        if ord(char) > 255 and not char.isspace()
    })


def write_atlas(font, characters, stroke, color, output):
    glyphs = []
    missing_mask, _ = font.getmask2("\U0010ffff", mode="L", anchor="ls", stroke_width=stroke)
    missing = (missing_mask.size, bytes(missing_mask))
    for char in characters:
        mask, (left, top) = font.getmask2(char, mode="L", anchor="ls", stroke_width=stroke)
        data = bytes(mask)
        if (mask.size, data) == missing or mask.getbbox() is None:
            raise ValueError(f"font has no visible glyph for {char!r} (U+{ord(char):04X})")
        glyphs.append((Image.frombytes("L", mask.size, data), left, top))

    cell_width = max(mask.width for mask, _, _ in glyphs) + 2
    cell_height = max(mask.height for mask, _, _ in glyphs) + 2
    columns = min(len(glyphs), 1536 // cell_width)
    rows = (len(glyphs) + columns - 1) // columns
    if rows * cell_height > 2048:
        raise ValueError("glyph atlas exceeds 2048 pixels in height")

    atlas = Image.new("RGBA", (columns * cell_width, rows * cell_height))
    rects = []
    offsets = []
    for index, (mask, left, top) in enumerate(glyphs):
        x = index % columns * cell_width + 1
        y = index // columns * cell_height + 1
        glyph = Image.new("RGBA", mask.size, color)
        glyph.putalpha(mask)
        atlas.paste(glyph, (x, y))
        rects.append(f"({x}, {y}, {mask.width}, {mask.height})")
        offsets.append((left, top))
    atlas.save(output)
    return rects, offsets


def write_font(path, original, ttf, characters):
    characters = [char for char in characters if char not in original]
    if not characters:
        return
    point_size = re.search(r"LayerSetPointSize\s+Main\s+(\d+);", original)
    layer_ascent = re.search(r"LayerSetAscent\s+Main\s+(\d+);", original)
    if not point_size or not layer_ascent:
        raise ValueError(f"missing font metrics in {path.name}")
    size = int(point_size[1])
    ascent = int(layer_ascent[1])
    font = ImageFont.truetype(ttf, size)
    widths = ", ".join(str(round(font.getlength(char))) for char in characters)
    commands = ["Define LocalCharacters (" + ", ".join(f"'{char}'" for char in characters) + ");"]

    layers = []
    if re.search(r"\bCreateLayer\s+Outline\s*;", original):
        layers.append(("LocalOutline", max(1, size // 16), (0, 0, 0)))
    layers.append(("LocalMain", 0, (255, 255, 255)))

    for layer, stroke, color in layers:
        atlas = f"{path.stem.lower()}-{layer.lower()}.png"
        rects, offsets = write_atlas(font, characters, stroke, color, path.with_name(atlas))
        positions = ", ".join(f"({left}, {ascent + top})" for left, top in offsets)
        commands.extend((
            f"CreateLayer {layer};",
            f"LayerSetImage {layer} '{atlas}';",
            f"LayerSetAscent {layer} {ascent};",
            f"LayerSetPointSize {layer} {size};",
            # Keep the original layers in charge of line height.
            f"LayerSetHeight {layer} 1;",
            f"LayerSetCharWidths {layer} LocalCharacters ({widths});",
            f"LayerSetImageMap {layer} LocalCharacters ({', '.join(rects)});",
            f"LayerSetCharOffsets {layer} LocalCharacters ({positions});",
        ))
    path.with_suffix(".txt.local").write_text("\n".join(commands) + "\n", encoding="utf-8")


def prepare(source, ttf, output):
    output.mkdir(parents=True, exist_ok=True)
    data = output / "data"
    properties = output / "properties"
    data.mkdir()
    properties.mkdir()
    shutil.copyfile(source / "main.pak", output / "main.pak")
    for name in ("default.xml", "partner_logo.jpg"):
        shutil.copyfile(source / "properties" / name, properties / name)
    characters = write_strings(source / "properties/LawnStrings.txt", properties)

    with (output / "main.pak").open("rb") as pak:
        records = COMPAT["read_pak_index"](pak)
        data_start = pak.tell()
        if "properties/lawnstrings.txt" in records:
            raise ValueError("expected the Steam Chinese patch with a separate LawnStrings.txt")

        def read_entry(name, encoding):
            offset, length = records[name.lower()]
            pak.seek(data_start + offset)
            return COMPAT["read_xor"](pak, length).decode(encoding)

        manifest = ElementTree.fromstring(read_entry("properties/resources.xml", "utf-8"))
        font_names = sorted({item.attrib["path"] for item in manifest.iter("Font")})
        for name in font_names:
            if PurePosixPath(name).name != name or not name.endswith(".txt"):
                raise ValueError(f"unexpected font resource name: {name}")
            original = read_entry(f"data/{name}", "cp1252")
            write_font(data / name, original, ttf, characters)
    return len(font_names), len(characters)


def main():
    parser = argparse.ArgumentParser(description="Prepare Steam 1096 Simplified Chinese assets for the PVZ client.")
    parser.add_argument("patch", type=Path, help="extracted v1.2.0.1096_Steam_CN_V2_Offline directory")
    parser.add_argument("font", type=Path, help="path to the local 方正少儿_GBK.ttf file")
    parser.add_argument("--output", type=Path, default=ROOT / "local/zh-CN")
    parser.add_argument("--zip", type=Path, help="optional path for an Android resource-import ZIP")
    args = parser.parse_args()
    source = args.patch.resolve()
    output = args.output.resolve()
    if output == source or source in output.parents:
        parser.error("the output directory must be outside the source patch")
    zip_path = args.zip.resolve() if args.zip else None
    if zip_path and (source in zip_path.parents or zip_path.suffix.lower() != ".zip"):
        parser.error("--zip must point to a ZIP file outside the source patch")

    try:
        output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=output.parent, prefix=".zh-cn-") as temp:
            staging = Path(temp)
            fonts, characters = prepare(source, args.font, staging)
            files = sorted(path for path in staging.rglob("*") if path.is_file())
            if zip_path:
                zip_path.parent.mkdir(parents=True, exist_ok=True)
                with tempfile.TemporaryDirectory(dir=zip_path.parent, prefix=".zh-cn-zip-") as archive_dir:
                    archive = Path(archive_dir) / zip_path.name
                    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zipped:
                        for path in files:
                            zipped.write(path, path.relative_to(staging))
                    archive.replace(zip_path)
            for path in files:
                target = output / path.relative_to(staging)
                target.parent.mkdir(parents=True, exist_ok=True)
                path.replace(target)
    except (OSError, ValueError, KeyError, ElementTree.ParseError) as error:
        parser.exit(1, f"error: {error}\n")
    print(f"Prepared {fonts} font descriptors and {characters} glyphs in {output}")
    if zip_path:
        print(f"Wrote {zip_path}")


if __name__ == "__main__":
    main()
