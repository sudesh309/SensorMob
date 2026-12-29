#!/usr/bin/env bash
# Generate the Kotlin bindings for the desktop JVM and test them against the
# real library and daemon. Needs JDK 21, not the Android SDK.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked -p sb-uniffi --features bindgen -p sensbridge-pi
out=tests/kotlin-bindings/build/uniffi
rm -rf "$out"
target/debug/uniffi-bindgen generate --library target/debug/libsensbridge.so --language kotlin \
    --config tests/kotlin-bindings/uniffi.toml --no-format --out-dir "$out"
exec "${GRADLE:-gradle}" -p tests/kotlin-bindings --no-daemon -q test
