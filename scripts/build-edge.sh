#!/usr/bin/env bash
# Cross-build the Linux daemons for 64-bit ARM (Raspberry Pi OS 64-bit, UNO Q).
#
#   scripts/build-edge.sh          static release binaries
#   scripts/build-edge.sh package  the above as target/sensbridge-boards.tar.gz,
#                                  with installer, guides and the UNO Q sketch
#   scripts/build-edge.sh test     run the test suites as ARM code under QEMU
#
# Static musl binaries do not depend on the C library version of the board.
set -euo pipefail
cd "$(dirname "$0")/.."
case ${1:-build} in
build | package)
    t=aarch64-unknown-linux-musl
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
    cargo build --release --locked --target "$t" -p sensbridge-pi -p sensbridge-unoq -p sb-phone-sim
    for b in sensbridge-pi sensbridge-unoq sb-phone-sim; do
        file "target/$t/release/$b"
        if command -v qemu-aarch64-static >/dev/null && [ $b != sb-phone-sim ]; then
            qemu-aarch64-static "target/$t/release/$b" --help >/dev/null && echo "  starts under QEMU"
        fi
    done
    [ "${1:-}" = package ] || exit 0
    # Same paths as in the repository, because the installer expects them.
    p=target/package/sensbridge
    rm -rf target/package
    mkdir -p "$p/sensbridge_mcu"
    cp -r --parents scripts/install-edge.sh edge-node/deploy docs/{RASPBERRY_PI,UNO_Q,STM32_FIRMWARE}_GUIDE.md docs/TROUBLESHOOTING.md \
        "target/$t/release"/sensbridge-{pi,unoq} "$p/"
    cp uno-q-firmware/stm32/sensbridge_mcu/* uno-q-firmware/bridge-protocol/c/sb_bridge.[ch] "$p/sensbridge_mcu/"
    tar -C target/package --owner=0 --group=0 -czf target/sensbridge-boards.tar.gz sensbridge
    ls -l target/sensbridge-boards.tar.gz
    ;;
test)
    t=aarch64-unknown-linux-gnu
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64-static -L /usr/aarch64-linux-gnu"
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    # Emulation is slow; real-time tests need the CPU mostly to themselves.
    export RUST_TEST_THREADS=2
    # The daemon and client tests start further programs, which QEMU user mode
    # cannot do without binfmt; they run natively in the host suite.
    cargo test --locked --no-fail-fast --target "$t" -p sb-protocol -p sb-crypto -p sb-buffer -p sb-clock \
        -p sb-registry -p sb-transport -p sb-recorder -p sb-core -p sb-mcu-bridge
    cargo test --locked --no-fail-fast --target "$t" -p sb-edge-common --lib --test sources
    ;;
*)
    sed -n '2,8s/^# \{0,1\}//p' "$0"
    exit 2
    ;;
esac
