#!/usr/bin/env python3
"""Pack a directory into a PopCap .pak archive (XOR 0xF7) for PvZ-Portable."""

import argparse
import struct
from pathlib import Path

XOR_TABLE = bytes(b ^ 0xF7 for b in range(256))
PAK_MAGIC = 0xBAC04AC0
FILEFLAGS_END = 0x80


def pack_pak(src_dir: Path, out_pak: Path) -> None:
    if not src_dir.is_dir():
        raise FileNotFoundError(f"未找到目录: {src_dir}")

    files = sorted(p for p in src_dir.rglob("*") if p.is_file())
    if not files:
        raise RuntimeError(f"目录为空: {src_dir}")

    header = bytearray(struct.pack("<II", PAK_MAGIC, 0))
    payloads: list[bytes] = []

    for p in files:
        rel_win = p.relative_to(src_dir).as_posix().replace("/", "\\")
        name_bytes = rel_win.encode("latin1")
        if len(name_bytes) >= 256:
            raise ValueError(f"路径过长 (>=256): {rel_win}")
        data = p.read_bytes()
        header.append(0x00)  # flags
        header.append(len(name_bytes))
        header.extend(name_bytes)
        header.extend(struct.pack("<IQ", len(data), 0))
        payloads.append(data)

    header.append(FILEFLAGS_END)

    out_pak.parent.mkdir(parents=True, exist_ok=True)
    with out_pak.open("wb") as f:
        f.write(bytes(header).translate(XOR_TABLE))
        for data in payloads:
            f.write(data.translate(XOR_TABLE))

    size_mb = out_pak.stat().st_size / (1024 * 1024)
    print(f"打包完成: {out_pak} ({len(files)} 个文件, {size_mb:.1f} MB)")


def main() -> None:
    parser = argparse.ArgumentParser(description="将目录打包为 PopCap .pak")
    parser.add_argument("input", nargs="?", default="hd_override", help="输入目录")
    parser.add_argument("-o", "--out", default="hd.pak", help="输出 .pak 路径")
    args = parser.parse_args()
    pack_pak(Path(args.input), Path(args.out))


if __name__ == "__main__":
    main()