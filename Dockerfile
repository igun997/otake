# The Otake server: the web UI and the `otake` program on Debian, with ffmpeg.
#
#   docker build -t otake .
#   docker run -d -p 7878:7878 -e OTAKE_TOKEN=<admin token> \
#     -v otake-config:/config -v otake-data:/data -v otake-workspaces:/workspaces otake
#
# Settings live outside the image:
#   OTAKE_TOKEN  the admin token for this run (read by `otake serve`; never stored in the image)
#   /config      instance.toml: stored tokens and settings (XDG_CONFIG_HOME)
#   /data        the knowledge engine and other data (XDG_DATA_HOME); the engine is fetched
#                into it on the first start (OTAKE_SKIP_ENGINE=1 leaves it out)
# The address and port are flags of the command below. To change them, replace the whole
# command after the image name, e.g. `docker run ... otake --host 0.0.0.0 --port 9000 serve --root /workspaces`.
# The healthcheck assumes port 7878 inside the container.

FROM node:22-bookworm-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
COPY --from=web /src/web/dist ./web/dist
# `otake` alone needs no GUI libraries: only the C compiler that ring builds with.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p otake \
 && cp target/release/otake /otake

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg \
 && rm -rf /var/lib/apt/lists/*
RUN groupadd --system --gid 10001 otake \
 && useradd --system --uid 10001 --gid otake --home-dir /home/otake --create-home --shell /usr/sbin/nologin otake \
 && mkdir -p /config /data /workspaces \
 && chown otake:otake /config /data /workspaces
COPY --from=build /otake /usr/local/bin/otake
COPY --chmod=755 packaging/docker/entrypoint.sh /usr/local/bin/otake-entrypoint

ENV XDG_CONFIG_HOME=/config \
    XDG_DATA_HOME=/data \
    HOME=/home/otake
ENV OTAKE_IMAGE=1
USER otake
VOLUME ["/config", "/data", "/workspaces"]
EXPOSE 7878
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD curl -fsS http://127.0.0.1:7878/api/session >/dev/null || exit 1

# Fetches the knowledge engine into /data on the first start, then runs `otake` with the command.
ENTRYPOINT ["otake-entrypoint"]
CMD ["--host", "0.0.0.0", "--port", "7878", "serve", "--root", "/workspaces"]
