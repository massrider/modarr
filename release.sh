#!/bin/sh
# Puts the version in Cargo.toml on GitHub. Every open Modarr then offers it as an update.
# Usage: ./release.sh "What changed"
set -eu
cd "$(dirname "$0")"
[ $# -eq 1 ] || { echo 'Say what changed: ./release.sh "..."'; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
repo=massrider/modarr
if gh release view "v$version" --repo $repo >/dev/null 2>&1; then echo "v$version is already out. Raise the version in Cargo.toml."; exit 1; fi
# The tag must point at exactly the code that was built, or nobody can check the download.
git fetch -q origin
[ -z "$(git status --porcelain)" ] && [ "$(git rev-parse HEAD)" = "$(git rev-parse '@{u}')" ] || { echo "Commit and push everything first."; exit 1; }
./check.sh test
./check.sh windows
exe=target/win/x86_64-pc-windows-gnu/release/modarr-desktop.exe
python3 check_exe.py $exe
# The app is for any channel, so nothing personal may be inside. .private-words has one per line.
[ -s .private-words ] || { echo "There is no .private-words, so nothing can be checked. Not released."; exit 1; }
if strings -a $exe | grep -qiFf .private-words; then echo "The exe holds something from .private-words. Not released."; exit 1; fi
./check.sh metadata 2>/dev/null | sed "s#/cargo/#$HOME/.cache/modarr-cargo/#g" | python3 licenses.py
cp $exe Modarr.exe
gh release create "v$version" Modarr.exe target/LICENSES.txt --repo $repo --target "$(git rev-parse HEAD)" --title "Modarr $version" --notes "$1"
