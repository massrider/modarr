#!/bin/sh
# Puts the version in Cargo.toml on GitHub. Every open Modarr then offers it as an update.
# Usage: ./release.sh "What changed"            a stable release: bundled changes, X.Y.0
#        ./release.sh --nightly "What changed"  a nightly: one small change on top of the newest stable, X.Y.N
# Stable releases are what /releases/latest gives, which every copy before 0.9 asks for. Nightlies are
# GitHub pre-releases, which only copies set to Nightly take. Only the newest 5 nightlies are kept.
set -eu
cd "$(dirname "$0")"
nightly=false
if [ "${1:-}" = --nightly ]; then nightly=true; shift; fi
[ $# -eq 1 ] || { echo 'Say what changed: ./release.sh [--nightly] "..."'; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
repo=massrider/modarr
# Stable moves the middle number and nightlies the last, so the two can never be mixed up.
patch=${version##*.}
if $nightly; then
    [ "$patch" != 0 ] || { echo "A nightly is X.Y.N with N above 0, not $version. Not released."; exit 1; }
    stable=$(gh release view --repo $repo --json tagName --jq .tagName)
    [ "${stable#v}" = "${version%.*}.0" ] || { echo "A nightly goes on top of the newest stable release, $stable: ${stable#v} plus one in the last number. Not $version. Not released."; exit 1; }
else
    [ "$patch" = 0 ] || { echo "A stable release is X.Y.0, not $version. Use --nightly for a small change. Not released."; exit 1; }
fi
# Never on GitHub: whoever has it can send an update to everyone. Lose it, and no copy accepts another update.
key=${MODARR_KEY:-$HOME/.config/modarr/update-key.pem}
[ -r "$key" ] || { echo "The signing key is not at $key. Not released."; exit 1; }
if gh release view "v$version" --repo $repo >/dev/null 2>&1; then echo "v$version is already out. Raise the version in Cargo.toml."; exit 1; fi
# The tag must point at exactly the code that was built, or nobody can check the download.
git fetch -q --tags origin
[ -z "$(git status --porcelain)" ] && [ "$(git rev-parse HEAD)" = "$(git rev-parse '@{u}')" ] || { echo "Commit and push everything first."; exit 1; }
# One line of history: a nightly holds all of the stable release under it, and a stable release holds every
# nightly before it, so nothing on Nightly is ever missing from the next Stable.
if $nightly; then
    git merge-base --is-ancestor "$stable" HEAD || { echo "This is not built on $stable. Not released."; exit 1; }
else
    last=$(gh release list --repo $repo --exclude-drafts --limit 200 --json tagName,isPrerelease --jq '.[] | select(.isPrerelease) | .tagName' | sort -V -r | head -n 1)
    [ -z "$last" ] || git merge-base --is-ancestor "$last" HEAD || { echo "The nightly $last is not in this. Not released."; exit 1; }
fi
./check.sh test
./check.sh windows
exe=target/win/x86_64-pc-windows-gnu/release/modarr-desktop.exe
python3 check_exe.py $exe
# The app is for any channel, so nothing personal may be inside. .private-words has one per line.
[ -s .private-words ] || { echo "There is no .private-words, so nothing can be checked. Not released."; exit 1; }
if strings -a $exe | grep -qiFf .private-words; then echo "The exe holds something from .private-words. Not released."; exit 1; fi
./check.sh metadata 2>/dev/null | sed "s#/cargo/#$HOME/.cache/modarr-cargo/#g" | python3 licenses.py
cp $exe Modarr.exe
printf 'Modarr %s %s' "$version" "$(sha256sum Modarr.exe | cut -d' ' -f1)" > target/signed.txt
openssl pkeyutl -sign -rawin -inkey "$key" -in target/signed.txt | base64 -w0 > Modarr.exe.sig
# Would the app itself accept it?
./check.sh test signed_release -- --ignored --exact update::tests::signed_release | grep -q '1 passed' || { echo "The app would refuse this signature. Not released."; exit 1; }
if $nightly; then
    gh release create "v$version" Modarr.exe Modarr.exe.sig target/LICENSES.txt --repo $repo --target "$(git rev-parse HEAD)" --title "Modarr $version (nightly)" --notes "$1" --prerelease --latest=false
    # Older nightlies go, with their tags. A stable release is never touched here.
    gh release list --repo $repo --exclude-drafts --limit 200 --json tagName,isPrerelease --jq '.[] | select(.isPrerelease) | .tagName' \
        | sort -V -r | tail -n +6 | while read -r old; do gh release delete "$old" --repo $repo --cleanup-tag --yes; done
else
    gh release create "v$version" Modarr.exe Modarr.exe.sig target/LICENSES.txt --repo $repo --target "$(git rev-parse HEAD)" --title "Modarr $version" --notes "$1" --latest
fi
