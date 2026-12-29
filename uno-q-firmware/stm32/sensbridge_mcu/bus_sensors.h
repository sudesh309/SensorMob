/* Reads I2C and SPI sensors that are described in board_config.h.
 *
 * The description comes from the sensor's data sheet: which bytes to send and
 * how to read the answer. Sensors that need more than that need own code. */
#pragma once

#include <SPI.h>
#include <Wire.h>
#include <initializer_list>

#include "sb_bridge.h"

/* Up to 8 bytes, written as { 0x2d, 0x08 }. */
struct SbBytes {
    static constexpr uint8_t MAX = 8;
    uint8_t len = 0;
    uint8_t data[MAX] = {};
    constexpr SbBytes() {}
    constexpr SbBytes(std::initializer_list<uint8_t> v) : len((uint8_t)v.size()) {
        uint8_t i = 0;
        for (uint8_t b : v) if (i < MAX) data[i++] = b;
    }
};

/* value = (raw >> shift, lowest `bits` bits) * scale + offset */
struct SbField {
    uint8_t first = 0; /* position in the answer */
    uint8_t bytes = 0; /* 1 to 4, 0 = no such field */
    bool little_endian = false;
    uint8_t shift = 0;
    uint8_t bits = 0; /* 0 = all that remain after the shift */
    bool is_signed = false;
    float scale = 1;
    float offset = 0;
};

struct SbBusSensor {
    const char *name = "", *kind = "", *unit = "";
    /* Either an I2C bus and address ... */
    TwoWire *wire = nullptr;
    uint8_t address = 0;
    /* ... or an SPI bus with chip select pin, clock and mode. */
    arduino::ZephyrSPI *spi = nullptr;
    uint8_t select_pin = 0;
    uint32_t spi_hz = 0;
    uint8_t spi_mode = 0;

    float max_rate_hz = 0;
    /* Reads an identification register and compares the last byte of the
     * answer. Always use it with SPI if the sensor has one: Arduino's core does
     * not report SPI errors, and a missing sensor cannot be told otherwise. */
    SbBytes check = {};
    uint8_t check_value = 0;
    /* Written one after the other when the sensor is switched on. */
    SbBytes setup[4] = {};
    /* I2C: the register to read from. SPI: every byte to send, as many as the
     * answer has. */
    SbBytes request = {};
    uint8_t length = 0; /* I2C only: bytes to read, up to 32 */
    float range_min = NAN, range_max = NAN, resolution = NAN;
    SbField fields[SB_MAX_CHANNELS] = {};
};

constexpr uint8_t sb_answer_length(const SbBusSensor &s) { return s.spi ? s.request.len : s.length; }

constexpr uint8_t sb_field_count(const SbBusSensor &s) {
    uint8_t n = 0;
    while (n < SB_MAX_CHANNELS && s.fields[n].bytes) n++;
    return n;
}

constexpr bool sb_fits(const char *text, size_t max) {
    size_t n = 0;
    while (text[n]) n++;
    return n <= max;
}

/* Evaluated by the compiler, so that a mistake cannot reach the board. */
constexpr bool sb_valid(const SbBusSensor &s) {
    if (!s.name[0] || !sb_fits(s.name, 24) || !sb_fits(s.kind, 20) || !sb_fits(s.unit, 12)) return false;
    if (!s.wire == !s.spi || !(s.max_rate_hz > 0) || !sb_field_count(s)) return false;
    if (s.wire && (s.address < 0x08 || s.address > 0x77 || s.length < 1 || s.length > 32)) return false;
    /* The core would silently use this clock instead of a lower one. */
    if (s.spi && (s.spi_hz < SPI_MIN_CLOCK_FREQUENCY || s.spi_mode > 3)) return false;
    if (!s.request.len || s.request.len > SbBytes::MAX || s.check.len > SbBytes::MAX) return false;
    for (const SbBytes &b : s.setup) if (b.len > SbBytes::MAX) return false;
    for (uint8_t i = 0; i < sb_field_count(s); i++) {
        const SbField &f = s.fields[i];
        if (f.bytes > 4 || f.first + f.bytes > sb_answer_length(s) || f.shift + (f.bits ? f.bits : 1) > f.bytes * 8) return false;
    }
    return true;
}

template <size_t N> constexpr bool sb_all_valid(const SbBusSensor (&s)[N]) {
    for (const SbBusSensor &x : s) if (!sb_valid(x)) return false;
    return true;
}

inline float sb_decode(const SbField &f, const uint8_t *answer) {
    uint32_t raw = 0;
    for (uint8_t i = 0; i < f.bytes; i++) raw = raw << 8 | answer[f.first + (f.little_endian ? f.bytes - 1 - i : i)];
    uint8_t unused = 32 - (f.bits ? f.bits : f.bytes * 8 - f.shift);
    raw = raw >> f.shift << unused;
    return (f.is_signed ? (float)((int32_t)raw >> unused) : (float)(raw >> unused)) * f.scale + f.offset;
}

inline bool sb_i2c(const SbBusSensor &s, const SbBytes &send, uint8_t *answer, uint8_t length) {
    s.wire->beginTransmission(s.address);
    s.wire->write(send.data, send.len);
    if (s.wire->endTransmission() != 0) return false;
    if (!length) return true;
    if (s.wire->requestFrom(s.address, (size_t)length) != length) return false;
    for (uint8_t i = 0; i < length; i++) answer[i] = (uint8_t)s.wire->read();
    return true;
}

inline void sb_spi(const SbBusSensor &s, const SbBytes &send, uint8_t *answer) {
    static const arduino::SPIMode MODES[] = { arduino::SPI_MODE0, arduino::SPI_MODE1, arduino::SPI_MODE2, arduino::SPI_MODE3 };
    memcpy(answer, send.data, send.len);
    s.spi->beginTransaction(SPISettings(s.spi_hz, MSBFIRST, MODES[s.spi_mode]));
    digitalWrite(s.select_pin, LOW);
    s.spi->transfer(answer, send.len);
    digitalWrite(s.select_pin, HIGH);
    s.spi->endTransaction();
}

/* Once in setup(). Every chip is deselected before the first one is used. */
inline void sb_bus_begin(const SbBusSensor *s, size_t n) {
    for (size_t i = 0; i < n; i++)
        if (s[i].spi) {
            pinMode(s[i].select_pin, OUTPUT);
            digitalWrite(s[i].select_pin, HIGH);
        }
    for (size_t i = 0; i < n; i++) {
        if (s[i].spi) s[i].spi->begin();
        else s[i].wire->begin();
    }
}

/* Identify the sensor and switch it on. */
inline bool sb_bus_start(const SbBusSensor &s) {
    uint8_t answer[32];
    if (s.check.len) {
        uint8_t got;
        if (s.spi) {
            sb_spi(s, s.check, answer);
            got = answer[s.check.len - 1];
        } else {
            if (!sb_i2c(s, s.check, answer, 1)) return false;
            got = answer[0];
        }
        if (got != s.check_value) return false;
    }
    for (const SbBytes &b : s.setup) {
        if (!b.len) continue;
        if (s.spi) sb_spi(s, b, answer);
        else if (!sb_i2c(s, b, nullptr, 0)) return false;
    }
    return true;
}

inline bool sb_bus_read(const SbBusSensor &s, sb_value *v) {
    uint8_t answer[32];
    if (s.spi) sb_spi(s, s.request, answer);
    else if (!sb_i2c(s, s.request, answer, s.length)) return false;
    for (uint8_t i = 0; i < sb_field_count(s); i++) v[i].f32 = sb_decode(s.fields[i], answer);
    return true;
}
