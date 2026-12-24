#!/usr/bin/env python3
"""Pre-seed the vcpkg FreeType source tarball from the official GitHub mirror.

vcpkg's freetype port downloads release archives from gitlab.freedesktop.org,
which frequently rate-limits GitHub Actions runner IPs with HTTP 429.
The official GitHub mirror (https://github.com/freetype/freetype) publishes
byte-identical git-archive tarballs for release tags (VER-X-Y-Z).

This script inspects the pinned vcpkg checkout's ports/freetype portfile,
downloads the matching release tarball from GitHub into the vcpkg downloads
directory, and keeps it only when its SHA-512 matches the portfile verbatim.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

DEFAULT_MIRROR_BASE_URL = "https://github.com/freetype/freetype/archive"
CHUNK_SIZE = 65536


def sha512_file(path: Path) -> str:
    digest = hashlib.sha512()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(CHUNK_SIZE)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest().lower()


def parse_freetype_port(vcpkg_root: Path) -> tuple[str, str, str] | None:
    port_dir = vcpkg_root / "ports" / "freetype"
    portfile_path = port_dir / "portfile.cmake"
    manifest_path = port_dir / "vcpkg.json"

    if not portfile_path.is_file():
        print(f"[seed-freetype] {portfile_path} not found; skipping.", file=sys.stderr)
        return None

    portfile = portfile_path.read_text(encoding="utf-8")
    match = re.search(r"vcpkg_from_gitlab\s*\((.*?)\)", portfile, flags=re.DOTALL)
    if not match:
        print("[seed-freetype] freetype portfile does not use vcpkg_from_gitlab; skipping.")
        return None

    block = match.group(1)
    if "gitlab.freedesktop.org" not in block or "freetype/freetype" not in block:
        print("[seed-freetype] freetype portfile does not reference gitlab.freedesktop.org/freetype/freetype; skipping.")
        return None

    sha_match = re.search(r"\bSHA512\s+([0-9a-fA-F]{128})\b", block)
    ref_match = re.search(r'\bREF\s+"?([^\s")]+)"?', block)
    if not sha_match or not ref_match:
        print("[seed-freetype] WARNING: Could not parse REF/SHA512 from freetype portfile; skipping.", file=sys.stderr)
        return None

    expected_sha512 = sha_match.group(1).lower()
    raw_ref = ref_match.group(1)

    resolved_ref = raw_ref
    if "${VERSION_HYPHEN}" in resolved_ref or "${VERSION}" in resolved_ref:
        if not manifest_path.is_file():
            print(f"[seed-freetype] WARNING: {manifest_path} not found; skipping.", file=sys.stderr)
            return None
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        version = (
            manifest.get("version")
            or manifest.get("version-semver")
            or manifest.get("version-string")
            or manifest.get("version-date")
        )
        if not isinstance(version, str) or not version.strip():
            print("[seed-freetype] WARNING: Could not resolve freetype version from vcpkg.json; skipping.", file=sys.stderr)
            return None
        version = version.strip()
        resolved_ref = resolved_ref.replace("${VERSION_HYPHEN}", version.replace(".", "-"))
        resolved_ref = resolved_ref.replace("${VERSION}", version)

    if "${" in resolved_ref or ".." in resolved_ref:
        print(f"[seed-freetype] WARNING: Unresolved REF '{resolved_ref}'; skipping.", file=sys.stderr)
        return None

    sanitized_ref = resolved_ref.replace("/", "_-")
    disambig_match = re.search(r'\bFILE_DISAMBIGUATOR\s+"?([^\s")]+)"?', block)
    if disambig_match:
        filename = f"freetype-freetype-{sanitized_ref}-{disambig_match.group(1)}.tar.gz"
    else:
        filename = f"freetype-freetype-{sanitized_ref}.tar.gz"

    return resolved_ref, filename, expected_sha512


def download_with_sha512(url: str, tmp_path: Path, attempts: int = 3) -> str:
    last_error: Exception | None = None
    for attempt in range(1, attempts + 1):
        digest = hashlib.sha512()
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "pvz-relay-ci"})
            with urllib.request.urlopen(req, timeout=60) as resp, tmp_path.open("wb") as out:
                while True:
                    chunk = resp.read(CHUNK_SIZE)
                    if not chunk:
                        break
                    out.write(chunk)
                    digest.update(chunk)
            return digest.hexdigest().lower()
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            last_error = exc
            if tmp_path.exists():
                tmp_path.unlink()
            if attempt < attempts:
                delay = 5 * attempt
                print(
                    f"[seed-freetype] Download attempt {attempt}/{attempts} failed ({exc}); retrying in {delay}s...",
                    file=sys.stderr,
                )
                time.sleep(delay)
    raise RuntimeError(f"Failed to download {url} after {attempts} attempts: {last_error}")


def seed_freetype(vcpkg_root: Path, downloads_dir: Path, mirror_base_url: str) -> int:
    parsed = parse_freetype_port(vcpkg_root)
    if parsed is None:
        return 0

    tag, filename, expected_sha512 = parsed
    downloads_dir.mkdir(parents=True, exist_ok=True)
    dest = downloads_dir / filename

    if dest.is_file():
        existing_sha512 = sha512_file(dest)
        if existing_sha512 == expected_sha512:
            print(f"[seed-freetype] Already cached and verified: {dest}")
            return 0
        print(
            f"[seed-freetype] Existing cached file {dest} has unexpected SHA512; refreshing from mirror.",
            file=sys.stderr,
        )

    url = f"{mirror_base_url.rstrip('/')}/{tag}.tar.gz"
    tmp_path = downloads_dir / f".{filename}.{os.getpid()}.tmp"
    try:
        actual_sha512 = download_with_sha512(url, tmp_path)
    except RuntimeError as exc:
        print(f"[seed-freetype] WARNING: {exc}; continuing without pre-seeded archive.", file=sys.stderr)
        return 0

    if actual_sha512 != expected_sha512:
        if tmp_path.exists():
            tmp_path.unlink()
        print(
            f"[seed-freetype] WARNING: SHA512 mismatch for {url}\n"
            f"  Expected: {expected_sha512}\n"
            f"  Actual  : {actual_sha512}\n"
            f"Skipping mirror seed so vcpkg can use its binary cache or upstream.",
            file=sys.stderr,
        )
        return 0

    if dest.exists():
        dest.unlink()
    os.replace(tmp_path, dest)
    print(f"[seed-freetype] Seeded {filename} from {url} (SHA512 verified).")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Pre-seed FreeType source archive for vcpkg from GitHub mirror.")
    parser.add_argument("--vcpkg-root", required=True, type=Path, help="Path to the checked-out vcpkg root.")
    parser.add_argument("--downloads-dir", required=True, type=Path, help="Path to the vcpkg downloads directory.")
    parser.add_argument(
        "--mirror-base-url",
        default=DEFAULT_MIRROR_BASE_URL,
        help="Base URL for FreeType tag archives (default: official GitHub mirror).",
    )
    args = parser.parse_args()
    return seed_freetype(args.vcpkg_root, args.downloads_dir, args.mirror_base_url)


if __name__ == "__main__":
    raise SystemExit(main())
