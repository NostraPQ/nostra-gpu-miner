#!/bin/sh
# Builds the release files into dist/: the Windows and Linux programs, each packed with README.md and LICENSE
# (and mine.bat for Windows), plus SHA256SUMS. Runs on Linux or WSL (x86-64). The GitHub release is built by
# .github/workflows/release.yml with this script and these versions:
#
#   Rust 1.100.1, zig 0.17.1 (the Python package ziglang), cargo-zigbuild 0.25.0, python3
#
#   rustup toolchain install 1.100.1 --profile minimal --target x86_64-pc-windows-gnu,x86_64-unknown-linux-gnu
#   python3 -m venv venv && ./venv/bin/pip install ziglang==0.17.1 cargo-zigbuild==0.25.0
#   PATH="$PWD/venv/bin:$PATH" CARGO_ZIGBUILD_PYTHON_PATH="$PWD/venv/bin/python3" sh build.sh
#
# The same source and the same versions should give the same programs, so anyone can compare with a release's SHA256SUMS.
set -eu
cd "$(dirname "$0")"
TOOLCHAIN=${TOOLCHAIN:-1.100.1}
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
EPOCH=${SOURCE_DATE_EPOCH:-1797292800} # 2026-12-15 00:00 UTC, the time stamped on every packed file
CARGO_DIR=${CARGO_HOME:-$HOME/.cargo}
# Paths of the build computer are replaced, so they don't end up inside the programs. The last match wins.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=$CARGO_DIR=/cargo --remap-path-prefix=$PWD=/miner"

echo "rustc          $(rustc +"$TOOLCHAIN" -V)"
echo "cargo-zigbuild $(cargo zigbuild --version)"

cargo +"$TOOLCHAIN" zigbuild --release --locked --target x86_64-pc-windows-gnu
cargo +"$TOOLCHAIN" zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.28 # runs on glibc 2.28 and newer

rm -rf dist
python3 -I packaging/pack.py "$VERSION" "$EPOCH" \
  target/x86_64-pc-windows-gnu/release/nostra-gpu-miner.exe \
  target/x86_64-unknown-linux-gnu/release/nostra-gpu-miner dist
