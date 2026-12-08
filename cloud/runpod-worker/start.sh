#!/bin/sh
# Starts a Lamplight serverless worker on RunPod: the health answerer on PORT_HEALTH, then Lamplight's llama-server
# on PORT. When llama-server stops, the worker stops, and RunPod starts a fresh one when needed.
#
# Environment (set on the RunPod endpoint):
#   MODEL_PATH       the GGUF file, or its first part for a split model. When empty, the first .gguf found under
#                    MODEL_DIR is used (a split model's -00001-of- part first).
#   MODEL_DIR        where to look when MODEL_PATH is empty (default /runpod-volume, RunPod's network volume and
#                    cached models; Lightsmith sets the cached model's folder).
#   MODEL_FILE       with MODEL_DIR: the file's name to look for there (for a model with several quants), or the
#                    first part's name of a split model.
#   CONTEXT          context length in tokens (default 32768).
#   GPU_LAYERS       layers on the card (default 999: all).
#   LAMPLIGHT_ARGS   any more llama-server arguments.
#   MODEL_URL        with LOAD_GROW=1: a Hugging Face resolve address to stream the model from (Lamplight grow-load,
#                    Lamplight PR 69, not released yet). The server answers once the shared core is in and pulls
#                    experts as they are needed; the file lands at MODEL_PATH (default /runpod-volume/brain.gguf),
#                    so the next start on a kept volume is a normal load. Off unless LOAD_GROW=1 and the Lamplight
#                    release has llama-grow-get. HF_TOKEN, when set, goes to huggingface.co only.
#   GROW_ARGS        more llama-server arguments for grow-load (for example --moe-cache-mib for all experts).
#   PORT, PORT_HEALTH, HEALTH_CHECK_PATH: the image sets 8080, 8080, /health (Lamplight 50 answers RunPod itself).
#   LAMPLIGHT_HEALTH_LOADING=204 (set by default): Lamplight with patch 0303 answers its /health with 204 while
#                    loading. With PORT_HEALTH equal to PORT and HEALTH_CHECK_PATH=/health, RunPod asks llama-server
#                    directly and the health answerer is not started. Lamplight 49 and older lack 0303: set PORT_HEALTH=8081.
set -eu

PORT="${PORT:-8080}"
PORT_HEALTH="${PORT_HEALTH:-8081}"
export PORT PORT_HEALTH

grow=""
if [ "${LOAD_GROW:-0}" = "1" ] && [ -n "${MODEL_URL:-}" ] && command -v llama-grow-get >/dev/null 2>&1; then
  model="${MODEL_PATH:-/runpod-volume/brain.gguf}"
  if [ ! -f "$model" ]; then
    mkdir -p "$(dirname "$model")"
    llama-grow-get "$MODEL_URL" "$model" &
    grow=1
  fi
elif [ "${LOAD_GROW:-0}" = "1" ]; then
  echo "LOAD_GROW=1 needs MODEL_URL and a Lamplight release with llama-grow-get; loading normally." >&2
fi

model="${model:-${MODEL_PATH:-}}"
if [ -z "$model" ]; then
  dir="${MODEL_DIR:-/runpod-volume}"
  if [ -n "${MODEL_FILE:-}" ]; then
    model="$(find "$dir" -name "$MODEL_FILE" 2>/dev/null | sort | head -n 1)"
    [ -n "$model" ] || { echo "No $MODEL_FILE under $dir." >&2; exit 1; }
  fi
fi
if [ -z "$model" ]; then
  model="$(find "$dir" -name '*-00001-of-*.gguf' 2>/dev/null | sort | head -n 1)"
  [ -n "$model" ] || model="$(find "$dir" -name '*.gguf' ! -name 'mmproj*' 2>/dev/null | sort | head -n 1)"
fi
if [ -z "$grow" ] && { [ -z "$model" ] || [ ! -f "$model" ]; }; then
  echo "No model found. Set MODEL_PATH on the endpoint, or put a .gguf file under ${MODEL_DIR:-/runpod-volume}." >&2
  exit 1
fi

export LAMPLIGHT_HEALTH_LOADING="${LAMPLIGHT_HEALTH_LOADING:-204}"
if [ "$PORT_HEALTH" != "$PORT" ]; then
  lightsmith-runpod-health &
fi

# --no-mmap: read the file once into memory instead of paging it in over a network volume, the slowest way to load.
# --no-webui: the worker serves the API only. Nothing sends usage data; only grow-load downloads (the model, from Hugging Face).
# shellcheck disable=SC2086
if [ -n "$grow" ]; then
  # Grow-load: experts stay in the card's expert cache and arrive as the download reaches them.
  export LLAMA_LOAD_GROW=1
  exec llama-server --host 0.0.0.0 --port "$PORT" -m "$model" -ngl "${GPU_LAYERS:-999}" \
    -c "${CONTEXT:-32768}" -ot exps=CPU --moe-cache-cpu-share 0 --no-webui --jinja ${GROW_ARGS:-} ${LAMPLIGHT_ARGS:-}
fi
exec llama-server --host 0.0.0.0 --port "$PORT" -m "$model" -ngl "${GPU_LAYERS:-999}" -c "${CONTEXT:-32768}" \
  --no-mmap --no-webui --jinja ${LAMPLIGHT_ARGS:-}
