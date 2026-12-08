# Lamplight serverless worker for RunPod (load balancing endpoint). Build from the repository root:
#
#   docker build -f cloud/runpod-worker/Dockerfile -t lightsmith-lamplight-worker .
#
# Defaults: Lamplight 50 (lamplight-50b12359) over llama.cpp's CUDA server image b12359. For another release pass
# LAMPLIGHT_TAG and LLAMACPP_IMAGE (same llama.cpp base), and LAMPLIGHT_SHA256 to pin the archive.
# The image holds a Lamplight release as published (nothing patched or rebuilt here) and Lightsmith's small health
# answerer. See README.md beside this file.

# Lamplight's llama.cpp base build (Lamplight 50: b12359). Declared before the first FROM so the second can use it.
ARG LLAMACPP_IMAGE=ghcr.io/ggml-org/llama.cpp:server-cuda13-v1.0.0-b12359-b1b770d

FROM rust:1-slim-bookworm AS health
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lightsmith-runpod-health

# Lamplight goes over the official llama.cpp build of the same base (the owner's install rule), here llama.cpp's own
# CUDA server image at that build. Lamplight 50: base b12359.
FROM ${LLAMACPP_IMAGE}
ARG LAMPLIGHT_TAG=lamplight-50b12359
ARG LAMPLIGHT_URL=https://github.com/MouseWurX/Lamplight/releases/download/${LAMPLIGHT_TAG}/${LAMPLIGHT_TAG}-linux-x64.tar.gz
# Pin the archive by passing its SHA-256. Left empty, the release's own .sha256 file is used, which only guards
# against a broken download.
ARG LAMPLIGHT_SHA256=
USER root
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
 && curl -fsSL --proto '=https' -o /tmp/lamplight.tar.gz "$LAMPLIGHT_URL" \
 && sum="$LAMPLIGHT_SHA256" \
 && if [ -z "$sum" ]; then sum="$(curl -fsSL --proto '=https' "$LAMPLIGHT_URL.sha256" | cut -d' ' -f1)"; fi \
 && echo "$sum  /tmp/lamplight.tar.gz" | sha256sum -c - \
 && server_dir="$(dirname "$(command -v llama-server 2>/dev/null || find / -xdev -type f -name llama-server 2>/dev/null | head -n 1)")" \
 && test -d "$server_dir" \
 && mkdir -p /tmp/lamplight && tar -xzf /tmp/lamplight.tar.gz -C /tmp/lamplight \
 && top="$(find /tmp/lamplight -type f -name llama-server -printf '%h\n' | head -n 1)" \
 && cp -a "${top:-/tmp/lamplight}/." "$server_dir/" \
 && ln -sf "$server_dir/llama-server" /usr/local/bin/llama-server \
 && if [ -f "$server_dir/llama-grow-get" ]; then ln -sf "$server_dir/llama-grow-get" /usr/local/bin/llama-grow-get; fi \
 && echo "$server_dir" > /etc/ld.so.conf.d/lamplight.conf && ldconfig \
 && rm -rf /tmp/lamplight /tmp/lamplight.tar.gz /var/lib/apt/lists/*
COPY --from=health /src/target/release/lightsmith-runpod-health /usr/local/bin/
COPY cloud/runpod-worker/start.sh /usr/local/bin/start-worker
# No data out: no Hugging Face downloads at run time, no usage reports.
# Health: Lamplight 50 and later answer RunPod on /health themselves (204 while loading). For Lamplight 49 or older
# set PORT_HEALTH=8081 and HEALTH_CHECK_PATH=/ping on the endpoint: start.sh then starts the health answerer.
ENV HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 DO_NOT_TRACK=1 PORT=8080 PORT_HEALTH=8080 HEALTH_CHECK_PATH=/health LAMPLIGHT_HEALTH_LOADING=204
EXPOSE 8080 8081
ENTRYPOINT []
CMD ["start-worker"]
