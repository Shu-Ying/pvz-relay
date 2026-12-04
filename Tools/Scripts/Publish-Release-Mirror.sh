#!/usr/bin/env bash
set -euo pipefail

origin=https://pvz.diuse.work
windows=pvz-relay-windows-x64.zip
android=pvz-relay-android-arm64-v8a-release.apk
server=pvz-relay-server-linux-x64
provenance=pvz-relay-provenance.json
version_pattern='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'

fail() {
    echo "$*" >&2
    exit 1
}

operation=${1:-}
version=${2:-}
releases_dir=${3:-/var/www/pvz/releases}
version_path=${4:-/opt/pvz-relay-server/version.json}
[[ $version =~ $version_pattern ]] || fail 'Expected a version such as 1.0.2 or 1.0.2-rc.1.'
[[ $releases_dir == /* && $version_path == /* ]] || fail 'Mirror and manifest paths must be absolute.'
channel=stable
if [[ $version == *-* ]]; then channel=rc; fi
state_dir=$(dirname -- "$version_path")
candidate_root="$state_dir/releases/$channel"
candidate="$candidate_root/$version"

check_hash() {
    local file=$1 expected=$2 result
    [[ -s $file && $expected =~ ^[0-9a-f]{64}$ ]] || fail "Missing file or invalid digest: $file"
    result=$(sha256sum < "$file")
    [[ ${result%% *} == "$expected" ]] || fail "SHA-256 mismatch: $file"
}

read_manifest() {
    local manifest=$1
    [[ $(wc -c < "$manifest") -le 65536 ]] || fail "Manifest exceeds 64 KiB: $manifest"
    protocol=$(jq -er --arg version "$version" '
        select(.latest_version == $version and (.changelog | type) == "string")
        | .min_protocol | select(type == "number" and floor == . and . > 0 and . <= 4294967295)
    ' "$manifest")
    win_hash=$(jq -er '.windows.sha256 | strings' "$manifest")
    apk_hash=$(jq -er '.android.sha256 | strings' "$manifest")
    [[ $win_hash =~ ^[0-9a-f]{64}$ && $apk_hash =~ ^[0-9a-f]{64}$ ]] || fail 'Invalid manifest digest.'
    win_path="$version/$win_hash/$windows"
    apk_path="$version/$apk_hash/$android"
    jq -e --arg win "$origin/releases/$win_path" --arg apk "$origin/releases/$apk_path" \
        '.windows.url == $win and .android.url == $apk' "$manifest" > /dev/null
}

publish_file() {
    local source=$1 path=$2 expected=$3 directory temporary
    if [[ ! -e $path ]]; then
        directory=$(dirname -- "$path")
        mkdir -p -- "$directory"
        temporary=$(mktemp -- "$directory/.upload.XXXXXX")
        if ! install -m 0644 -- "$source" "$temporary" || ! ln -T -- "$temporary" "$path"; then
            rm -f -- "$temporary"
            fail "Could not publish $path."
        fi
        rm -- "$temporary"
    fi
    check_hash "$path" "$expected"
}

check_public_file() {
    local url=$1 expected=$2 result status_file status
    status_file=$(mktemp)
    if ! result=$(curl --fail --silent --show-error --proto '=https' --max-time 600 \
        --write-out '%{stderr}%{http_code}' "$url" 2> "$status_file" | sha256sum); then
        cat "$status_file" >&2
        rm -- "$status_file"
        fail "Could not verify public download: $url"
    fi
    status=$(<"$status_file")
    rm -- "$status_file"
    [[ $status == 200 && ${result%% *} == "$expected" ]] || fail "Public download status or digest mismatch: $url"
}

public_manifest_matches() {
    local file=$1 expected_protocol=$2 response status expected actual
    response=$(curl --silent --show-error --proto '=https' --max-time 15 \
        -H 'Cache-Control: no-cache' --write-out '\n%{http_code}' "$origin/version.json") || return 1
    status=${response##*$'\n'}
    if [[ ! -e $file ]]; then
        [[ $status == 404 ]]
        return
    fi
    if jq -e --argjson protocol "$expected_protocol" '.min_protocol > $protocol' "$file" > /dev/null; then
        # When rolling back, the older server hides the newer manifest until it is replaced.
        [[ $status == 404 ]]
        return
    fi
    [[ $status == 200 ]] || return 1
    expected=$(jq -cS . "$file") || return 1
    actual=$(jq -cS . <<< "${response%$'\n'*}") || return 1
    [[ $actual == "$expected" ]]
}

case $operation in
    stage)
        mkdir -p -- "$candidate_root"
        exec 9> "$state_dir/release.lock"
        flock -x 9
        incoming=$(mktemp -d -- "$candidate_root/.incoming.XXXXXX")
        trap 'rm -r -- "$incoming"' EXIT
        tar --extract --file=- --directory="$incoming" --no-same-owner --no-same-permissions -- \
            version.json "$provenance" "$windows" "$android" "$server"
        read_manifest "$incoming/version.json"
        check_hash "$incoming/$windows" "$win_hash"
        check_hash "$incoming/$android" "$apk_hash"
        server_hash=$(jq -er --arg version "$version" --argjson protocol "$protocol" --arg name "$server" '
            select(.version == $version and .protocol == $protocol and (.commit | test("^[a-f0-9]{40}$")))
            | .assets[$name] | strings
        ' "$incoming/$provenance")
        check_hash "$incoming/$server" "$server_hash"
        if [[ -d $candidate ]]; then
            cmp -s <(jq -S 'del(.changelog)' "$incoming/version.json") \
                <(jq -S 'del(.changelog)' "$candidate/version.json") || fail 'Existing candidate manifest differs.'
            cmp -s -- "$incoming/$provenance" "$candidate/$provenance" || fail 'Existing candidate provenance differs.'
            check_hash "$candidate/$server" "$server_hash"
        fi
        publish_file "$incoming/$windows" "$releases_dir/$win_path" "$win_hash"
        publish_file "$incoming/$android" "$releases_dir/$apk_path" "$apk_hash"
        if [[ ! -d $candidate ]]; then
            rm -- "$incoming/$windows" "$incoming/$android"
            chmod 0755 -- "$incoming" "$incoming/$server"
            chmod 0644 -- "$incoming/version.json" "$incoming/$provenance"
            printf '%s\n' "$server_hash" > "$incoming/server.sha256"
            mv -T -- "$incoming" "$candidate"
            trap - EXIT
        fi
        printf 'Staged %s release %s\n' "$channel" "$version"
        ;;
    activate)
        [[ $channel == stable ]] || fail 'Only stable releases can be activated.'
        expected_current=${5:-}
        [[ $expected_current == none || $expected_current =~ $version_pattern ]] || fail 'Provide the expected current manifest version or none.'
        [[ ${6:-} == --verified-windows-android ]] || fail 'Verify Windows and Android room play first.'
        exec 9> "$state_dir/release.lock"
        flock -x 9
        current=none
        if [[ -e $version_path ]]; then
            current=$(jq -er '.latest_version | strings' "$version_path")
        fi
        [[ $current == "$expected_current" || $current == "$version" ]] || fail "Unexpected active manifest version: $current"
        read_manifest "$candidate/version.json"
        check_hash "$releases_dir/$win_path" "$win_hash"
        check_hash "$releases_dir/$apk_path" "$apk_hash"
        check_hash "$candidate/$server" "$(<"$candidate/server.sha256")"
        check_public_file "$origin/releases/$win_path" "$win_hash"
        check_public_file "$origin/releases/$apk_path" "$apk_hash"
        health=$(curl --fail --silent --show-error --proto '=https' --max-time 15 \
            --write-out '\n%{http_code}' "$origin/health")
        [[ ${health##*$'\n'} == 200 ]] || fail 'Public /health did not return HTTP 200.'
        jq -e --arg version "$version" --argjson protocol "$protocol" \
            '.status == "ok" and .release_version == $version and .protocol_version == $protocol' \
            <<< "${health%$'\n'*}" > /dev/null || fail "Public /health is not serving $version with protocol $protocol."
        public_manifest_matches "$version_path" "$protocol" || fail 'Public /version.json differs from the current formal manifest. Check the service version_file and proxy route.'
        transaction=$(mktemp -d -- "$state_dir/.activate.XXXXXX")
        trap 'rm -f -- "$transaction/next"; if [[ ! -e $transaction/previous ]]; then rmdir -- "$transaction"; fi' EXIT
        if [[ -e $version_path ]]; then
            cp --preserve=mode -- "$version_path" "$transaction/previous"
        fi
        install -m 0644 -- "$candidate/version.json" "$transaction/next"
        mv -fT -- "$transaction/next" "$version_path"
        if ! public_manifest_matches "$candidate/version.json" "$protocol"; then
            if [[ -e $transaction/previous ]]; then
                mv -fT -- "$transaction/previous" "$version_path" || fail "Could not restore the previous manifest. Backup retained at $transaction/previous."
            else
                rm -- "$version_path" || fail "Could not remove the new manifest: $version_path"
            fi
            fail 'Public /version.json did not serve the new manifest. Restored the previous local state.'
        fi
        rm -f -- "$transaction/previous"
        printf 'Activated stable release %s with protocol %s\n' "$version" "$protocol"
        ;;
    *)
        fail 'Usage: Publish-Release-Mirror.sh {stage|activate} VERSION [RELEASES_DIR VERSION_PATH [EXPECTED_CURRENT --verified-windows-android]]'
        ;;
esac
