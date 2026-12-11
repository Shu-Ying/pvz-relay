#!/usr/bin/env bash
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
public=out/public
repo=pvz-relay/pvz-releases
base="https://cnb.cool/$repo/-/releases/download/${RELEASE_TAG:?}"
api="https://api.cnb.cool/$repo/-/releases"
: "${CNB_TOKEN:?}"
cnb_api() {
  curl --fail --silent --show-error --proto '=https' --connect-timeout 15 --max-time 60 \
    -H "Authorization: Bearer $CNB_TOKEN" -H 'Accept: application/json' "$@"
}
release=$(cnb_api "$api/tags/$RELEASE_TAG")
release_id=$(jq -er '.id | strings | select(test("^[A-Za-z0-9_-]+$"))' <<< "$release")
release_api="$api/$release_id"

for asset in pvz-relay-windows-x64-full.zip pvz-relay-android-arm64-v8a-full.apk version.json; do
  # Leave present attachments in place and verify their bytes on retry.
  if ! jq -e --arg name "$asset" 'any(.assets[]?; .name == $name)' <<< "$release" > /dev/null; then
    payload=$(jq -nc --arg asset "$asset" --argjson size "$(wc -c < "$public/$asset")" \
      '{asset_name:$asset, size:$size, overwrite:false, ttl:0}')
    urls=$(cnb_api -H 'Content-Type: application/json' --data-binary "$payload" "$release_api/asset-upload-url")
    upload_url=$(jq -er '.upload_url | strings | select(startswith("https://"))' <<< "$urls")
    verify_url=$(jq -er '.verify_url | strings' <<< "$urls")
    if [[ "$verify_url" == /"$repo"/-* ]]; then verify_url="https://api.cnb.cool$verify_url"; fi
    [[ "$verify_url" == "$release_api/asset-upload-confirmation/"* ]]
    curl --fail --silent --show-error --globoff --proto '=https' --retry 3 \
      --connect-timeout 15 --max-time 600 --upload-file "$public/$asset" "$upload_url" -o /dev/null
    cnb_api --globoff --request POST "$verify_url" -o /dev/null
  fi
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 4 --retry-all-errors --connect-timeout 15 --max-time 600 "$base/$asset" -o "$work/download"
  cmp "$public/$asset" "$work/download"
done
unset CNB_TOKEN

case ${RELAY_DEPLOY_ENABLED:-false} in
  false) echo 'CNB attachments verified. Server deployment is disabled.'; exit 0 ;;
  true) ;;
  *) echo 'RELAY_DEPLOY_ENABLED must be true or false' >&2; exit 1 ;;
esac

: "${RELAY_SSH_HOST:?}" "${RELAY_SSH_PORT:?}" "${RELAY_SSH_USER:?}"
: "${RELAY_SSH_KEY_BASE64:?}" "${RELAY_SSH_KNOWN_HOSTS:?}"
[[ "$RELAY_SSH_HOST" =~ ^[A-Za-z0-9][A-Za-z0-9.-]*$ && "$RELAY_SSH_USER" =~ ^[a-z][a-z0-9_-]*$ ]]
[[ "$RELAY_SSH_PORT" =~ ^[1-9][0-9]{0,4}$ ]] && (( RELAY_SSH_PORT <= 65535 ))
umask 077
printf '%s' "$RELAY_SSH_KEY_BASE64" | base64 -d > "$work/ssh-key"
printf '%s\n' "$RELAY_SSH_KNOWN_HOSTS" > "$work/known_hosts"
unset RELAY_SSH_KEY_BASE64

server=out/Server.exe
manifest=$public/version.json
jq -nc --argjson exe_bytes "$(wc -c < "$server")" --argjson manifest_bytes "$(wc -c < "$manifest")" \
  --arg exe_sha "$(sha256sum < "$server" | cut -d' ' -f1)" \
  --arg manifest_sha "$(sha256sum < "$manifest" | cut -d' ' -f1)" \
  '{exe_bytes:$exe_bytes, manifest_bytes:$manifest_bytes, exe_sha:$exe_sha, manifest_sha:$manifest_sha}' > "$work/header"
cat "$work/header" "$manifest" "$server" |
  ssh -T -i "$work/ssh-key" -p "$RELAY_SSH_PORT" \
    -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$work/known_hosts" -o ConnectTimeout=15 \
    -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
    "$RELAY_SSH_USER@$RELAY_SSH_HOST" pvz-release-v1

origin=https://pvz.diuse.work
curl --fail --silent --show-error --max-time 15 "$origin/health" > "$work/health"
curl --fail --silent --show-error --max-time 15 "$origin/version.json" > "$work/active"
jq -e --slurpfile expected "$manifest" \
  '.status == "ok" and .release_version == $expected[0].latest_version and .protocol_version == $expected[0].min_protocol' \
  "$work/health" > /dev/null
jq -e --slurpfile expected "$manifest" '. == $expected[0]' "$work/active" > /dev/null
