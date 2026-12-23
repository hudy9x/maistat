#!/bin/bash
# Build dist/maistat.zip for a GitHub release. Publishes nothing.
# Universal if the Intel target is installed (rustup target add x86_64-apple-darwin),
# otherwise Apple silicon only.
set -euo pipefail
cd "$(dirname "$0")"

# Keep this machine's home folder out of the panic messages baked into the binary.
export RUSTFLAGS="--remap-path-prefix=$HOME=~"
ARM=aarch64-apple-darwin; INTEL=x86_64-apple-darwin
BINS=()
for t in $ARM $INTEL; do
  if [ -d "$(rustc --print sysroot)/lib/rustlib/$t/lib" ]; then
    cargo build --release --target "$t" --target-dir target/dist
    BINS+=("target/dist/$t/release/maistat")
  else
    echo "Skipping $t (target not installed)"
  fi
done

rm -rf dist && mkdir dist
lipo -create "${BINS[@]}" -output dist/maistat-bin
./package.sh dist/maistat.app dist/maistat-bin
rm dist/maistat-bin
ditto -c -k --norsrc --keepParent dist/maistat.app dist/maistat.zip
lipo -archs dist/maistat.app/Contents/MacOS/maistat
shasum -a 256 dist/maistat.zip
