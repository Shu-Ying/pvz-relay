#!/usr/bin/env bash
set -euo pipefail
umask 022
export TZ=UTC LC_ALL=C.UTF-8

: "${RELEASE_TAG:?}" "${SOURCE_SHA:?}" "${ASSETS_REF:?}" "${ASSETS_TOKEN:?}"
: "${P12_BASE64:?}" "${P12_STORE_PASS:?}" "${P12_KEY_ALIAS:?}" "${EXPECTED_SIGNER_SHA256:?}"
[[ "$RELEASE_TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]
[[ "$SOURCE_SHA" =~ ^[0-9a-f]{40}$ && "$ASSETS_REF" =~ ^[0-9a-f]{40}$ ]]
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
server=pvz-relay-server-windows-x64.exe
win_full=pvz-relay-windows-x64-full.zip
apk_full=pvz-relay-android-arm64-v8a-full.apk
for asset in "$win_bare" "$apk_bare" "$server"; do
  curl_get "$gh_release/$asset" -o "$work/$asset"
  test -s "$work/$asset"
done
cp "$work/$server" out/Server.exe

# Clone with LFS smudging disabled. Fetch only the pinned commit and the standard assets.
git init -q "$work/assets"
git -C "$work/assets" remote add origin https://cnb.cool/pvz-relay/pvz-assets
git_assets() {
  GIT_TERMINAL_PROMPT=0 GIT_LFS_SKIP_SMUDGE=1 git -C "$work/assets" \
    -c credential.helper= \
    -c 'credential.helper=!f() { if [ "$1" = get ]; then printf "username=cnb\npassword=%s\n" "$ASSETS_TOKEN"; fi; }; f' "$@"
}
git_assets fetch origin main
git -C "$work/assets" merge-base --is-ancestor "$ASSETS_REF" FETCH_HEAD
git_assets checkout --detach "$ASSETS_REF"
git_assets lfs pull --include='main.pak,font.ttf,properties/**' --exclude='' origin
unset ASSETS_TOKEN
env -i PATH="$PATH" LC_ALL="$LC_ALL" python3 "$work/source/Tools/Scripts/Prepare-Steam-Chinese.py" "$work/assets" "$work/assets/font.ttf" \
  --output "$work/resources"

# Normalize timestamps and ordering so a retry can reuse the published bytes for this tag.
epoch=$(git -C "$work/source" log -1 --format=%ct)
unzip -q "$work/$win_bare" -d "$work/windows"
test -s "$work/windows/pvz-portable.exe"
test -s "$work/windows/pvz-relay-prototype.exe"
cp -R "$work/resources/main.pak" "$work/resources/properties" "$work/resources/data" "$work/windows/"
cp "$work/assets/font.ttf" "$work/windows/font.ttf"
(cd "$work/windows" && find . -type f -exec touch -d "@$epoch" {} + &&
  find . -type f | sort | zip -X -1 -q "$public/$win_full" -@)

bundle=assets/pvz-game-resources.zip
mkdir -p "$work/apk/assets"
(cd "$work/resources" && find main.pak properties data -type f -exec touch -d "@$epoch" {} + &&
  find main.pak properties data -type f | sort | zip -X -1 -q "$work/apk/$bundle" -@)
touch -d "@$epoch" "$work/apk/$bundle"
cp "$work/$apk_bare" "$work/apk/pvz.apk"
zipinfo -1 "$work/apk/pvz.apk" > "$work/apk-entries"
if grep -Fxq "$bundle" "$work/apk-entries"; then
  echo "The GitHub APK already contains $bundle" >&2
  exit 1
fi
mapfile -t signatures < <(grep -Ei '^META-INF/([^/]+\.(SF|RSA|DSA|EC)|MANIFEST\.MF)$' "$work/apk-entries")
(
  cd "$work/apk"
  if (( ${#signatures[@]} )); then zip -q -d -nw pvz.apk "${signatures[@]}"; fi
  zip -q -X -0 -u pvz.apk "$bundle"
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
unzip -p "$public/$apk_full" "$bundle" > "$work/verified-resources.zip"
unzip -tq "$work/verified-resources.zip"
pak_sha=$(sha256sum < "$work/resources/main.pak" | cut -d' ' -f1)
[[ $(unzip -p "$public/$win_full" main.pak | sha256sum | cut -d' ' -f1) == "$pak_sha" ]]
[[ $(unzip -p "$work/verified-resources.zip" main.pak | sha256sum | cut -d' ' -f1) == "$pak_sha" ]]

base="https://cnb.cool/pvz-relay/pvz-releases/-/releases/download/$RELEASE_TAG"
win_sha=$(sha256sum < "$public/$win_full" | cut -d' ' -f1)
apk_sha=$(sha256sum < "$public/$apk_full" | cut -d' ' -f1)
python3 -c 'from pathlib import Path; print(Path("out/release-notes.md").read_text(encoding="utf-8")[:8000], end="")' > "$work/changelog"
jq -n --arg version "$version" --argjson protocol "$protocol" --rawfile notes "$work/changelog" \
  --arg win "$base/$win_full" --arg win_sha "$win_sha" --arg apk "$base/$apk_full" --arg apk_sha "$apk_sha" \
  '{latest_version: $version, min_protocol: $protocol, changelog: $notes,
    windows: {url: $win, sha256: $win_sha}, android: {url: $apk, sha256: $apk_sha}}' > "$public/version.json"
[[ $(wc -c < "$public/version.json") -le 65536 ]]
