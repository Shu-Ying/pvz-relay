#!/bin/sh
set -eu
[ "${SSH_ORIGINAL_COMMAND:-}" = pvz-release-v2 ] || exit 64
exec /usr/bin/sudo -n /usr/bin/python3 -I /usr/local/lib/pvz/update.py receive
