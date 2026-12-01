#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
git pull --ff-only
cargo build --locked --release --bin clipbridge-relay --target-dir target

stage=$(sudo mktemp /usr/local/bin/.clipbridge-relay.XXXXXX)
trap 'sudo rm -f -- "$stage"' EXIT
sudo install -m 0755 target/release/clipbridge-relay "$stage"
sudo mv -f -- "$stage" /usr/local/bin/clipbridge-relay

sudo systemctl restart clipbridge.service
sudo systemctl is-active clipbridge.service
git rev-parse --short HEAD
