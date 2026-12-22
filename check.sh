#!/bin/sh
# Runs cargo in the build image, and builds the image first if it isn't there.
# Usage: ./check.sh test [...] | ./check.sh windows
set -eu
cd "$(dirname "$0")"
image=modarr-desktop-build
cache="$HOME/.cache/modarr-cargo"
mkdir -p "$cache"
docker image inspect $image >/dev/null 2>&1 || docker build -t $image .docker
if [ "${1:-}" = windows ]; then
    set -- build --release --target x86_64-pc-windows-gnu --target-dir target/win
else
    command=${1:?say test or windows}
    shift
    set -- "$command" --target-dir target/linux "$@"
fi
# Leaves some of the computer free for everything else.
exec docker run --rm --cpus $(($(nproc) * 5 / 8)) --user "$(id -u):$(id -g)" -e CARGO_HOME=/cargo -e HOME=/tmp \
    -v "$cache:/cargo" -v "$PWD:/app" -w /app $image cargo "$@"
