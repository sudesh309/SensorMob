#!/usr/bin/env bash
# Build the UNO Q microcontroller firmware.
#
#   scripts/build-mcu.sh check            run the sketch on this PC (fake board)
#                                         and cross-compile the protocol code
#   scripts/build-mcu.sh build            build with arduino-cli
#   scripts/build-mcu.sh upload [PORT]    build and flash
set -euo pipefail
cd "$(dirname "$0")/.."
FQBN=${FQBN:-arduino:zephyr:unoq}
src=uno-q-firmware/stm32
proto=uno-q-firmware/bridge-protocol/c
out=target/mcu
warn=(-Wall -Wextra -Werror)

assemble() { # arduino-cli only sees files inside the sketch folder
    rm -rf "$out/sensbridge_mcu"
    mkdir -p "$out/sensbridge_mcu"
    cp "$src"/sensbridge_mcu/* "$proto"/sb_bridge.[ch] "$out/sensbridge_mcu/"
}

case ${1:-} in
check)
    mkdir -p "$out"
    for extra in "" "-DSB_ADC_VOLTS_PER_COUNT=0.01f -DSB_SIMULATED_SENSOR=1"; do
        gcc -std=c99 "${warn[@]}" -c "$proto/sb_bridge.c" -o "$out/sb_bridge.o"
        # shellcheck disable=SC2086 # several options
        g++ -std=c++17 "${warn[@]}" $extra -I"$proto" -I"$src/host-check" "$src/host-check/main.cpp" "$out/sb_bridge.o" -o "$out/sketch-check"
        [ -n "$extra" ] || "$out/sketch-check"
    done
    if command -v arm-none-eabi-gcc >/dev/null; then
        arm-none-eabi-gcc -std=c99 "${warn[@]}" -Os -mcpu=cortex-m33 -mthumb -mfpu=fpv5-sp-d16 -mfloat-abi=hard \
            -c "$proto/sb_bridge.c" -o "$out/sb_bridge-m33.o"
        arm-none-eabi-size "$out/sb_bridge-m33.o"
    else
        echo "arm-none-eabi-gcc not found: Cortex-M33 compilation skipped" >&2
    fi
    ;;
build | upload)
    command -v arduino-cli >/dev/null || { echo "arduino-cli is required" >&2; exit 1; }
    assemble
    arduino-cli compile --fqbn "$FQBN" --warnings all "$out/sensbridge_mcu"
    if [ "$1" = upload ]; then
        arduino-cli upload --fqbn "$FQBN" ${2:+--port "$2"} "$out/sensbridge_mcu"
    fi
    ;;
*)
    sed -n '2,8s/^# \{0,1\}//p' "$0"
    exit 2
    ;;
esac
