# UNO Q microcontroller firmware

| File | Content |
|---|---|
| `uno-q-firmware/stm32/sensbridge_mcu/board_config.h` | pins, rates, calibration: **edit this** |
| `uno-q-firmware/stm32/sensbridge_mcu/sensbridge_mcu.ino` | sampling and router calls |
| `uno-q-firmware/stm32/sensbridge_mcu/bus_sensors.h` | I2C and SPI |
| `uno-q-firmware/bridge-protocol/c/sb_bridge.{h,c}` | protocol, portable C99 |

## Build

```bash
scripts/build-mcu.sh check
```

runs the sketch on the PC with an imitated Arduino core and imitated I2C and SPI
chips, and compiles the protocol for a Cortex-M33. This needs no Arduino tools.

```bash
scripts/build-mcu.sh router
```

runs the sketch on the PC with Arduino's real library and the real
`arduino-router`, connected to our Linux service and a test phone. Pins, Zephyr
and the serial driver are replaced; the line is slowed down to 115200 baud. It
also needs Go. The first step on a real board is still open.

```bash
scripts/build-mcu.sh build
```

builds the real firmware. `upload` also writes it to a connected board. Both
need `arduino-cli` with the board's core and Arduino's library:

```bash
arduino-cli core install arduino:zephyr
```

```bash
arduino-cli lib install Arduino_RouterBridge
```

The board package contains the complete sketch in the folder `sensbridge_mcu`.
It builds without this repository:

```bash
arduino-cli compile --fqbn arduino:zephyr:unoq sensbridge_mcu
```

Built with arduino-cli 1.6.1, core 1.1.0 and Arduino_RouterBridge 0.4.4: 88 kB
of program memory (11 %) and 40 kB of RAM (15 %); with the two I2C and SPI
examples 97 kB and 46 kB.

## Calibration

Analog inputs report raw converter counts until `SB_ADC_VOLTS_PER_COUNT` is set.
Measure a known voltage and divide it by the count shown. Values are not
converted with an assumed reference, because that would look exact and be wrong.

## I2C and SPI sensors

Describe them in `board_config.h`; it contains two examples, and
`bus_sensors.h` explains every setting. Take the values from the data sheet. The
compiler refuses descriptions that cannot work.

- `setup` is written when the sensor is switched on, and again after a failure.
- `check` reads an identification register, so that a wrong or missing chip is
  reported as a fault. **Always use it with SPI if the chip has one**: Arduino's
  core does not report SPI errors, so a missing chip cannot be noticed otherwise.
- After a failure the sensor is tried again once per second.
- The core sends a stop between writing the register and reading. Chips that
  insist on a repeated start need own code.
- SPI clocks below 1 MHz are refused, because the core would use 1 MHz.

To keep your configuration outside this repository:

```bash
BOARD_CONFIG=~/my_board_config.h scripts/build-mcu.sh upload
```

## Other sensors

Add an `sb_sensor` description and its reading in the sketch. Report failures
with `sb_report_fault`. Never publish a made-up value.

## Limits

- 16 sensors, 6 values each, 200 Hz as configured.
- Sampling is timed in `loop()`, so intervals vary slightly; each sample carries
  its actual time.
- `analogRead` delivers 10 bits unless the sketch changes that. The core returns
  negative numbers for errors; the sketch reports those as a fault.
- Arduino's library accepts messages up to 256 bytes. Ours stay below.
- The serial line is the bottleneck. On a PC, with the line slowed down to
  115200 baud, 6 inputs reached:

| Asked for, each | Readings per second | Share |
|---|---|---|
| 25 Hz | 149 | 99 % |
| 50 Hz | 302 | 101 % |
| 100 Hz | 603 | 101 % |
| 200 Hz | 842 | 70 %, the rest is reported as lost |

  The board itself was not part of this measurement.
