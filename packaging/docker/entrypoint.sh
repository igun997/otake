#!/bin/sh
# Starts the Otake server in the image. The knowledge engine lives in /data, which is a
# volume, so it is fetched on the first start and kept from then on.
# OTAKE_SKIP_ENGINE=1 leaves it out (search then matches words only).
set -eu

engine="${XDG_DATA_HOME:-$HOME/.local/share}/otake/uteke"
if [ "${OTAKE_SKIP_ENGINE:-}" != "1" ] && [ ! -d "$engine" ]; then
  echo "otake: installing the knowledge engine (first start)"
  otake uteke install ||
    echo "otake: the knowledge engine was not installed; search matches words only until 'otake uteke install' succeeds" >&2
fi

exec otake "$@"
