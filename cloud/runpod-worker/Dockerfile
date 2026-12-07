# Lamplight serverless worker for RunPod (load balancing endpoint). Build from the repository root:
#
#   docker build -f cloud/runpod-worker/Dockerfile \
#     --build-arg LAMPLIGHT_URL=<Lamplight release archive for Linux x64 with CUDA> \
#     --build-arg LAMPLIGHT_SHA256=<its SHA-256> -t lightsmith-lamplight-worker .
#
# The image holds a Lamplight release as published (nothing patched or rebuilt here) and Lightsmith's small health
# answerer. See README.md beside this file.

FROM rust:1-slim-bookworm AS health
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lightsmith-runpod-health

FROM nvidia/cuda:12.8.1-runtime-ubuntu24.04
ARG LAMPLIGHT_URL
ARG LAMPLIGHT_SHA256
RUN test -n "$LAMPLIGHT_URL" && test -n "$LAMPLIGHT_SHA256" || { echo "Set LAMPLIGHT_URL and LAMPLIGHT_SHA256." >&2; exit 1; } \
 && apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip libgomp1 \
 && curl -fsSL --proto '=https' -o /tmp/lamplight.archive "$LAMPLIGHT_URL" \
 && echo "$LAMPLIGHT_SHA256  /tmp/lamplight.archive" | sha256sum -c - \
 && mkdir -p /opt/lamplight \
 && (unzip -q /tmp/lamplight.archive -d /opt/lamplight || tar -xf /tmp/lamplight.archive -C /opt/lamplight) \
 && rm /tmp/lamplight.archive \
 && server="$(find /opt/lamplight -type f -name llama-server | head -n 1)" && test -n "$server" \
 && ln -s "$server" /usr/local/bin/llama-server \
 && echo "$(dirname "$server")" > /etc/ld.so.conf.d/lamplight.conf && ldconfig \
 && apt-get purge -y curl unzip && apt-get autoremove -y && rm -rf /var/lib/apt/lists/*
COPY --from=health /src/target/release/lightsmith-runpod-health /usr/local/bin/
COPY cloud/runpod-worker/start.sh /usr/local/bin/start-worker
# No data out: no Hugging Face downloads at run time, no usage reports.
ENV HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 DO_NOT_TRACK=1 PORT=8080 PORT_HEALTH=8081
EXPOSE 8080 8081
CMD ["start-worker"]
