#!/usr/bin/env bash
set -euo pipefail

version=${RELEASE_TAG#v}
commit=$(git rev-parse HEAD)
protocol=$(sed -nE 's/^.*const VERSION: u32 = ([0-9]+);$/\1/p' server/src/online_server/protocol.rs)
[[ "$protocol" =~ ^[1-9][0-9]*$ ]]
git for-each-ref --format='%(contents)' "refs/tags/$RELEASE_TAG" > "$RUNNER_TEMP/pvz-release-notes"

win=pvz-relay-windows-x64-full.zip
apk=pvz-relay-android-arm64-v8a-full.apk
public_apk="$RUNNER_TEMP/pvz-relay-android-arm64-v8a-release.apk"
windows_server=pvz-relay-server-windows-x64.exe
linux_server=pvz-relay-server-linux-x64

windows_source="$RUNNER_TEMP/pvz-windows-source.json"
assets=("$apk" "$windows_server" "$linux_server")
manifest=version.json
provenance=mirror-provenance.json
if [[ -f "$windows_source" ]]; then
    python3 Tools/Scripts/Package-Release-Mirror.py windows-overlay \
        "$RUNNER_TEMP/pvz-game-resources" mirror-assets/windows-resources.zip
    cp Tools/Scripts/Package-Release-Mirror.py mirror-assets/
    base_hash=$(sha256sum < mirror-assets/pvz-relay-windows-x64.zip)
    overlay_hash=$(sha256sum < mirror-assets/windows-resources.zip)
    jq --arg base "${base_hash%% *}" --arg overlay "${overlay_hash%% *}" \
        '. + {base_sha256: $base, overlay_sha256: $overlay}' "$windows_source" > mirror-assets/windows-assembly.json
    manifest=version-input.json
    provenance=mirror-provenance-input.json
else
    python3 Tools/Scripts/Package-Release-Mirror.py package-windows \
        mirror-assets/pvz-relay-windows-x64.zip "mirror-assets/$win" "$RUNNER_TEMP/pvz-game-resources"
    assets+=("$win")
fi
python3 Tools/Scripts/Package-Release-Mirror.py check-android "mirror-assets/$apk"
cd mirror-assets

for file in "${assets[@]}" "$public_apk"; do
    test -s "$file"
done

build_tools="$ANDROID_HOME/build-tools/$ANDROID_BUILD_TOOLS"
for file in "$public_apk" "$apk"; do
    "$build_tools/apksigner" verify --print-certs "$file" |
        sed -nE 's/^Signer #[0-9]+ certificate SHA-256 digest: ([0-9a-f]{64})$/\1/p' |
        sort > "$file.signers"
    test -s "$file.signers"
    "$build_tools/aapt" dump badging "$file" > "$file.badging"
    sed -nE "s/^package: (name='[^']+' versionCode='[0-9]+' versionName='[^']+').*$/\1/p" \
        "$file.badging" > "$file.package"
    test -s "$file.package"
done
if ! cmp -s "$public_apk.signers" "$apk.signers" || ! cmp -s "$public_apk.package" "$apk.package"; then
    echo '::error::The full APK must use the same signing certificate and package identity/version as the tagged CI APK.'
    exit 1
fi
grep -Fq "versionName='$version'" "$apk.package"

sha256sum "${assets[@]}" | jq -Rn --arg commit "$commit" --arg version "$version" \
    --argjson protocol "$protocol" '{
      commit: $commit, version: $version, protocol: $protocol,
      assets: ([inputs | capture("^(?<digest>[a-f0-9]{64})  (?<name>[^ ]+)$")
        | {key: .name, value: .digest}] | from_entries)
    }' > "$provenance"

jq -n --slurpfile mirror "$provenance" --rawfile notes "$RUNNER_TEMP/pvz-release-notes" \
    --arg win "$win" --arg apk "$apk" '
    $mirror[0] as $m |
    def platform($file):
        $m.assets[$file] as $hash |
        {url: "https://pvz.diuse.work/releases/\($m.version)/\($hash)/\($file)", sha256: $hash};
    {
      latest_version: $m.version,
      min_protocol: $m.protocol,
      changelog: ($notes[:8000]),
      android: platform($apk)
    } + (if $m.assets[$win] then {windows: platform($win)} else {} end)
' > "$manifest"
test "$(wc -c < "$manifest")" -le 65536
