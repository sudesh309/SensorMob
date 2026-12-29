/* SensBridge firmware for the STM32 microcontroller of the Arduino UNO Q.
 *
 * Reads the inputs chosen in board_config.h and exchanges frames with the
 * sensbridge-unoq service on the Linux side through Arduino's RouterBridge
 * library. Protocol code: sb_bridge.c (added by scripts/build-mcu.sh).
 *
 * Everything runs in loop(): provide_safe() delivers incoming frames there
 * too, so no locking is needed. */

#include <Arduino_RouterBridge.h>
#include <math.h>

#include "board_config.h"
#include "sb_bridge.h"

static const int ANALOG_PINS[] = SB_ANALOG_PINS;
static const int DIGITAL_PINS[] = SB_DIGITAL_PINS;
static const size_t ANALOG_COUNT = sizeof ANALOG_PINS / sizeof ANALOG_PINS[0];
static const size_t DIGITAL_COUNT = sizeof DIGITAL_PINS / sizeof DIGITAL_PINS[0];
#ifdef SB_SIMULATED_SENSOR
static const size_t SIM_COUNT = 1;
#else
static const size_t SIM_COUNT = 0;
#endif
static const size_t COUNT = ANALOG_COUNT + DIGITAL_COUNT + SIM_COUNT;
static_assert(COUNT <= SB_MAX_SENSORS, "too many inputs for SB_MAX_SENSORS");

struct Input {
    sb_sensor info;
    char name[16];
    uint64_t period_us; /* 0 = off */
    uint64_t due_us;
};

/* The router's serial connection, as in Arduino's library. */
#ifndef ARDUINO_ROUTER_SERIAL
#define ARDUINO_ROUTER_SERIAL Serial1
#endif
static const uint32_t LINE_BYTES_PER_S = 115200 / 10;

static Input inputs[COUNT];
static sb_bridge bridge;

/* micros() wraps after 71 minutes; loop() runs far more often than that. */
static uint64_t now_us(void *) {
    static uint32_t last = 0;
    static uint64_t high = 0;
    uint32_t t = micros();
    if (t < last) high += 0x100000000ull;
    last = t;
    return high | t;
}

static bool send_text(void *, const char *text) {
    Bridge.notify("sb_up", String(text));
    return true;
}

static uint8_t configure(void *, uint8_t id, uint32_t rate_mhz) {
    if (rate_mhz > SB_MAX_RATE_HZ * 1000ul) return SB_ERR_RATE;
    Input &in = inputs[id - 1];
    in.period_us = rate_mhz ? 1000000000ull / rate_mhz : 0;
    in.due_us = now_us(nullptr);
    return SB_OK;
}

static void on_text(String text) { sb_receive(&bridge, text.c_str(), text.length()); }

/* The router forgets that sb_down is ours when it restarts or reopens the serial
 * port. The library would wait forever for the answer if it got lost, so this
 * sends the request itself: [0, 0xffffffff, "$/register", ["sb_down"]]. The
 * library ignores the answer to a number it did not use. */
static void register_again() {
    static const uint8_t request[] = "\x94\x00\xce\xff\xff\xff\xff\xaa$/register\x91\xa7sb_down";
    ARDUINO_ROUTER_SERIAL.write(request, sizeof request - 1);
}

static void add(size_t i, const char *prefix, int number, const char *kind, const char *unit, uint8_t method, uint8_t dtype) {
    Input &in = inputs[i];
    snprintf(in.name, sizeof in.name, "%s%d", prefix, number);
    in.info = { (uint8_t)(i + 1), in.name, kind, unit, method, dtype, 1, NAN, NAN, NAN, SB_MAX_RATE_HZ * 1000ul };
    sb_add_sensor(&bridge, &in.info);
}

/* False if the hardware failed: then there is no value to report. */
static bool read_input(size_t i, sb_value &v) {
    if (i < ANALOG_COUNT) {
        int count = analogRead(ANALOG_PINS[i]);
        if (count < 0) return false; /* the core returns its error codes here */
#ifdef SB_ADC_VOLTS_PER_COUNT
        v.f32 = count * (SB_ADC_VOLTS_PER_COUNT);
#else
        v.i32 = count;
#endif
    } else if (i < ANALOG_COUNT + DIGITAL_COUNT) {
        v.i32 = digitalRead(DIGITAL_PINS[i - ANALOG_COUNT]) == HIGH;
    } else {
        v.i32 = (int32_t)(millis() % 1000);
    }
    return true;
}

void setup() {
    const sb_platform os = { nullptr, send_text, now_us, configure, LINE_BYTES_PER_S };
    sb_init(&bridge, &os);
    for (size_t i = 0; i < ANALOG_COUNT; i++) {
#ifdef SB_ADC_VOLTS_PER_COUNT
        add(i, "Analog A", (int)i, "voltage", "V", SB_ADC, SB_F32);
#else
        add(i, "Analog A", (int)i, "analog_input", "count", SB_ADC, SB_I32);
#endif
    }
    for (size_t i = 0; i < DIGITAL_COUNT; i++) {
        pinMode(DIGITAL_PINS[i], INPUT_PULLUP);
        add(ANALOG_COUNT + i, "Digital D", DIGITAL_PINS[i], "digital_input", "", SB_GPIO, SB_I32);
    }
    if (SIM_COUNT) add(COUNT - 1, "Sim sawtooth ", 0, "analog_input", "", SB_SIMULATED, SB_I32);

    Bridge.begin();
    while (!Bridge.provide_safe("sb_down", on_text)) delay(1000);
}

void loop() {
    for (size_t i = 0; i < COUNT; i++) {
        Input &in = inputs[i];
        uint64_t t = now_us(nullptr);
        if (!in.period_us || t < in.due_us) continue;
        in.due_us += in.period_us;
        if (in.due_us <= t) { /* too late for some readings: go on with the next */
            uint32_t late = (uint32_t)((t - in.due_us) / in.period_us + 1);
            in.due_us += late * in.period_us;
            sb_skip(&bridge, late);
        }
        sb_value v;
        bool ok = read_input(i, v);
        sb_report_fault(&bridge, in.info.id, ok ? SB_OK : SB_ERR_HARDWARE); /* sends changes only */
        if (ok) sb_publish(&bridge, in.info.id, t, &v);
    }
    sb_poll(&bridge);

    static uint32_t registered_ms = millis();
    if (sb_is_linked(&bridge)) registered_ms = millis();
    else if (millis() - registered_ms >= 2000) {
        registered_ms = millis();
        register_again();
    }
}
