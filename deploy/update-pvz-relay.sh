#!/usr/bin/env bash
set -euo pipefail
trap 'printf "Relay update failed at line %s (exit %s).\n" "$LINENO" "$?" >&2' ERR

if [[ $# != 1 || $1 != --bundle ]]; then
    echo 'Pass --bundle and stream the release tar on standard input.' >&2
    exit 2
fi

root=/opt/pvz-relay-server
service=pvz-relay-server.service
origin=http://127.0.0.1:8765
umask 077
exec 9>"$root/.deploy.lock"
flock -x 9
stage=$(mktemp -d "$root/.deploy.XXXXXXXX")
rollback=0
cleanup() {
    local result=$?
    local restore_failed=0
    if (( rollback )); then
        echo 'Restoring the previous relay binary and configuration.' >&2
        systemctl stop "$service" || true
        mv -fT -- "$stage/previous-server" "$root/pvz-relay-server" || restore_failed=1
        if [[ -f "$stage/previous-config" ]]; then
            mv -fT -- "$stage/previous-config" "$root/game_config.json" || restore_failed=1
        else
            rm -f -- "$root/game_config.json" || restore_failed=1
        fi
        systemctl start "$service" || restore_failed=1
    fi
    if (( restore_failed )); then
        echo "Rollback failed. Deployment files retained in $stage." >&2
        exit 1
    fi
    rm -rf -- "$stage"
    exit "$result"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

cat > "$stage/bundle.tar"
tar -xOf "$stage/bundle.tar" pvz-relay-server > "$stage/next-server"
tar -xOf "$stage/bundle.tar" game_config.json > "$stage/next-config"
test -s "$stage/next-server"
chmod 0755 "$stage/next-server"
chmod 0644 "$stage/next-config"
python3 -c 'import json, pathlib, sys; sys.exit(not isinstance(json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8-sig")), dict))' "$stage/next-config"
cp -p -- "$root/pvz-relay-server" "$stage/previous-server"
if [[ -e "$root/game_config.json" ]]; then
    cp -p -- "$root/game_config.json" "$stage/previous-config"
fi

rollback=1
systemctl stop "$service"
mv -fT -- "$stage/next-server" "$root/pvz-relay-server"
mv -fT -- "$stage/next-config" "$root/game_config.json"
systemctl start "$service"
curl -fsS --max-time 5 --retry 5 --retry-connrefused "$origin/health" > "$stage/health.json"
curl -fsS --compressed --max-time 5 "$origin/config" > "$stage/live-config.json"
python3 - "$root/game_config.json" "$stage/live-config.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8-sig") as expected, open(sys.argv[2], encoding="utf-8") as live:
    if json.load(expected) != json.load(live):
        sys.exit("The relay did not load the deployed game configuration.")
PY
rollback=0
cat "$stage/health.json"
printf '\nPVZ_RELAY_CONFIG_SHA256=%s\n' "$(sha256sum "$root/game_config.json" | cut -d ' ' -f 1)"
