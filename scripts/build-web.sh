#!/bin/sh
# Build the web UI into web/dist. The otake binary embeds that folder at
# compile time, so run this before `cargo build` (on the build machine:
# `rcargo remote shell sh scripts/build-web.sh`).
set -eu
cd "$(dirname "$0")/../web"
npm ci --no-audit --no-fund
npm run build
