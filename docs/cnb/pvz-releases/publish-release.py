"""Publish CNB attachments before allowing Debian deployment."""
import filecmp
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

REPO = "pvz-relay/pvz-releases"
API = f"https://api.cnb.cool/{REPO}/-"
RELEASES = API + "/releases"
TAG = os.environ["RELEASE_TAG"]
TOKEN = os.environ.pop("CNB_TOKEN")
PUBLIC = Path("out/public")
FILES = ("pvz-relay-windows-x64-full.zip", "pvz-relay-android-arm64-v8a-full.apk", "version.json")


class Failure(Exception):
    def __init__(self, stage, status, code, delay, response):
        self.status = status
        self.delay = delay
        self.retry = code in (6, 7, 18, 28, 52, 55, 56) or (
            not code and (status in (408, 429) or 500 <= status < 600))
        # Never print response text, curl stderr, signed URLs or credentials.
        detail = "check CNB_TOKEN permissions" if status in (401, 403) else ""
        try:
            error = json.loads(response[:4096]).get("errcode")
            if isinstance(error, int):
                detail += f" errcode={error}"
        except (ValueError, AttributeError):
            pass
        super().__init__(f"{stage} HTTP {status} curl={code} {detail}")


def request(stage, url, *, payload=None, upload=None, download=None, timeout=None):
    print(stage, "starting")
    external = upload or download
    args = ["curl", "-q", "-sg", "--proto", "=https", "--connect-timeout", "15",
            "--max-time", str(timeout or (600 if external else 60)),
            "-w", "%{http_code} %{header_json}"]
    if not external:
        if not url.startswith(API + "/"):
            raise SystemExit("Unexpected CNB API URL")
        args += ["-H", f"Authorization: Bearer {TOKEN}", "-H", "Accept: application/json"]
    if upload:
        args += ["-T", str(upload)]
    if download:
        args += ["-L", "--proto-redir", "=https"]
    data = None
    if payload is not None:
        data = json.dumps(payload).encode() if payload else b""
        args += ["-H", "Content-Type: application/json", "--data-binary", "@-"]
    with tempfile.TemporaryDirectory() as tmp:
        output = download or Path(tmp) / "response"
        result = subprocess.run(args + ["-o", str(output), "--url", url],
                                input=data, capture_output=True)
        status = int(result.stdout[:3] or 0)
        body = output.read_bytes() if not external and output.exists() else b""
        if result.returncode or not 200 <= status < 300:
            headers = json.loads(result.stdout[4:] or b"{}")
            wait = headers.get("retry-after", ["0"])[0]
            raise Failure(stage, status, result.returncode, int(wait) if wait.isdigit() else 0, body)
        print(f"{stage} HTTP {status}")
        if not external and payload != {} and body and url != RELEASES:
            return json.loads(body)


def backoff(error, attempt, deadline=None):
    if attempt >= 4 or error.delay > 60:
        raise error
    delay = max(error.delay, 2 ** attempt)
    if deadline and time.monotonic() + delay >= deadline:
        raise error
    print(f"{error} retry in {delay}s")
    time.sleep(delay)


def read(stage, url, download=None, deadline=None):
    for attempt in range(5):
        try:
            timeout = max(0.1, deadline - time.monotonic()) if deadline else None
            return request(stage, url, download=download, timeout=timeout)
        except Failure as error:
            if not error.retry and not (download and error.status == 404):
                raise
            backoff(error, attempt, deadline)


def validate(record):
    if (not isinstance(record, dict) or record.get("tag_name") != TAG or record.get("draft")
            or not re.fullmatch(r"[A-Za-z0-9_-]+", str(record.get("id") or ""))
            or "assets" not in record or not isinstance(record["assets"] or [], list)):
        raise SystemExit("Invalid release record, draft or unexpected tag")
    return record


def lookup(seconds):
    deadline = time.monotonic() + seconds
    while True:
        try:
            return validate(read("[Release] lookup", f"{RELEASES}/tags/{TAG}", deadline=deadline))
        except Failure as error:
            if error.status != 404:
                raise
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            print(f"{error} waiting for release")
            time.sleep(min(3, remaining))
            if time.monotonic() >= deadline:
                return None


def recover():
    # A readable release list establishes repository access and catches lookup lag.
    for page in range(1, 101):
        records = read("[Release] list", f"{RELEASES}?page={page}&page_size=30")
        if not isinstance(records, list):
            raise SystemExit("Invalid release list")
        if not records:
            break
        for record in records:
            if record["tag_name"] == TAG:
                return validate(read("[Release] by ID", f"{RELEASES}/{validate(record)['id']}"))
    else:
        raise SystemExit("Cannot establish release absence within 100 pages")
    tag = read("[Release] check tag", f"{API}/git/tags/{TAG}")
    sha = tag["commit"]["sha"]
    if tag["name"] != TAG or not re.fullmatch("[0-9a-f]{40}", sha):
        raise SystemExit("Unexpected CNB tag or commit")
    try:
        return validate(read("[Release] recheck", f"{RELEASES}/tags/{TAG}"))
    except Failure as error:
        if error.status != 404:
            raise
    form = dict(tag_name=TAG, target_commitish=sha, name=TAG,
                body=Path("out/release-notes.md").read_text(encoding="utf-8"))
    try:
        request("[Release] create once", RELEASES, payload=form)
    except Failure as error:
        if not error.retry and error.status != 409:
            raise
        print(f"{error} checking result without repeating creation")
        if error.delay > 60:
            raise
        time.sleep(error.delay)
    return lookup(60)


def present(record, name):
    return any(asset["name"] == name for asset in record.get("assets") or [])


def publish(endpoint, path):
    form = dict(asset_name=path.name, size=path.stat().st_size, overwrite=False, ttl=0)
    for attempt in range(5):
        try:
            urls = request("[Upload] allocate", endpoint + "/asset-upload-url", payload=form)
            verify = urls["verify_url"]
            if verify.startswith(f"/{REPO}/-/"):
                verify = "https://api.cnb.cool" + verify
            if not verify.startswith(endpoint + "/asset-upload-confirmation/"):
                raise SystemExit("Unexpected confirmation URL")
            request("[Upload] transfer", urls["upload_url"], upload=path)
            request("[Upload] confirm", verify, payload={})
            return
        except Failure as error:
            if not error.retry and error.status != 409:
                raise
            if error.retry:
                backoff(error, attempt)
            if present(validate(read("[Upload] reconcile", endpoint)), path.name):
                return
            if not error.retry:
                raise


def main():
    if not TOKEN or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", TAG):
        raise SystemExit("Missing CNB_TOKEN or invalid RELEASE_TAG")
    print(f"[Release] {REPO} {TAG}")
    record = lookup(60) or recover()
    if not record:
        raise SystemExit("Release still unavailable after creation")
    endpoint = f"{RELEASES}/{record['id']}"
    print(f"[Release] ID {record['id']}")
    with tempfile.TemporaryDirectory() as tmp:
        # Check every existing file before publishing any missing file.
        for name in sorted(FILES, key=lambda n: not present(record, n)):
            path = PUBLIC / name
            print(f"[Asset] {name}")
            if not present(record, name):
                publish(endpoint, path)
            target = Path(tmp) / name
            read("[Verify] download", f"https://cnb.cool/{REPO}/-/releases/download/{TAG}/{name}", target)
            if not filecmp.cmp(path, target, shallow=False):
                raise SystemExit(f"Attachment mismatch: {name}. Refusing deployment; use a new tag.")
            target.unlink()
            print(f"[Verify] {name} passed")


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        raise SystemExit(str(error)) from None
    except (KeyError, ValueError, TypeError, AttributeError):
        raise SystemExit("Invalid CNB response or release metadata") from None
