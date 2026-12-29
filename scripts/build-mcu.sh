#!/usr/bin/env bash
# Build the UNO Q microcontroller firmware.
#
#   scripts/build-mcu.sh check            run the sketch on this PC (fake board)
#                                         and cross-compile the protocol code
#   scripts/build-mcu.sh build            build with arduino-cli
#   scripts/build-mcu.sh router           run the sketch on this PC with Arduino's
#                                         real library, router and our service
#   scripts/build-mcu.sh upload [PORT]    build and flash
#
# BOARD_CONFIG=FILE uses your own file in place of board_config.h.
set -euo pipefail
cd "$(dirname "$0")/.."
ROUTER_VERSION=${ROUTER_VERSION:-v0.11.0}
FQBN=${FQBN:-arduino:zephyr:unoq}
src=uno-q-firmware/stm32
proto=uno-q-firmware/bridge-protocol/c
out=target/mcu
warn=(-Wall -Wextra -Werror)

assemble() { # arduino-cli only sees files inside the sketch folder
    rm -rf "$out/sensbridge_mcu"
    mkdir -p "$out/sensbridge_mcu"
    cp "$src"/sensbridge_mcu/* "$proto"/sb_bridge.[ch] "$out/sensbridge_mcu/"
    [ -z "$1" ] || cp "$1" "$out/sensbridge_mcu/board_config.h"
}

case ${1:-} in
check)
    mkdir -p "$out"
    gcc -std=c99 "${warn[@]}" -c "$proto/sb_bridge.c" -o "$out/sb_bridge.o"
    run() { # PROGRAM CONFIG [OPTION...]
        assemble "$2"
        g++ -std=gnu++17 "${warn[@]}" "${@:3}" -I"$src/host-check" -I"$out/sensbridge_mcu" "$src/host-check/$1.cpp" "$out/sb_bridge.o" -o "$out/$1"
    }
    run main "" -DSB_ADC_VOLTS_PER_COUNT=0.01f -DSB_SIMULATED_SENSOR=1
    run main ""
    "$out/main"
    run bus "$src/host-check/bus_config.h"
    "$out/bus"
    if command -v arm-none-eabi-gcc >/dev/null; then
        arm-none-eabi-gcc -std=c99 "${warn[@]}" -Os -mcpu=cortex-m33 -mthumb -mfpu=fpv5-sp-d16 -mfloat-abi=hard \
            -c "$proto/sb_bridge.c" -o "$out/sb_bridge-m33.o"
        arm-none-eabi-size "$out/sb_bridge-m33.o"
    else
        echo "arm-none-eabi-gcc not found: Cortex-M33 compilation skipped" >&2
    fi
    ;;
router)
    command -v go >/dev/null || { echo "go is required to build arduino-router" >&2; exit 1; }
    core=$(printf '%s\n' "$(arduino-cli config get directories.data)"/packages/arduino/hardware/zephyr/*/cores/arduino | sort -V | tail -1)
    libs=$(arduino-cli config get directories.user)/libraries
    for need in "$core/api" "$libs/Arduino_RouterBridge"; do
        [ -d "$need" ] || { echo "not installed: $need (see docs/STM32_FIRMWARE_GUIDE.md)" >&2; exit 1; }
    done
    d=$out/router
    mkdir -p "$d"
    GOBIN=$PWD/$d go install "github.com/arduino/arduino-router@$ROUTER_VERSION"
    # Only the portable part of the core; the rest would replace this PC's own headers.
    mkdir -p "$d/core"
    ln -sfn "$core/api" "$d/core/api"
    ln -sfn "$core/DebugLog.h" "$d/core/DebugLog.h" # the core replaces this library
    # Foreign code is a system include: its warnings are not ours to fix.
    flags=(-O1 -pthread -ffunction-sections -DARDUINO=10607 -DARDUINO_ARCH_ZEPHYR -DARDUINO_UNO_Q -include stdlib.h
        -I"$src/router-check/shim" -I"$proto" -I"$src/sensbridge_mcu" -isystem "$d/core")
    for l in "$libs"/{Arduino_RouterBridge,Arduino_RPClite}/src "$libs"/{MsgPack,DebugLog,ArxContainer,ArxTypeTraits}; do
        flags+=(-isystem "$l")
    done
    gcc -std=c99 "${warn[@]}" -c "$proto/sb_bridge.c" -o "$d/sb_bridge.o"
    g++ -std=gnu++17 -Wall -Wextra "${flags[@]}" -include Arduino.h -x c++ -c "$src/sensbridge_mcu/sensbridge_mcu.ino" -o "$d/sketch.o"
    g++ -std=gnu++17 -Wall -Wextra "${flags[@]}" -c "$src/router-check/main.cpp" -o "$d/main.o"
    g++ -std=gnu++17 -w -Wl,--gc-sections "${flags[@]}" "$libs/Arduino_RouterBridge/src/singletons.cpp" \
        "$core"/api/{String,Print,Stream,IPAddress,Common}.cpp "$core/itoa.cpp" "$d"/{main,sketch,sb_bridge}.o -o "$d/board"
    SB_ROUTER=$PWD/$d/arduino-router SB_BOARD=$PWD/$d/board \
        cargo test -p sensbridge-unoq --test real_router -- --ignored --nocapture --test-threads 1
    ;;
build | upload)
    command -v arduino-cli >/dev/null || { echo "arduino-cli is required" >&2; exit 1; }
    assemble "${BOARD_CONFIG:-}"
    arduino-cli compile --fqbn "$FQBN" --warnings all "$out/sensbridge_mcu"
    if [ "$1" = upload ]; then
        arduino-cli upload --fqbn "$FQBN" ${2:+--port "$2"} "$out/sensbridge_mcu"
    fi
    ;;
*)
    sed -n '2,12s/^# \{0,1\}//p' "$0"
    exit 2
    ;;
esac
