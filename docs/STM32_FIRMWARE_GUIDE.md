# UNO Q microcontroller firmware

| File | Content |
|---|---|
| `uno-q-firmware/stm32/sensbridge_mcu/board_config.h` | pins, rates, calibration: **edit this** |
| `uno-q-firmware/stm32/sensbridge_mcu/sensbridge_mcu.ino` | sampling and router calls |
| `uno-q-firmware/bridge-protocol/c/sb_bridge.{h,c}` | protocol, portable C99 |

## Build

```bash
scripts/build-mcu.sh check
```

runs the sketch on the PC against the Linux code with an imitated Arduino core,
and compiles the protocol for a Cortex-M33. This needs no Arduino tools and
**does not prove** that the sketch builds or runs on the board.

```bash
scripts/build-mcu.sh build
```

builds the real firmware. It needs `arduino-cli`, the core for the UNO Q and the
library `Arduino_RouterBridge`. `upload` also writes it to a connected board.

## Calibration

Analog inputs report raw converter counts until `SB_ADC_VOLTS_PER_COUNT` is set.
Measure a known voltage and divide it by the count shown. Values are not
converted with an assumed reference, because that would look exact and be wrong.

## Own sensors

Add an `sb_sensor` description and its reading in the sketch. Report failures
with `sb_report_fault`. Never publish a made-up value.

## Limits

16 sensors, 6 values each, 200 Hz as configured. Sampling is timed in `loop()`,
so intervals vary slightly; each sample carries its actual time. What the
router really sustains is unknown until measured.
