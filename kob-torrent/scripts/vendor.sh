#!/usr/bin/env bash
set -euo pipefail
shopt -s nullglob
here=$(cd "$(dirname "$0")/.." && pwd)
pin=$(awk '/^Pin:/{print $2}' "$here/UPSTREAM.md")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone -q https://github.com/torrentplayer/torrentplayer.git "$work/up"
git -C "$work/up" checkout -q "$pin"
patches=("$here"/upstream/patches/*.patch)
if ((${#patches[@]})); then
  git -C "$work/up" -c user.name=kob -c user.email=kob@invalid -c commit.gpgsign=false am -q "${patches[@]}"
fi
rm -rf "$here/vendor"
mkdir -p "$here/vendor"
for crate in crates/torrentplayer-swarm crates/torrentplayer-net \
  vendor/librqbit-dht vendor/librqbit-tracker-comms vendor/tokio-wireguard; do
  git -C "$work/up" archive HEAD "$crate" | tar -x -C "$work" --transform "s,^$(dirname "$crate"),out,"
done
rm -f "$work"/out/*/Cargo.lock
cp -r "$work"/out/. "$here/vendor/"
cp "$work"/up/LICENSE* "$here/vendor/"
