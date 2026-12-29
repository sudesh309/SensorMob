/* Runs the unmodified sketch on the PC with fake inputs and checks that it
 * introduces its sensors and obeys a rate request. SIMULATED. */
#include "Arduino_RouterBridge.h"
#include "sensbridge_mcu.ino" /* as assembled by scripts/build-mcu.sh */
#include "frames.h"

BridgeClass Bridge;
static uint64_t clock_us = 0xffffffffull - 3000000; /* crosses the 32-bit wrap */
static std::vector<std::string> sent;
uint32_t micros() { return (uint32_t)clock_us; }
uint32_t millis() { return (uint32_t)(clock_us / 1000); }
static bool broken;
int analogRead(int pin) { return broken ? -5 : pin; } /* like the core, whose errors are negative */
int digitalRead(int) { return HIGH; }
void pinMode(int, int) {}
void delay(uint32_t) {}
SerialPort Serial1;
static unsigned registrations;
size_t SerialPort::write(const uint8_t *, size_t n) { registrations++; return n; }
void BridgeClass::notify(const char *m, String t) {
    assert(!strcmp(m, "sb_up"));
    sent.push_back(t.c_str());
}

int main() {
    setup();
    unsigned sensors = 0, samples = 0, faults = 0;
    uint64_t last_t = 0;
    for (int i = 0; i < 10000; i++) { /* 10 s */
        clock_us += 1000;
        loop();
        std::vector<std::string> now;
        now.swap(sent);
        for (auto &t : now) {
            assert(t.size() + 16 <= 256);
            auto f = decode(t);
            std::vector<uint8_t> p(f.begin() + 6, f.end() - 4);
            if (f[1] == 1) to_mcu(0x40, { p.begin(), p.begin() + 8 });
            if (f[1] == 2) { sensors++; to_mcu(0x80, { f[2], f[3] }); }
            if (f[1] == 5) { assert(p[0] == 1 && p[1] == (faults ? SB_OK : SB_ERR_HARDWARE)); faults++; }
            if (f[1] == 3) {
                samples += p[3];
                uint64_t ts; memcpy(&ts, p.data() + 8, 8);
                assert(p[0] == 1 && ts > last_t);
                last_t = ts;
                int32_t v; memcpy(&v, p.data() + 20, 4);
                assert(v == A0);
            }
        }
        broken = i >= 5000 && i < 6000;
        if (i % 500 == 0) to_mcu(0x42, std::vector<uint8_t>(8, 0)); /* keeps the link alive */
        if (i == 1000) to_mcu(0x41, { 1, 0xa0, 0x86, 0x01, 0x00 }); /* sensor 1: 100 Hz */
        if (i == 8000) to_mcu(0x41, { 1, 0, 0, 0, 0 });
    }
    printf("sketch: %u sensors, %u samples in 6 s at 100 Hz, %u fault reports\n", sensors, samples, faults);
    assert(sensors == COUNT && samples >= 595 && samples <= 605 && faults == 2);
    assert(registrations == 0); /* only without a link */
    for (int i = 0; i < 10000; i++) { clock_us += 1000; loop(); } /* nobody answers */
    assert(registrations >= 2 && registrations <= 5);
    return 0;
}
