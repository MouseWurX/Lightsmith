#!/bin/sh
# Starts a Lamplight serverless worker on RunPod: the health answerer on PORT_HEALTH, then Lamplight's llama-server
# on PORT. When llama-server stops, the worker stops, and RunPod starts a fresh one when needed.
#
# Environment (set on the RunPod endpoint):
#   MODEL_PATH       the GGUF file, or its first part for a split model. When empty, the first .gguf found under
#                    MODEL_DIR is used (a split model's -00001-of- part first).
#   MODEL_DIR        where to look when MODEL_PATH is empty (default /runpod-volume, RunPod's network volume and
#                    cached models).
#   CONTEXT          context length in tokens (default 32768).
#   GPU_LAYERS       layers on the card (default 999: all).
#   LAMPLIGHT_ARGS   any more llama-server arguments.
#   PORT, PORT_HEALTH, HEALTH_CHECK_PATH: see the health answerer (defaults 8080, 8081, /ping).
set -eu

PORT="${PORT:-8080}"
PORT_HEALTH="${PORT_HEALTH:-8081}"
export PORT PORT_HEALTH

model="${MODEL_PATH:-}"
if [ -z "$model" ]; then
  dir="${MODEL_DIR:-/runpod-volume}"
  model="$(find "$dir" -name '*-00001-of-*.gguf' 2>/dev/null | sort | head -n 1)"
  [ -n "$model" ] || model="$(find "$dir" -name '*.gguf' ! -name 'mmproj*' 2>/dev/null | sort | head -n 1)"
fi
if [ -z "$model" ] || [ ! -f "$model" ]; then
  echo "No model found. Set MODEL_PATH on the endpoint, or put a .gguf file under ${MODEL_DIR:-/runpod-volume}." >&2
  exit 1
fi

lightsmith-runpod-health &

# --no-mmap: read the file once into memory instead of paging it in over a network volume, the slowest way to load.
# --no-webui: the worker serves the API only. Nothing here downloads or sends usage data.
# shellcheck disable=SC2086
exec llama-server --host 0.0.0.0 --port "$PORT" -m "$model" -ngl "${GPU_LAYERS:-999}" -c "${CONTEXT:-32768}" \
  --no-mmap --no-webui --jinja ${LAMPLIGHT_ARGS:-}
