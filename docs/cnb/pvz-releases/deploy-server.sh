#!/usr/bin/env bash
set -euo pipefail

public=out/public
python3 -u publish-release.py
unset CNB_TOKEN

case ${DEBIAN_DEPLOY_ENABLED:-false} in
  false) echo 'CNB attachments verified. Server deployment is disabled.'; exit 0 ;;
  true) ;;
  *) echo 'DEBIAN_DEPLOY_ENABLED must be true or false' >&2; exit 1 ;;
esac

: "${DEBIAN_SSH_HOST:?}" "${DEBIAN_SSH_PORT:?}" "${DEBIAN_SSH_USER:?}"
: "${DEBIAN_SSH_KEY_BASE64:?}" "${DEBIAN_SSH_KNOWN_HOSTS:?}"
[[ "$DEBIAN_SSH_HOST" =~ ^[A-Za-z0-9][A-Za-z0-9.-]*$ && "$DEBIAN_SSH_USER" =~ ^[a-z][a-z0-9_-]*$ ]]
[[ "$DEBIAN_SSH_PORT" =~ ^[1-9][0-9]{0,4}$ ]] && (( DEBIAN_SSH_PORT <= 65535 ))
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
printf '%s' "$DEBIAN_SSH_KEY_BASE64" | base64 -d > "$work/ssh-key"
printf '%s\n' "$DEBIAN_SSH_KNOWN_HOSTS" > "$work/known_hosts"
unset DEBIAN_SSH_KEY_BASE64

cp "$public/version.json" out/debian/
(cd out/debian && sha256sum pvz-relay-server-linux-x64 game_config.json release.json version.json > SHA256SUMS)
tar -C out/debian -cf - pvz-relay-server-linux-x64 game_config.json release.json version.json SHA256SUMS |
  ssh -T -i "$work/ssh-key" -p "$DEBIAN_SSH_PORT" \
    -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes \
    -o UserKnownHostsFile="$work/known_hosts" -o ConnectTimeout=15 \
    -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
    "$DEBIAN_SSH_USER@$DEBIAN_SSH_HOST" pvz-release-v2
