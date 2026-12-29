/* Used by scripts/build-mcu.sh check: invented chips, not a real wiring. */
#pragma once
#define SB_ANALOG_PINS { A0 }
#define SB_DIGITAL_PINS { 2 }
#define SB_MAX_RATE_HZ 200
#define SB_BUS_SENSORS { \
    { .name = "Fake motion", .kind = "accelerometer", .unit = "m/s^2", .wire = &Wire, .address = 0x19, .max_rate_hz = 100, \
      .check = { 0x0f }, .check_value = 0x33, .setup = { { 0x20, 0x57 }, { 0x23, 0x08 } }, .request = { 0xa8 }, .length = 6, \
      .fields = { { .first = 0, .bytes = 2, .little_endian = true, .is_signed = true, .scale = 0.5f }, \
                  { .first = 2, .bytes = 2, .little_endian = true, .is_signed = true, .scale = 0.5f }, \
                  { .first = 4, .bytes = 2, .little_endian = true, .shift = 4, .is_signed = true, .offset = 1 } } }, \
    { .name = "Fake converter", .kind = "voltage", .unit = "V", .spi = &SPI, .select_pin = 10, .spi_hz = 1000000, .max_rate_hz = 500, \
      .check = { 0x8f, 0x00 }, .check_value = 0x44, .request = { 0x01, 0x80, 0x00 }, \
      .fields = { { .bytes = 3, .bits = 10, .scale = 0.01f } } } }
