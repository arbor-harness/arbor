#!/bin/sh
# Builds the `arbor-server` that goes into a benchmark's task containers, into bench/dist.
#
# A container may be any Linux, with an older C library than this machine's or without
# OpenSSL, so the program is linked with nothing left to find at run time: against musl, with
# OpenSSL built in, and without dictation, which needs a sound library no container has.
#
#   bench/build.sh            for x86_64 containers, which is what benchmarks publish
#   bench/build.sh aarch64    for arm64 ones, as Docker runs on an Apple silicon Mac
#
# Needs rustup and uv (https://docs.astral.sh/uv/). uv fetches Zig, which is the C compiler
# and linker for the other system, and cargo-zigbuild, which has cargo use it.
set -eu

arch="${1:-x86_64}"
case "$arch" in
  x86_64 | aarch64) ;;
  *) echo "build.sh: x86_64 or aarch64, not $arch" >&2; exit 2 ;;
esac
target="$arch-unknown-linux-musl"
root="$(cd "$(dirname "$0")/.." && pwd)"

rustup target add "$target"
cd "$root"
uvx --with ziglang cargo-zigbuild zigbuild --release --locked \
  -p arbor-server --no-default-features --features vendored-tls --target "$target"

mkdir -p bench/dist
cp "target/$target/release/arbor-server" "bench/dist/arbor-server-$arch"
echo "bench/dist/arbor-server-$arch"
