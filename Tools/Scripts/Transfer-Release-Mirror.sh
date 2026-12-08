#!/usr/bin/env bash
set -euo pipefail

mode=${1:-}
case "$mode" in
    fetch-resources) required=(DEPLOY_HOST DEPLOY_USER DEPLOY_SSH_KEY DEPLOY_KNOWN_HOSTS) ;;
    stage) required=(DEPLOY_HOST DEPLOY_USER DEPLOY_SSH_KEY DEPLOY_KNOWN_HOSTS DEPLOY_RELEASES_DIR DEPLOY_VERSION_PATH) ;;
    *) echo 'Expected fetch-resources or stage.' >&2; exit 1 ;;
esac
[[ "$RELEASE_TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]

for variable in "${required[@]}"; do
    if [[ -z "${!variable:-}" ]]; then
        echo "::error::Missing Windows deployment secret: $variable"
        exit 1
    fi
done

umask 077
work=$(mktemp -d "$RUNNER_TEMP/pvz-deploy.XXXXXX")
ssh_options=(-i "$work/key" -o BatchMode=yes -o IdentitiesOnly=yes -o ConnectTimeout=30
    -o ServerAliveInterval=15 -o ServerAliveCountMax=4
    -o ControlMaster=auto -o "ControlPath=$work/ssh-mux" -o ControlPersist=60
    -o "UserKnownHostsFile=$work/known_hosts" -o StrictHostKeyChecking=yes)
target="$DEPLOY_USER@$DEPLOY_HOST"
port=${DEPLOY_PORT:-22}
upload_pid=
stage_complete=false

sftp_batch() {
    sftp -P "$port" "${ssh_options[@]}" -b - -- "$target"
}

cleanup() {
    if [[ -n "$upload_pid" ]]; then kill "$upload_pid" 2>/dev/null || true; fi
    if [[ "$stage_complete" == 'true' ]]; then
        sftp_batch < "$work/cleanup" || echo "::warning::Could not remove incoming SFTP directory $remote_dir."
    fi
    ssh -O exit -p "$port" "${ssh_options[@]}" -- "$target" 2>/dev/null || true
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
printf '%s\n' "$DEPLOY_SSH_KEY" > "$work/key"
printf '%s\n' "$DEPLOY_KNOWN_HOSTS" > "$work/known_hosts"

if [[ "$mode" == 'fetch-resources' ]]; then
    source_config=config/release-chinese-source.json
    if [[ -f "$source_config" ]]; then
        archive=$(jq -er '.default | strings | select(length > 0)' "$source_config")
    elif [[ -f "$RUNNER_TEMP/retry-chinese-source.json" ]]; then
        source_config="$RUNNER_TEMP/retry-chinese-source.json"
        archive=$(jq -r --arg tag "$RELEASE_TAG" '.legacy_tags[$tag] // ""' "$source_config")
    else
        echo "::error::Missing Chinese source configuration: $source_config"
        exit 1
    fi

    if [[ -z "$archive" ]]; then
        # Older tags without a pinned source still use their prepared release ZIP.
        archive="zh-CN-${RELEASE_TAG#v}.zip"
        sftp -P "$port" "${ssh_options[@]}" -b - -- "$target" <<< "get release-inputs/$archive \"$work/resources.zip\""
    else
        [[ "$archive" =~ ^zh-CN-[A-Za-z0-9._-]+\.zip$ ]]
        expected_hash=$(jq -er --arg name "$archive" '.archives[$name] | strings' "$source_config")
        [[ "$expected_hash" =~ ^[a-f0-9]{64}$ ]]
        echo "Generating Chinese resources for $RELEASE_TAG from $archive"
        sftp -P "$port" "${ssh_options[@]}" -b - -- "$target" <<< "get release-inputs/$archive \"$work/source.zip\""
        if ! printf '%s  %s\n' "$expected_hash" "$work/source.zip" | sha256sum --check --status; then
            echo "::error::Chinese resource source SHA-256 mismatch: $archive"
            exit 1
        fi
        jq -n --arg archive "$archive" --arg sha256 "$expected_hash" \
            '{archive: $archive, sha256: $sha256}' > "$RUNNER_TEMP/pvz-windows-source.json"
        python3 -m pip install --disable-pip-version-check --no-cache-dir --only-binary=:all: Pillow==13.0.0
        python3 -m zipfile -e "$work/source.zip" "$work/source"
        python3 Tools/Scripts/Prepare-Steam-Chinese.py "$work/source" "$work/source/font.ttf" \
            --output "$work/generated" --zip "$work/resources.zip"
    fi

    python3 Tools/Scripts/Package-Release-Mirror.py extract "$work/resources.zip" "$RUNNER_TEMP/pvz-game-resources"
    exit 0
fi

files=(
    pvz-relay-android-arm64-v8a-full.apk pvz-relay-server-windows-x64.exe pvz-relay-server-linux-x64
)
assemble_windows=false
if [[ -f mirror-assets/windows-assembly.json ]]; then
    assemble_windows=true
    files+=(windows-assembly.json windows-resources.zip pvz-relay-windows-x64.zip
        version-input.json mirror-provenance-input.json Package-Release-Mirror.py)
    if ! ssh -T -p "$port" "${ssh_options[@]}" -- "$target" \
        'python.exe -I -c "import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)"'; then
        echo '::error::The Windows SSH account needs Python 3.10 or later on PATH to assemble the ZIP.'
        exit 1
    fi
else
    files+=(version.json mirror-provenance.json pvz-relay-windows-x64-full.zip)
fi
jq -n --arg version "${RELEASE_TAG#v}" --arg releases_dir "$DEPLOY_RELEASES_DIR" \
    --arg version_path "$DEPLOY_VERSION_PATH" --arg server_service "${DEPLOY_SERVER_SERVICE:-}" \
    --arg server_exe_path "${DEPLOY_SERVER_EXE_PATH:-}" \
    --argjson assemble_windows "$assemble_windows" \
    '{version: $version, releases_dir: $releases_dir, version_path: $version_path,
      assemble_windows: $assemble_windows, server_service: $server_service, server_exe_path: $server_exe_path}' > "$work/deploy.json"

# Resume only byte-identical files, including on reruns of this workflow.
fingerprint=$(sha256sum "$work/deploy.json" Tools/Scripts/Publish-Release-Mirror.ps1 \
    "${files[@]/#/mirror-assets/}" | awk '{print $1}' | sha256sum | cut -d' ' -f1)
remote_dir="pvz-incoming-${RELEASE_TAG#v}-$fingerprint"

remote_size() {
    local listing
    listing=$(timeout 45s sftp -P "$port" "${ssh_options[@]}" -b - -- "$target" \
        <<< "ls -ln $remote_dir/$1" 2>&1) || return
    awk '$1 ~ /^-/ && $5 ~ /^[0-9]+$/ { print $5; exit }' <<< "$listing"
}

upload() {
    local source=$1 name=${1##*/} total attempt started advanced previous bytes result put_command
    total=$(wc -c < "$source")
    for attempt in 1 2 3; do
        printf 'Uploading %s (%s bytes), attempt %s/3\n' "$name" "$total" "$attempt"
        started=$SECONDS
        advanced=$SECONDS
        previous=$(remote_size "$name") || previous=
        if [[ -n "$previous" ]] && ((previous == total)); then
            printf 'Already transferred %s (%s bytes); SHA-256 will be checked during staging.\n' "$name" "$total"
            return
        fi
        put_command=put
        if [[ -n "$previous" ]] && ((previous > 0 && previous < total)); then
            put_command='put -a'
        fi
        previous=${previous:--1}
        # Leave room for SFTP WRITE headers under OpenSSH's 256 KiB message limit.
        sftp -P "$port" "${ssh_options[@]}" -R 256 -B 131072 -b - -- "$target" \
            <<< "$put_command \"$source\" $remote_dir/$name" &
        upload_pid=$!
        sleep 2
        while kill -0 "$upload_pid" 2>/dev/null; do
            if bytes=$(remote_size "$name"); then
                if [[ -n "$bytes" ]]; then
                    printf '%s: %s/%s bytes (%s%%) after %ss\n' \
                        "$name" "$bytes" "$total" "$((bytes * 100 / total))" "$((SECONDS - started))"
                    if ((bytes > previous)); then
                        previous=$bytes
                        advanced=$SECONDS
                    fi
                fi
            fi
            if ((SECONDS - advanced >= 900)); then
                echo "::warning::$name showed no upload progress for 15 minutes; reconnecting."
                kill "$upload_pid" 2>/dev/null || true
                break
            fi
            sleep 30
        done
        result=0
        wait "$upload_pid" || result=$?
        upload_pid=
        if ((result == 0)); then
            printf 'Uploaded %s (%s bytes)\n' "$name" "$total"
            return
        fi
    done
    echo "::error::Upload failed for $name after three attempts. Partial files are retained for an identical rerun."
    return 1
}

# SFTP and cmd.exe both start in the deployment account's home directory.
{
    for file in "${files[@]}" deploy.json Publish-Release-Mirror.ps1; do printf -- '-rm %s/%s\n' "$remote_dir" "$file"; done
    if [[ "$assemble_windows" == 'true' ]]; then
        for file in pvz-relay-windows-x64-full.zip version.json mirror-provenance.json version.tmp mirror-provenance.tmp; do
            printf -- '-rm %s/%s\n' "$remote_dir" "$file"
        done
    fi
    printf 'rmdir %s\n' "$remote_dir"
} > "$work/cleanup"

sftp_batch <<EOF
-mkdir $remote_dir
cd $remote_dir
EOF
upload "$work/deploy.json"
upload Tools/Scripts/Publish-Release-Mirror.ps1
for file in "${files[@]}"; do upload "mirror-assets/$file"; done
echo 'Uploads complete. Verifying and staging the mirror release.'
stage_args='-Stage'
if [[ "${DEPLOY_AUTO_ACTIVATE:-}" != 'false' ]]; then stage_args+=' -AutoActivate'; fi
ssh -T -p "$port" "${ssh_options[@]}" -- "$target" \
    "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File ./$remote_dir/Publish-Release-Mirror.ps1 $stage_args"
stage_complete=true
if [[ "$assemble_windows" == 'true' ]]; then
    for attempt in 1 2 3 4; do
        if sftp_batch <<< "get $remote_dir/version.json \"$work/version.json\""; then
            mv -- "$work/version.json" mirror-assets/version.json
            break
        fi
        if ((attempt == 4)); then
            echo '::error::Could not download the staged version.json after three retries.'
            exit 1
        fi
        sleep "$attempt"
    done
fi
