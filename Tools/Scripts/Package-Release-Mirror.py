import hashlib
import json
import shutil
import sys
import tempfile
from pathlib import Path, PurePosixPath
from xml.etree import ElementTree
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


REQUIRED_RESOURCES = ("main.pak", "properties/default.xml", "properties/LawnStrings.txt", "properties/pvz-portable.xml")
REQUIRED_WINDOWS = ("pvz-portable.exe", "pvz-relay-prototype.exe", "game_config.json")


def entries(archive):
    files = {}
    seen = set()
    for entry in archive.infolist():
        name = entry.filename.replace("\\", "/").rstrip("/")
        path = PurePosixPath(name)
        if not name or path.is_absolute() or ".." in path.parts or ":" in name or str(path) != name:
            raise ValueError(f"Invalid package path: {entry.filename}")
        if name.casefold() in seen:
            raise ValueError(f"Duplicate package path: {name}")
        seen.add(name.casefold())
        if not entry.filename.endswith(("/", "\\")):
            files[name] = entry
    return files


def check_resources(files, read_strings):
    for name in REQUIRED_RESOURCES:
        if not files.get(name):
            raise ValueError(f"Missing or empty resource: {name}")
    for suffix in (".txt.local", ".png"):
        if not any(size and name.startswith("data/") and name.endswith(suffix) for name, size in files.items()):
            raise ValueError(f"Missing Chinese font files: {suffix}")
    # The game's XML reader defines these two entities in addition to standard XML entities.
    raw_xml = read_strings("properties/pvz-portable.xml").replace(b"&cr;", b"&#10;").replace(b"&nbsp;", b"&#32;")
    xml = ElementTree.fromstring(raw_xml)
    strings = {item.attrib["id"]: item.text or "" for item in xml.iter("String")}
    expected = json.loads(Path("config/relay-zh-CN.json").read_text(encoding="utf-8"))
    outdated = [key for key, translation in expected.items() if strings.get(key) != translation]
    if outdated:
        raise ValueError(f"Chinese resources do not match this tag: {', '.join(outdated)}")


def extract_source(archive_path, destination):
    with ZipFile(archive_path) as archive:
        files = entries(archive)
        required = ("main.pak", "font.ttf", "properties/default.xml", "properties/LawnStrings.txt",
                    "properties/partner_logo.jpg")
        if any(name not in files or not files[name].file_size for name in required):
            raise ValueError("The original Chinese source ZIP is incomplete")
        extract_files(archive, files, destination)


def extract_files(archive, files, destination):
    destination.mkdir()
    for name, entry in files.items():
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        with archive.open(entry) as source, target.open("xb") as output:
            shutil.copyfileobj(source, output)


def package_windows(base_zip, full_zip, resources):
    additions = {"game_config.json": Path("server/game_config.json")}
    additions.update({path.relative_to(resources).as_posix(): path for path in resources.rglob("*") if path.is_file()})
    with ZipFile(base_zip) as base, ZipFile(full_zip, "x") as full:
        files = entries(base)
        if any(name.casefold() == "main.pak" for name in files):
            raise ValueError("The Windows base ZIP must exclude main.pak")
        full_names = {name.casefold() for name in files}
        for name, entry in sorted(files.items()):
            with base.open(entry) as source:
                write_entry(full, name, source)
        for name, path in sorted(additions.items()):
            if name.casefold() in full_names:
                raise ValueError(f"Duplicate Windows package entry: {name}")
            full_names.add(name.casefold())
            with path.open("rb") as source:
                write_entry(full, name, source)
    with ZipFile(full_zip) as full:
        files = entries(full)
        for name in REQUIRED_WINDOWS + REQUIRED_RESOURCES:
            if name not in files or not files[name].file_size:
                raise ValueError(f"Missing Windows package entry: {name}")


def write_entry(archive, name, source):
    entry = ZipInfo(name)
    entry.compress_type = ZIP_DEFLATED
    with archive.open(entry, "w") as output:
        shutil.copyfileobj(source, output)


def check_hd_entry(archive, expected_sha256):
    digest = hashlib.sha256()
    with archive.open("hd.pak") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected_sha256:
        raise ValueError(f"hd.pak SHA-256 mismatch in {archive.filename or 'bundled Android resources'}")


def check_android(apk, hd_sha256=None):
    with ZipFile(apk) as android, android.open("assets/pvz-game-resources.zip") as packed:
        with tempfile.TemporaryFile() as nested:
            shutil.copyfileobj(packed, nested)
            with ZipFile(nested) as resources:
                files = entries(resources)
                check_resources(
                    {name: entry.file_size for name, entry in files.items()}, lambda name: resources.read(files[name])
                )
                if hd_sha256 is not None:
                    check_hd_entry(resources, hd_sha256)


def check_hd_release(windows_zip, apk, expected_sha256):
    with ZipFile(windows_zip) as windows:
        check_hd_entry(windows, expected_sha256)
    check_android(apk, expected_sha256)


if __name__ == "__main__":
    mode, *args = sys.argv[1:]
    paths = tuple(map(Path, args))
    if mode == "extract-source":
        extract_source(*paths)
    elif mode == "package-windows":
        package_windows(*paths)
    elif mode == "check-android":
        check_android(*paths)
    elif mode == "check-hd-release":
        windows_zip, apk, expected_sha256 = args
        check_hd_release(Path(windows_zip), Path(apk), expected_sha256)
    else:
        raise SystemExit(f"Unknown operation: {mode}")
