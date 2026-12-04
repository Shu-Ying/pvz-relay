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
trap 'rm -rf -- "$work"' EXIT
printf '%s\n' "$DEPLOY_SSH_KEY" > "$work/key"
printf '%s\n' "$DEPLOY_KNOWN_HOSTS" > "$work/known_hosts"
ssh_options=(-i "$work/key" -o BatchMode=yes -o IdentitiesOnly=yes -o ConnectTimeout=30
    -o "UserKnownHostsFile=$work/known_hosts" -o StrictHostKeyChecking=yes)
target="$DEPLOY_USER@$DEPLOY_HOST"
port=${DEPLOY_PORT:-22}

if [[ "$mode" == 'fetch-resources' ]]; then
    archive="release-inputs/zh-CN-${RELEASE_TAG#v}.zip"
    sftp -P "$port" "${ssh_options[@]}" -b - -- "$target" <<< "get $archive \"$work/resources.zip\""
    python3 Tools/Scripts/Package-Release-Mirror.py extract "$work/resources.zip" "$RUNNER_TEMP/pvz-game-resources"
    exit 0
fi

remote_dir="pvz-incoming-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT-${work##*.}"
files=(
    version.json mirror-provenance.json pvz-relay-windows-x64-full.zip
    pvz-relay-android-arm64-v8a-full.apk pvz-relay-server-windows-x64.exe pvz-relay-server-linux-x64
)
jq -n --arg version "${RELEASE_TAG#v}" --arg releases_dir "$DEPLOY_RELEASES_DIR" \
    --arg version_path "$DEPLOY_VERSION_PATH" \
    '{version: $version, releases_dir: $releases_dir, version_path: $version_path}' > "$work/deploy.json"

# SFTP and cmd.exe both start in the deployment account's home directory.
{
    printf 'put "%s" %s/deploy.json\n' "$work/deploy.json" "$remote_dir"
    printf 'put Tools/Scripts/Publish-Release-Mirror.ps1 %s/Publish-Release-Mirror.ps1\n' "$remote_dir"
    for file in "${files[@]}"; do printf 'put mirror-assets/%s %s/%s\n' "$file" "$remote_dir" "$file"; done
} > "$work/upload"
{
    for file in "${files[@]}" deploy.json Publish-Release-Mirror.ps1; do printf -- '-rm %s/%s\n' "$remote_dir" "$file"; done
    printf 'rmdir %s\n' "$remote_dir"
} > "$work/cleanup"

sftp -P "$port" "${ssh_options[@]}" -b - -- "$target" <<< "mkdir $remote_dir"
trap '
    sftp -P "$port" "${ssh_options[@]}" -b "$work/cleanup" -- "$target" ||
        echo "::warning::Could not remove incoming SFTP directory $remote_dir."
    rm -rf -- "$work"
' EXIT
sftp -P "$port" "${ssh_options[@]}" -b "$work/upload" -- "$target"
ssh -T -p "$port" "${ssh_options[@]}" -- "$target" \
    "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File ./$remote_dir/Publish-Release-Mirror.ps1 -Stage"
