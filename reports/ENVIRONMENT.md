# Development environment

As found and set up on 2026-12-29.

| | |
|---|---|
| Machine | cloud container, 4 virtual CPUs (Intel Xeon 2.10 GHz), 15 GB memory, Ubuntu 24.04 |
| Rust | 1.100.1, with targets for Android, ARM Linux and Cortex-M |
| Android | SDK platform 37.2, build tools 36.0.0, NDK 28.2.13676358, JDK 21, Gradle 9.6.1 |
| Emulator | Android 14 (API 34), x86_64. No hardware virtualization, so very slow |
| ARM | GCC 13.3 for aarch64, QEMU 8.2.2 user mode, `arm-none-eabi-gcc` |
| Arduino | arduino-cli 1.6.1, core `arduino:zephyr` 1.1.0, Arduino_RouterBridge 0.4.4 |
| Others | Python 3.13, Go 1.27 for `arduino-router` 0.11.0 |

**Not available:** a phone, a Raspberry Pi, an UNO Q, a camera, I2C, SPI, GPIO,
and a Bluetooth adapter. Everything that depends on them is listed in
[KNOWN_LIMITATIONS.md](../docs/KNOWN_LIMITATIONS.md) and prepared in
[tests/hardware](../tests/hardware/README.md).
