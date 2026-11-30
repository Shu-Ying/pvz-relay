"""Pack or restore a private PVZ workspace snapshot on Windows."""

import argparse
from datetime import datetime
from getpass import getpass
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parent.parent
PATCH_NAME = "v1.2.0.1096_Steam_CN_V2_Offline"
FONT_NAME = "方正少儿_GBK.ttf"
ANDROID_KEYSTORE = Path("local/signing/pvz-relay-release.p12")
ANDROID_SIGNING_CONFIG = Path("client/android/keystore.properties")
ORIGINS = {
    "project": "https://github.com/Shu-Ying/pvz-relay.git",
    "client": "https://github.com/Shu-Ying/pvz-relay-client.git",
}
LOCAL_FILES = (
    "local/zh-CN",
    "local/en-US",
    "AGENTS.md",
    "docs/lan-relay-handoff.md",
)


def git(repo, *args):
    return subprocess.check_output(["git", "-C", os.fspath(repo), *map(str, args)])


def git_text(repo, *args):
    return git(repo, *args).decode("utf-8").strip()


def copy_local(source, destination):
    attributes = getattr(source.lstat(), "st_file_attributes", 0)
    if source.is_symlink() or attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError(f"Migration input is a link: {source}")
    if source.is_dir():
        destination.mkdir(parents=True, exist_ok=True)
        for entry in source.iterdir():
            copy_local(entry, destination / entry.name)
    else:
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, destination)


def pack_repo(repo, key, stage):
    folder = stage / key
    folder.mkdir()
    head = git_text(repo, "rev-parse", "HEAD")
    branch = git_text(repo, "branch", "--show-current")
    git(repo, "bundle", "create", folder / "history.bundle", "--branches", "--tags", "HEAD")
    scope = ("--", ".", ":(exclude,top)client") if key == "project" else ("--", ".")
    diff_flags = ("--binary", "--full-index", "--no-ext-diff", "--no-textconv", "--no-renames")
    (folder / "staged.patch").write_bytes(git(repo, "diff", "--cached", *diff_flags, *scope))
    (folder / "unstaged.patch").write_bytes(git(repo, "diff", *diff_flags, *scope))
    untracked = git(repo, "ls-files", "--others", "--exclude-standard", "-z", *scope).split(b"\0")
    for item in filter(None, untracked):
        rel = item.decode("utf-8")
        copy_local(repo / rel, folder / "untracked" / rel)
    if git_text(repo, "rev-parse", "HEAD") != head or git_text(repo, "branch", "--show-current") != branch:
        raise ValueError(f"Repository changed during backup: {repo}")
    return {
        "head": head,
        "branch": branch,
        "autocrlf": git_text(repo, "config", "--default", "false", "--get", "core.autocrlf"),
    }


def copy_assets(root, stage, args):
    assets = stage / "local-files"
    for rel in LOCAL_FILES:
        if (root / rel).exists():
            copy_local(root / rel, assets / rel)
    for required in ("main.pak", "properties/pvz-portable.xml", "properties/LawnStrings.txt"):
        if not (assets / "local/zh-CN" / required).is_file():
            raise ValueError(f"Missing Chinese runtime resource: {root / 'local/zh-CN' / required}")
    if not any((assets / "local/zh-CN/data").glob("*.txt.local")):
        raise ValueError("Missing Chinese runtime glyph descriptors in local/zh-CN/data")

    imported = root / "local/migration-sources"
    for name, explicit in ((PATCH_NAME, args.patch), (FONT_NAME, args.font)):
        choices = [explicit] if explicit else [imported / name, Path("D:/AI") / name]
        source = next((candidate for candidate in choices if candidate.exists()), None)
        if source is not None:
            copy_local(source, assets / "local/migration-sources" / name)
        elif explicit:
            raise ValueError(f"Missing specified Chinese resource input: {explicit}")
        else:
            print(f"Optional regeneration input was not found: {name}")

    if args.include_android_signing:
        keystore = root / ANDROID_KEYSTORE
        if not keystore.is_file():
            raise ValueError(f"Missing Android release keystore: {keystore}")
        copy_local(keystore, assets / ANDROID_KEYSTORE)

    if args.include_saves:
        appdata = os.environ.get("APPDATA")
        profiles = Path(appdata) / "io.github.wszqkzqk/PvZPortable" if appdata else None
        if profiles and profiles.is_dir():
            copy_local(profiles, assets / "local/migration-saves/PvZPortable")
        if (root / "local/relay-test").is_dir():
            copy_local(root / "local/relay-test", assets / "local/relay-test")


def pack(args):
    root = args.root.resolve()
    if not (root / "scripts/Migrate-Workspace.py").is_file():
        raise ValueError(f"Expected a PVZ source checkout: {root}")
    folder = "migration-signed" if args.include_android_signing else "migration"
    output = (args.output or root / "dist" / folder).resolve()
    if output.is_relative_to(root) and not output.is_relative_to(root / "dist"):
        raise ValueError("Choose an output under the project's ignored dist directory or outside the workspace")
    output.mkdir(parents=True, exist_ok=True)
    helpers = (
        (root / "Restore-Migration.bat", "Restore-Migration.bat"),
        (root / "scripts/Migrate-Workspace.py", "Migrate-Workspace.py"),
    )
    for path, name in helpers:
        target = output / name
        if target.exists() and target.read_bytes() != path.read_bytes():
            raise ValueError(f"Different restore helper already exists: {target}")

    with tempfile.TemporaryDirectory(prefix=".pvz-migration-", dir=output) as temp:
        stage = Path(temp)
        gitlink = git_text(root, "ls-files", "--stage", "--", "client").split()
        if len(gitlink) != 4 or gitlink[0] != "160000" or gitlink[2:] != ["0", "client"]:
            raise ValueError("Expected a single client submodule index entry")
        manifest = {
            "format": 1,
            "project": pack_repo(root, "project", stage),
            "client": pack_repo(root / "client", "client", stage),
            "client_index": gitlink[1],
        }
        (stage / "migration.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
        copy_assets(root, stage, args)
        archive_name = f"pvz-migration-{datetime.now():%Y%m%d-%H%M%S-%f}.zip"
        temporary_zip = stage / archive_name
        with ZipFile(temporary_zip, "x", compression=ZIP_DEFLATED, compresslevel=3) as archive:
            for file in sorted(stage.rglob("*")):
                if file.is_file() and file != temporary_zip:
                    archive.write(file, file.relative_to(stage).as_posix())
        for path, name in helpers:
            shutil.copy2(path, output / name)
        temporary_zip.rename(output / archive_name)

    print(f"Move these three files together to the new computer: {output}")
    print(archive_name)
    print("Restore-Migration.bat")
    print("Migrate-Workspace.py")


def extract(archive_path, stage):
    seen = set()
    with ZipFile(archive_path) as archive:
        for entry in archive.infolist():
            path = PurePosixPath(entry.filename)
            normalized = path.as_posix().casefold()
            invalid_part = any(part.casefold() == ".git" or part.endswith((".", " ")) for part in path.parts)
            if (not path.parts or path.is_absolute() or invalid_part or ":" in entry.filename
                    or "\\" in entry.filename or normalized in seen):
                raise ValueError(f"Invalid migration archive entry: {entry.filename}")
            seen.add(normalized)
            target = stage.joinpath(*path.parts)
            if entry.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(entry) as source, target.open("xb") as destination:
                    shutil.copyfileobj(source, destination)


def restore_repo(destination, key, stage, snapshot):
    sources = stage / key
    git(destination.parent, "clone", "--no-checkout", sources / "history.bundle", destination)
    git(destination, "remote", "set-url", "origin", ORIGINS[key])
    git(destination, "config", "core.autocrlf", snapshot["autocrlf"])
    if snapshot["branch"]:
        git(destination, "checkout", "-B", snapshot["branch"], snapshot["head"])
        git(destination, "config", f"branch.{snapshot['branch']}.remote", "origin")
        git(destination, "config", f"branch.{snapshot['branch']}.merge", f"refs/heads/{snapshot['branch']}")
    else:
        git(destination, "checkout", "--detach", snapshot["head"])
    if git_text(destination, "rev-parse", "HEAD") != snapshot["head"]:
        raise ValueError(f"Restored {key} commit mismatches snapshot")
    for name, flags in (("staged.patch", ("--index",)), ("unstaged.patch", ())):
        patch = sources / name
        if patch.stat().st_size:
            git(destination, "apply", *flags, patch)
    untracked = sources / "untracked"
    if untracked.is_dir():
        copy_local(untracked, destination)


def restore(args):
    archive = args.archive
    if not archive:
        candidates = sorted(args.archive_dir.glob("pvz-migration-*.zip"))
        if len(candidates) != 1:
            raise ValueError("Place one migration ZIP beside Restore-Migration.bat or drop the selected ZIP on it")
        archive = candidates[0]
    archive = archive.resolve(strict=True)
    destination = (args.destination or archive.parent / "PVZ").resolve()
    if destination.exists():
        raise ValueError(f"Restore destination already exists: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix=".pvz-restore-", dir=destination.parent) as temp:
        work = Path(temp)
        stage = work / "input"
        extract(archive, stage)
        manifest = json.loads((stage / "migration.json").read_text(encoding="utf-8"))
        if manifest["format"] != 1:
            raise ValueError("Unsupported migration archive format")
        checkout = work / "workspace"
        restore_repo(checkout, "project", stage, manifest["project"])
        restore_repo(checkout / "client", "client", stage, manifest["client"])
        git(checkout / "client", "remote", "add", "upstream", "https://github.com/wszqkzqk/PvZ-Portable.git")
        git(checkout, "update-index", "--cacheinfo", "160000", manifest["client_index"], "client")
        git(checkout, "submodule", "init", "--", "client")
        if git_text(checkout, "rev-parse", ":client") != manifest["client_index"]:
            raise ValueError("Restored client submodule index does not match the migration snapshot")
        copy_local(stage / "local-files", checkout)
        if (stage / "local-files" / ANDROID_KEYSTORE).is_file():
            password = getpass("Android keystore password (input hidden): ")
            if not password or password != getpass("Confirm Android keystore password: "):
                raise ValueError("Android keystore passwords are empty or do not match")
            # Escape Java .properties backslashes and spaces, including leading spaces.
            escaped_password = password.replace("\\", "\\\\").replace(" ", "\\ ")
            config = checkout / ANDROID_SIGNING_CONFIG
            with config.open("x", encoding="utf-8") as properties:
                properties.write(
                    "storeFile=../../local/signing/pvz-relay-release.p12\n"
                    f"storePassword={escaped_password}\n"
                    "keyAlias=pvz-relay\n"
                    f"keyPassword={escaped_password}\n"
                )
        checkout.rename(destination)
    print(f"Workspace restored to: {destination}")
    print(f"Agent handoff: {destination / 'docs/migration-handoff.md'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="mode", required=True)
    backup = commands.add_parser("pack")
    backup.add_argument("--root", type=Path, default=ROOT)
    backup.add_argument("--output", type=Path)
    backup.add_argument("--patch", type=Path)
    backup.add_argument("--font", type=Path)
    backup.add_argument("--include-saves", action="store_true")
    backup.add_argument("--include-android-signing", action="store_true",
                        help="include the password-protected project PKCS12 keystore")
    unpack = commands.add_parser("restore")
    unpack.add_argument("archive", nargs="?", type=Path)
    unpack.add_argument("--destination", type=Path)
    unpack.add_argument("--archive-dir", type=Path, default=Path(__file__).resolve().parent,
                        help="look for a single ZIP in this directory when no ZIP is specified")
    args = parser.parse_args()
    try:
        (pack if args.mode == "pack" else restore)(args)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Migration failed: {error}\n")


if __name__ == "__main__":
    main()
