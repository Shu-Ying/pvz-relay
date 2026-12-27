#!/usr/bin/env bash
set -euo pipefail
umask 022
export TZ=Etc/UTC LC_ALL=C.UTF-8

: "${RELEASE_TAG:?}" "${SOURCE_SHA:?}" "${ASSETS_TOKEN:?}"
: "${P12_BASE64:?}" "${P12_STORE_PASS:?}" "${P12_KEY_ALIAS:?}" "${EXPECTED_SIGNER_SHA256:?}"
[[ "$RELEASE_TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]
[[ "$SOURCE_SHA" =~ ^[0-9a-f]{40}$ ]]
version=${RELEASE_TAG#v}
signer=$(tr -d ':[:space:]' <<< "$EXPECTED_SIGNER_SHA256" | tr 'A-F' 'a-f')
[[ "$signer" =~ ^[0-9a-f]{64}$ ]]

workspace=$PWD
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p out/public
public=$workspace/out/public
curl_get() {
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 3 --connect-timeout 15 --max-time 600 "$@"
}

git clone --depth 1 --branch "$RELEASE_TAG" https://github.com/Shu-Ying/pvz-relay.git "$work/source"
git -C "$work/source" submodule update --init --depth 1 client
[[ $(git -C "$work/source" cat-file -t "refs/tags/$RELEASE_TAG") == tag ]]
[[ $(git -C "$work/source" rev-parse HEAD) == "$SOURCE_SHA" ]]
[[ $(tr -d '\r' < "$work/source/VERSION") == "$version" ]]
git -C "$work/source" for-each-ref --format='%(contents)' "refs/tags/$RELEASE_TAG" > out/release-notes.md
protocol=$(sed -nE 's/^pub\(super\) const VERSION: u32 = ([1-9][0-9]*);$/\1/p' "$work/source/server/src/online_server/protocol.rs")
[[ "$protocol" =~ ^[1-9][0-9]*$ ]]

gh_release="https://github.com/Shu-Ying/pvz-relay/releases/download/$RELEASE_TAG"
win_bare=pvz-relay-windows-x64-bare.zip
apk_bare=pvz-relay-android-arm64-v8a-bare.apk
server=pvz-relay-server-linux-x64.tar.gz
win_full=pvz-relay-windows-x64-full.zip
apk_full=pvz-relay-android-arm64-v8a-full.apk
for asset in "$win_bare" "$apk_bare" "$server"; do
  curl_get "$gh_release/$asset" -o "$work/$asset"
  test -s "$work/$asset"
done
mkdir -p out/debian
server_files=(pvz-relay-server-linux-x64 game_config.json SHA256SUMS)
if [[ -f "$work/source/deploy/chat-words.txt" ]]; then
  server_files+=(chat-words.txt)
fi
tar -xzf "$work/$server" -C out/debian "${server_files[@]}"
(cd out/debian && sha256sum --strict -c SHA256SUMS)
cmp out/debian/game_config.json "$work/source/server/game_config.json"
if [[ -f "$work/source/deploy/chat-words.txt" ]]; then
  cmp out/debian/chat-words.txt "$work/source/deploy/chat-words.txt"
fi
jq -n --arg tag "$RELEASE_TAG" --arg sha "$SOURCE_SHA" --argjson protocol "$protocol" \
  '{tag:$tag, source_sha:$sha, protocol:$protocol}' > out/debian/release.json

# Fetch main once per run and download only the required LFS objects.
git init -q "$work/assets"
git -C "$work/assets" lfs install --local
git -C "$work/assets" remote add origin https://cnb.cool/pvz-relay/pvz-assets
git_assets() {
  GIT_TERMINAL_PROMPT=0 GIT_LFS_SKIP_SMUDGE=1 git -C "$work/assets" \
    -c credential.helper= \
    -c 'credential.helper=!f() { if [ "$1" = get ]; then printf "username=cnb\npassword=%s\n" "$ASSETS_TOKEN"; fi; }; f' "$@"
}
git_assets fetch --depth=1 --no-tags origin refs/heads/main
assets_sha=$(git -C "$work/assets" rev-parse --verify 'FETCH_HEAD^{commit}')
echo "pvz-assets/main: $assets_sha"
git_assets checkout --detach "$assets_sha"
git_assets lfs pull --include='main.pak,ext_plants.pak,ext_zombies.pak,ext_maps.pak,hd.pak,font.ttf,properties/**' --exclude='' origin
unset ASSETS_TOKEN
ext="$work/assets/ext_plants.pak"
ext_zombies="$work/assets/ext_zombies.pak"
ext_maps="$work/assets/ext_maps.pak"
# Little-endian BAC04AC0 XOR F7.
for entry in "ext_plants.pak:$ext" "ext_zombies.pak:$ext_zombies" "ext_maps.pak:$ext_maps"; do
  pak=${entry%%:*}
  path=${entry#*:}
  [[ -f "$path" && -s "$path" ]] || { echo "Missing or empty $pak" >&2; exit 1; }
  [[ $(od -An -N4 -tx1 "$path" | tr -d '[:space:]') == 37bd374d ]] ||
    { echo "Invalid $pak header" >&2; exit 1; }
done
ext_sha=$(sha256sum < "$ext" | cut -d' ' -f1)
ext_zombies_sha=$(sha256sum < "$ext_zombies" | cut -d' ' -f1)
ext_maps_sha=$(sha256sum < "$ext_maps" | cut -d' ' -f1)
check_expected_sha() {
  local pak=$1 actual=$2 expected=${3:-}
  if [[ -n "$expected" && ${expected,,} != "$actual" ]]; then
    echo "$pak SHA-256 mismatch" >&2
    exit 1
  fi
}
check_expected_sha ext_plants.pak "$ext_sha" "${EXPECTED_EXT_PLANTS_PAK_SHA256:-${ASSETS_EXT_PLANTS_SHA256:-}}"
check_expected_sha ext_zombies.pak "$ext_zombies_sha" "${EXPECTED_EXT_ZOMBIES_PAK_SHA256:-${ASSETS_EXT_ZOMBIES_SHA256:-}}"
check_expected_sha ext_maps.pak "$ext_maps_sha" "${EXPECTED_EXT_MAPS_PAK_SHA256:-${ASSETS_EXT_MAPS_SHA256:-}}"
for pak in main.pak hd.pak ext_plants.pak ext_zombies.pak ext_maps.pak; do
  expected=$(git -C "$work/assets" show "HEAD:$pak" | sed -n 's/^oid sha256://p')
  if [[ ! "$expected" =~ ^[0-9a-f]{64}$ || ! -s "$work/assets/$pak" ]] ||
     ! printf '%s  %s\n' "$expected" "$work/assets/$pak" | sha256sum --check; then
    echo "Missing or invalid LFS object for $pak at $assets_sha" >&2
    exit 1
  fi
done
env -i PATH="$PATH" LC_ALL="$LC_ALL" python3 "$work/source/Tools/Scripts/Prepare-Steam-Chinese.py" "$work/assets" "$work/assets/font.ttf" \
  --output "$work/resources"
cp "$work/assets/hd.pak" "$work/resources/hd.pak"

# Normalize timestamps and ordering so a retry can reuse the published bytes for this tag.
epoch=$(git -C "$work/source" log -1 --format=%ct)
unzip -q "$work/$win_bare" -d "$work/windows"
test -s "$work/windows/pvz-portable.exe"
test -s "$work/windows/pvz-relay-prototype.exe"
cp -R "$work/resources/"{main.pak,hd.pak,properties,data} "$work/windows/"
cp "$ext" "$work/windows/ext_plants.pak"
cp "$ext_zombies" "$work/windows/ext_zombies.pak"
cp "$ext_maps" "$work/windows/ext_maps.pak"
cp "$work/assets/font.ttf" "$work/windows/font.ttf"
(cd "$work/windows" && find . -type f -exec touch -d "@$epoch" {} + &&
  find . -type f | sort | zip -X -1 -q "$public/$win_full" -@)

bundle=assets/pvz-game-resources.zip
mkdir -p "$work/apk/assets"
(cd "$work/resources" && find main.pak hd.pak properties data -type f -exec touch -d "@$epoch" {} + &&
  find main.pak hd.pak properties data -type f | sort | zip -X -0 -q "$work/apk/$bundle" -@)
ext_entry=assets/ext_plants.pak
ext_zombies_entry=assets/ext_zombies.pak
ext_maps_entry=assets/ext_maps.pak
cp "$ext" "$work/apk/$ext_entry"
cp "$ext_zombies" "$work/apk/$ext_zombies_entry"
cp "$ext_maps" "$work/apk/$ext_maps_entry"
touch -d "@$epoch" "$work/apk/$bundle" "$work/apk/$ext_entry" "$work/apk/$ext_zombies_entry" "$work/apk/$ext_maps_entry"
cp "$work/$apk_bare" "$work/apk/pvz.apk"
zipinfo -1 "$work/apk/pvz.apk" > "$work/apk-entries"
if grep -Fxq -e "$bundle" -e "$ext_entry" -e "$ext_zombies_entry" -e "$ext_maps_entry" "$work/apk-entries"; then
  echo "The GitHub APK already contains $bundle or extension PAKs" >&2
  exit 1
fi
mapfile -t signatures < <(grep -Ei '^META-INF/([^/]+\.(SF|RSA|DSA|EC)|MANIFEST\.MF)$' "$work/apk-entries")
(
  cd "$work/apk"
  if (( ${#signatures[@]} )); then zip -q -d -nw pvz.apk "${signatures[@]}"; fi
  zip -q -X -0 -u pvz.apk "$bundle" "$ext_entry" "$ext_zombies_entry" "$ext_maps_entry"
)

tools_archive=commandlinetools-linux-15859902_latest.zip
curl_get "https://dl.google.com/android/repository/$tools_archive" -o "$work/android-tools.zip"
printf '%s  %s\n' 4e4c464f145a7512b57d088ac6c278c03c9eea610886b35a5e0804e74eedf583 "$work/android-tools.zip" |
  sha256sum --check
unzip -q "$work/android-tools.zip" -d "$work"
sdkmanager=$work/cmdline-tools/bin/sdkmanager
mkdir "$work/sdk"
# sdkmanager closes its input on success, which causes yes to exit via SIGPIPE.
(set +o pipefail; yes | "$sdkmanager" --sdk_root="$work/sdk" --licenses > /dev/null)
"$sdkmanager" --sdk_root="$work/sdk" 'build-tools;36.0.0'
tools=$work/sdk/build-tools/36.0.0
"$tools/zipalign" -f -P 16 4 "$work/apk/pvz.apk" "$work/aligned.apk"
(umask 077; printf '%s' "$P12_BASE64" | base64 -d > "$work/signer.p12")
unset P12_BASE64
"$tools/apksigner" sign --ks "$work/signer.p12" --ks-type PKCS12 \
  --ks-pass env:P12_STORE_PASS --ks-key-alias "$P12_KEY_ALIAS" \
  --v4-signing-enabled false --out "$public/$apk_full" "$work/aligned.apk"
rm -f -- "$work/signer.p12"
unset P12_STORE_PASS
"$tools/zipalign" -c -P 16 4 "$public/$apk_full"
"$tools/apksigner" verify --print-certs "$public/$apk_full" > "$work/certificate"
[[ $(sed -nE 's/^Signer #[0-9]+ certificate SHA-256 digest: ([0-9a-fA-F]{64})$/\L\1/p' "$work/certificate") == "$signer" ]]
"$tools/aapt" dump badging "$public/$apk_full" > "$work/badging"
grep -F "package: name='io.github.shuying.pvzrelay'" "$work/badging" | grep -F "versionName='$version'"
grep -Fx "native-code: 'arm64-v8a'" "$work/badging"
unzip -tq "$public/$win_full"
for spec in "$ext_entry:$ext_sha" "$ext_zombies_entry:$ext_zombies_sha" "$ext_maps_entry:$ext_maps_sha"; do
  entry=${spec%%:*}
  expected_sha=${spec#*:}
  unzip -l "$public/$apk_full" "$entry"
  unzip -v "$public/$apk_full" "$entry" |
    awk -v path="$entry" '$NF == path { n++; ok = ($1 > 0 && $2 == "Stored" && $4 == "0%") } END { exit !(n == 1 && ok) }'
  [[ $(unzip -p "$public/$apk_full" "$entry" | sha256sum | cut -d' ' -f1) == "$expected_sha" ]]
done
for spec in "ext_plants.pak:$ext_sha" "ext_zombies.pak:$ext_zombies_sha" "ext_maps.pak:$ext_maps_sha"; do
  pak=${spec%%:*}
  expected_sha=${spec#*:}
  [[ $(unzip -p "$public/$win_full" "$pak" | sha256sum | cut -d' ' -f1) == "$expected_sha" ]]
done
unzip -p "$public/$apk_full" "$bundle" > "$work/verified-resources.zip"
unzip -tq "$work/verified-resources.zip"
python3 - "$public/$win_full" "$public/$apk_full" "$work/verified-resources.zip" "$work/assets" <<'PY'
import hashlib
from pathlib import Path
import sys
from zipfile import ZipFile, ZIP_STORED

windows, apk, resources, assets = map(Path, sys.argv[1:])

def entry(archive, name, stored=False):
    if archive.namelist().count(name) != 1:
        raise SystemExit(f"{archive.filename}: expected exactly one {name}")
    info = archive.getinfo(name)
    if stored and info.compress_type != ZIP_STORED:
        raise SystemExit(f"{archive.filename}: {name} must be stored uncompressed")
    return info

with ZipFile(apk) as signed, ZipFile(windows) as win, ZipFile(resources) as android:
    entry(signed, "assets/pvz-game-resources.zip", stored=True)
    for name in ("main.pak", "hd.pak"):
        with (assets / name).open("rb") as source:
            expected = hashlib.file_digest(source, "sha256").digest()
        for archive in (win, android):
            with archive.open(entry(archive, name, stored=archive is android)) as stream:
                if hashlib.file_digest(stream, "sha256").digest() != expected:
                    raise SystemExit(f"{archive.filename}: {name} SHA-256 mismatch")
    for name in ("ext_plants.pak", "ext_zombies.pak", "ext_maps.pak"):
        source_path = assets / name
        with source_path.open("rb") as source:
            expected = hashlib.file_digest(source, "sha256").digest()
        expected_size = source_path.stat().st_size
        win_entry = entry(win, name)
        if win_entry.file_size != expected_size:
            raise SystemExit(f"{windows.name}: {name} size mismatch")
        with win.open(win_entry) as stream:
            if hashlib.file_digest(stream, "sha256").digest() != expected:
                raise SystemExit(f"{windows.name}: {name} SHA-256 mismatch")
        apk_entry = entry(signed, f"assets/{name}", stored=True)
        if apk_entry.file_size != expected_size:
            raise SystemExit(f"{apk.name}: {name} size mismatch")
        with signed.open(apk_entry) as stream:
            if hashlib.file_digest(stream, "sha256").digest() != expected:
                raise SystemExit(f"{apk.name}: {name} SHA-256 mismatch")
    for package in (windows, apk):
        print(f"{package.name}: {package.stat().st_size} bytes, main.pak, hd.pak, and extension PAKs verified")
PY

base="https://cnb.cool/pvz-relay/pvz-releases/-/releases/download/$RELEASE_TAG"
win_sha=$(sha256sum < "$public/$win_full" | cut -d' ' -f1)
apk_sha=$(sha256sum < "$public/$apk_full" | cut -d' ' -f1)
python3 -c 'from pathlib import Path; print(Path("out/release-notes.md").read_text(encoding="utf-8")[:8000], end="")' > "$work/changelog"
jq -n --arg version "$version" --argjson protocol "$protocol" --rawfile notes "$work/changelog" \
  --arg win "$base/$win_full" --arg win_sha "$win_sha" --arg apk "$base/$apk_full" --arg apk_sha "$apk_sha" \
  '{latest_version: $version, min_protocol: $protocol, changelog: $notes,
    windows: {url: $win, sha256: $win_sha}, android: {url: $apk, sha256: $apk_sha}}' > "$public/version.json"
[[ $(wc -c < "$public/version.json") -le 65536 ]]
