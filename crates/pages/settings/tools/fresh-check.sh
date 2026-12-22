#!/bin/sh
# Starts Bob's Node brain on a fresh profile and runs the round-trip check of every setting against it.
#   sh fresh-check.sh BOB_APP_DIR [PORT]
# A few settings need something in place first, as on a real computer: another Bob on the list (share.borrow.*),
# a backup folder (backup.auto). Those are set up here and removed with the profile.
set -e
APP=${1:?path to Bob app/ folder}; PORT=${2:-7795}
HERE=$(cd "$(dirname "$0")" && pwd)
HOME_DIR=$(mktemp -d); mkdir -p "$HOME_DIR/agent" "$HOME_DIR/backups"
cp "$APP/config.example.json" "$HOME_DIR/config.json"
(cd "$APP" && BOB_TEST=1 BOB_CONFIG="$HOME_DIR/config.json" BOB_AGENT_DIR="$HOME_DIR/agent" BOB_PORT=$PORT HOME="$HOME_DIR" node src/server.js >"$HOME_DIR/brain.log" 2>&1) &
PID=$!
trap 'kill $PID 2>/dev/null; rm -rf "$HOME_DIR"' EXIT
i=0; until curl -sf "http://127.0.0.1:$PORT/api/hardware" >/dev/null; do i=$((i+1)); [ $i -gt 60 ] && { cat "$HOME_DIR/brain.log"; exit 1; }; sleep 1; done
post() { curl -sf -H 'x-bob: 1' -H 'content-type: application/json' -d "$2" "http://127.0.0.1:$PORT$1" >/dev/null; }
post /api/share-brains '{"addBob":{"name":"Check","address":"100.64.0.9:7777","passcode":"check-passcode"}}' || true
post /api/backup "{\"backup\":{\"folder\":\"$HOME_DIR/backups\"}}" || true
python3 -I "$HERE/roundtrip.py" --port "$PORT"
