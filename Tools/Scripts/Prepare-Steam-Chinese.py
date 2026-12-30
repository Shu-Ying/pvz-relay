#!/usr/bin/env python3
import argparse
import hashlib
import json
import os
import re
import runpy
import shutil
import tempfile
import uuid
import zipfile
from pathlib import Path, PurePosixPath
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[2]


def publish_file(source: Path, target: Path) -> None:
    # Windows renames can preserve the private staging directory's ACL.
    # Create the replacement beside its destination to inherit local permissions.
    if os.name != "nt":
        source.replace(target)
        return
    pending = target.with_name(f".zh-cn-{uuid.uuid4().hex}.tmp")
    with source.open("rb") as src:
        dest = pending.open("xb")
        try:
            with dest:
                shutil.copyfileobj(src, dest)
            pending.replace(target)
        finally:
            pending.unlink(missing_ok=True)


COMPAT = runpy.run_path(str(ROOT / "client/scripts/make-compat-overrides.py"))


def write_strings(text, properties):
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
    extra_glyphs = (
        "·—…「」『』（）【】"
        "镖莴苣冻冰山回旋优化修复新增调整移除兼容版本日志更新下载安装滚动联机同步提示设置奇妙惠"
    )
    return sorted({
        char for char in text + "".join(overrides.values()) + extra_glyphs
        if (ord(char) > 255 or char in ("\N{MIDDLE DOT}", "\N{MULTIPLICATION SIGN}")) and not char.isspace()
    })


def write_atlas(font, font_2x, characters, stroke, color, output):
    from PIL import Image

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
    atlas_2x = Image.new("RGBA", (atlas.width * 2, atlas.height * 2))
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

        mask_2x, (left_2x, top_2x) = font_2x.getmask2(characters[index], mode="L", anchor="ls", stroke_width=stroke * 2)
        opacity = Image.new("L", (mask.width * 2, mask.height * 2))
        pixels = Image.frombytes("L", mask_2x.size, bytes(mask_2x))
        # Anchor the high-resolution raster in its original glyph box. Keep layout and glyph bounds at 1x.
        opacity.paste(pixels, (left_2x - 2 * left, top_2x - 2 * top))
        glyph_2x = Image.new("RGBA", opacity.size, color)
        glyph_2x.putalpha(opacity)
        atlas_2x.paste(glyph_2x, (x * 2, y * 2))
    atlas.save(output)
    atlas_2x.save(output.parent / "hd-fonts" / output.name)
    return rects, offsets


def write_font(path, original, ttf, characters):
    from PIL import ImageFont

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
    font_2x = ImageFont.truetype(ttf, size * 2)
    widths = ", ".join(str(round(font.getlength(char))) for char in characters)
    commands = ["Define LocalCharacters (" + ", ".join(f"'{char}'" for char in characters) + ");"]

    layers = []
    if re.search(r"\bCreateLayer\s+Outline\s*;", original):
        layers.append(("LocalOutline", max(1, size // 16), (0, 0, 0)))
    layers.append(("LocalMain", 0, (255, 255, 255)))

    for layer, stroke, color in layers:
        atlas = f"{path.stem.lower()}-{layer.lower()}.png"
        rects, offsets = write_atlas(font, font_2x, characters, stroke, color, path.with_name(atlas))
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


def prepare(source, ttf, output, refresh=False):
    data = output / "data"
    properties = output / "properties"
    data.mkdir()
    (data / "hd-fonts").mkdir()
    properties.mkdir()
    if not refresh:
        shutil.copyfile(source / "main.pak", output / "main.pak")
        for name in ("default.xml", "partner_logo.jpg"):
            shutil.copyfile(source / "properties" / name, properties / name)
    strings = (source / "properties/LawnStrings.txt").read_text(encoding="utf-8" if refresh else "gbk")
    characters = write_strings(strings, properties)

    with (source / "main.pak").open("rb") as pak:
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
    shutil.copyfile(ttf, data / "zh-CN-font.ttf")
    return len(font_names), len(characters)


def refresh_signature():
    digest = hashlib.sha256()
    for path in (__file__, ROOT / "config/relay-zh-CN.json", ROOT / "client/scripts/make-compat-overrides.py"):
        digest.update(hashlib.sha256(Path(path).read_bytes()).digest())
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description="Prepare Steam 1096 Simplified Chinese assets for the PVZ client.")
    parser.add_argument("patch", type=Path, nargs="?", help="extracted v1.2.0.1096_Steam_CN_V2_Offline directory")
    parser.add_argument("font", type=Path, nargs="?", help="path to the local 方正少儿_GBK.ttf file")
    parser.add_argument("--refresh", action="store_true", help="refresh translations and fonts in prepared assets")
    parser.add_argument("--output", type=Path, default=ROOT / "local/zh-CN")
    parser.add_argument("--zip", type=Path, help="optional path for an Android resource-import ZIP")
    args = parser.parse_args()
    output = args.output.resolve()
    if args.refresh and (args.patch or args.font or args.zip):
        parser.error("--refresh uses the prepared resource directory and cached local font")
    if not args.refresh and (args.patch is None or args.font is None):
        parser.error("the extracted patch directory and font are required for initial preparation")
    source = output if args.refresh else args.patch.resolve()
    if not args.refresh and (output == source or source in output.parents):
        parser.error("the output directory must be outside the source patch")
    zip_path = args.zip.resolve() if args.zip else None
    if zip_path and (source in zip_path.parents or zip_path.suffix.lower() != ".zip"):
        parser.error("--zip must point to a ZIP file outside the source patch")

    try:
        signature = refresh_signature()
        stamp = output / ".translation-inputs.sha256"
        cached_font = ROOT / "local/zh-CN-font.ttf"
        if args.refresh and stamp.is_file() and stamp.read_text(encoding="ascii").strip() == signature:
            if ((output / "properties/pvz-portable.xml").is_file()
                    and (output / "data/zh-CN-font.ttf").is_file()
                    and any((output / "data").glob("*.txt.local"))):
                return
        font = cached_font if args.refresh else args.font.resolve()
        if args.refresh and not font.is_file():
            migrated_font = ROOT / "local/migration-sources/方正少儿_GBK.ttf"
            if migrated_font.is_file():
                font = migrated_font
        if not font.is_file():
            raise ValueError(f"missing font: {font}. Copy your Chinese TTF there once or run initial preparation. See docs/i18n_plan.md.")
        output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=output.parent, prefix=".zh-cn-") as temp:
            staging = Path(temp)
            fonts, characters = prepare(source, font, staging, args.refresh)
            files = sorted(path for path in staging.rglob("*") if path.is_file())
            if zip_path:
                zip_path.parent.mkdir(parents=True, exist_ok=True)
                with tempfile.TemporaryDirectory(dir=zip_path.parent, prefix=".zh-cn-zip-") as archive_dir:
                    archive = Path(archive_dir) / zip_path.name
                    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zipped:
                        for path in files:
                            zipped.write(path, path.relative_to(staging))
                    publish_file(archive, zip_path)
            for path in files:
                target = output / path.relative_to(staging)
                target.parent.mkdir(parents=True, exist_ok=True)
                publish_file(path, target)
            if not args.refresh and output == (ROOT / "local/zh-CN").resolve() and font != cached_font.resolve():
                shutil.copyfile(font, cached_font)
            stamp.write_text(signature + "\n", encoding="ascii")
    except ModuleNotFoundError as error:
        if error.name != "PIL":
            raise
        parser.exit(1, "error: install Pillow in the Python environment used for Chinese assets. See docs/i18n_plan.md.\n")
    except (OSError, ValueError, KeyError, ElementTree.ParseError) as error:
        parser.exit(1, f"error: {error}\n")
    print(f"Prepared {fonts} font descriptors and {characters} glyphs in {output}")
    if zip_path:
        print(f"Wrote {zip_path}")


if __name__ == "__main__":
    main()
