#!/bin/sh
# Runs cargo in the build image, and builds the image first if it isn't there.
# Usage: ./check.sh test [...] | ./check.sh windows | ./check.sh wintest | ./check.sh metadata
set -eu
cd "$(dirname "$0")"
# Named after what is in it, so that a changed Dockerfile is never ignored.
image=modarr-desktop-build:$(sha256sum .docker/Dockerfile | cut -c1-12)
cache="$HOME/.cache/modarr-cargo"
mkdir -p "$cache"
docker image inspect $image >/dev/null 2>&1 || docker build -t $image .docker
if [ "${1:-}" = windows ]; then
    set -- build --locked --release --target x86_64-pc-windows-gnu --target-dir target/win
elif [ "${1:-}" = wintest ]; then
    # The tests that only Windows can run. Prints the .exe to start there.
    set -- test --locked --no-run --target x86_64-pc-windows-gnu --target-dir target/win
elif [ "${1:-}" = metadata ]; then
    set -- metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-gnu
else
    command=${1:?say test or windows}
    shift
    set -- "$command" --locked --target-dir target/linux "$@"
fi
# Leaves some of the computer free for everything else.
exec docker run --rm --cpus $(($(nproc) * 5 / 8)) --user "$(id -u):$(id -g)" -e CARGO_HOME=/cargo -e HOME=/tmp \
    -v "$cache:/cargo" -v "$PWD:/app" -w /app $image cargo "$@"
