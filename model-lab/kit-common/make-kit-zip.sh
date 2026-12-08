#!/usr/bin/env bash
# kit-common/make-kit-zip.sh KIT_DIR OUT_ZIP: zips a kit with the shared fixes inside it (KIT/kit-common/), so the pod
# script sources the one shared copy. Prints the zip's sha256 and the kit-common version.
set -euo pipefail
KIT=$(cd "$1" && pwd); OUTZ=$2; KC=$(cd "$(dirname "$0")" && pwd)
# Dec 3: refuse to zip a kit whose pod scripts don't go through safety.sh
for ps in "$KIT"/*-pod.sh "$KIT"/*/*-pod.sh; do [ -f "$ps" ] || continue; python3 "$KC/safety_check.py" "$ps" || exit 1; done
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
cp -r "$KIT" "$T/$(basename "$KIT")"; rm -rf "$T/$(basename "$KIT")/kit-common"
mkdir "$T/$(basename "$KIT")/kit-common"; cp "$KC"/*.py "$KC"/*.sh "$KC"/*.js "$KC"/README.md "$T/$(basename "$KIT")/kit-common/" 2>/dev/null || true
find "$T" -name __pycache__ -prune -exec rm -rf {} +
rm -f "$OUTZ"; ( cd "$T" && zip -qr "$OUTZ" "$(basename "$KIT")" )
echo "zip $(sha256sum "$OUTZ" | cut -c1-12)  kit-common $( cd "$KC" && sha256sum system-notes.js fold-system.py mock_rules.py harness.sh prelaunch.py format_check.py setup_check.py safety.sh safety_check.py | sha256sum | cut -c1-12)"
