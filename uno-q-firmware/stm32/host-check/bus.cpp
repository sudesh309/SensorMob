/* Runs the unmodified sketch with bus_config.h and two fake chips: values,
 * switching on, unplugging, exchanging and a wrong chip. SIMULATED. */
#include "sensbridge_mcu.ino" /* as assembled by scripts/build-mcu.sh */
#include "frames.h"

BridgeClass Bridge;
SerialPort Serial1;
TwoWire Wire;
arduino::ZephyrSPI SPI;
static uint64_t clock_us = 1000000;
static std::vector<std::string> sent;
uint32_t micros() { return (uint32_t)clock_us; }
uint32_t millis() { return (uint32_t)(clock_us / 1000); }
int analogRead(int) { return 1; }
int digitalRead(int) { return LOW; }
void pinMode(int, int) {}
void delay(uint32_t) {}
size_t SerialPort::write(const uint8_t *, size_t n) { return n; }
void BridgeClass::notify(const char *, String t) { sent.push_back(t.c_str()); }

/* I2C chip: answers only when its setup was written. */
static struct { bool plugged, refuses; uint8_t id, control, block, reg; unsigned tries; std::vector<uint8_t> in, out; } chip;
void TwoWire::beginTransmission(uint8_t address) { assert(address == 0x19); chip.in.clear(); chip.tries++; }
size_t TwoWire::write(const uint8_t *d, size_t n) { chip.in.assign(d, d + n); return n; }
uint8_t TwoWire::endTransmission() {
    if (!chip.plugged || chip.refuses) return 1;
    chip.reg = chip.in[0];
    if (chip.in.size() == 2) (chip.reg == 0x20 ? chip.control : chip.block) = chip.in[1];
    return 0;
}
size_t TwoWire::requestFrom(uint8_t, size_t n) {
    if (!chip.plugged) return 0;
    if (chip.reg == 0x0f) chip.out = { chip.id };
    else if (chip.control == 0x57 && chip.block == 0x08) chip.out = { 0x02, 0x00, 0xfe, 0xff, 0x20, 0x80 }; /* 2, -2, 0x802 */
    else chip.out.assign(n, 0);
    return chip.out.size() < n ? chip.out.size() : n;
}
int TwoWire::read() { int c = chip.out.front(); chip.out.erase(chip.out.begin()); return c; }

static struct { bool plugged; int select = -1; } adc;
void digitalWrite(int pin, int level) { assert(pin == 10); adc.select = level; }
void arduino::ZephyrSPI::transfer(void *data, size_t n) {
    assert(adc.select == LOW);
    uint8_t *d = (uint8_t *)data;
    if (!adc.plugged) return; /* the real core leaves the sent bytes there on an error */
    if (n == 2 && d[0] == 0x8f) d[1] = 0x44;
    else { d[0] = 0xff; d[1] = 0xfd; d[2] = 0x2c; } /* 300 in the lowest 10 bits */
}

struct Seen { unsigned samples = 0, dropped = 0; std::vector<uint8_t> faults; std::vector<float> last; };
static Seen seen[8];
static void run_ms(int ms) {
    while (ms--) {
        clock_us += 1000;
        loop();
        std::vector<std::string> now;
        now.swap(sent);
        for (auto &t : now) {
            auto f = decode(t);
            std::vector<uint8_t> p(f.begin() + 6, f.end() - 4);
            if (f[1] == 1) to_mcu(0x40, { p.begin(), p.begin() + 8 });
            if (f[1] == 2) to_mcu(0x80, { f[2], f[3] });
            if (f[1] == 5) seen[p[0]].faults.push_back(p[1]);
            if (f[1] == 3) {
                Seen &s = seen[p[0]];
                s.samples += p[3];
                s.last.resize(p[2]);
                memcpy(s.last.data(), p.data() + 20, 4 * p[2]);
            }
        }
        if (clock_us / 1000 % 500 == 0) to_mcu(0x42, std::vector<uint8_t>(8, 0)); /* keeps the link alive */
    }
}

int main() {
    const std::vector<uint8_t> broken = { SB_ERR_HARDWARE }, repaired = { SB_ERR_HARDWARE, SB_OK };
    chip.plugged = adc.plugged = true;
    chip.id = 0x33;
    setup();
    assert(adc.select == HIGH && COUNT == 4);
    run_ms(200);
    assert(chip.tries == 0); /* nothing is touched before it is asked for */
    to_mcu(0x41, { 3, 0xa0, 0x86, 0x01, 0x00 }); /* 100 Hz */
    to_mcu(0x41, { 4, 0xa0, 0x86, 0x01, 0x00 });
    run_ms(1000);
    assert(seen[3].samples >= 98 && seen[4].samples >= 98 && seen[3].faults.empty() && seen[4].faults.empty());
    assert((seen[3].last == std::vector<float>{ 1.0f, -1.0f, -2045.0f })); /* 0x802 is negative in 12 bits: -2046 + 1 */
    assert(seen[4].last.size() == 1 && fabsf(seen[4].last[0] - 3.0f) < 1e-6f);

    chip.plugged = false;
    run_ms(100);
    unsigned samples = seen[3].samples, tries = chip.tries, others = seen[4].samples;
    run_ms(3000);
    assert(seen[3].samples == samples && seen[3].faults == broken);
    assert(chip.tries - tries <= 4 && seen[4].samples - others >= 290);

    chip.control = chip.block = 0; /* a new chip that needs its setup */
    chip.plugged = true;
    run_ms(1500);
    assert(seen[3].faults == repaired && seen[3].samples > samples + 20 && seen[3].last[0] == 1.0f);

    /* The register was not accepted, but reading still delivers something. */
    chip.refuses = true;
    run_ms(100);
    samples = seen[3].samples;
    run_ms(500);
    assert(seen[3].samples == samples && seen[3].faults.size() == 3);
    chip.refuses = false;
    run_ms(1500);
    assert(seen[3].samples > samples && seen[3].faults.size() == 4);

    /* Exchanged while switched off, for a chip that is not the right one. */
    to_mcu(0x41, { 3, 0, 0, 0, 0 });
    run_ms(100);
    chip.id = 0x44;
    samples = seen[3].samples;
    to_mcu(0x41, { 3, 0xa0, 0x86, 0x01, 0x00 });
    run_ms(500);
    assert(seen[3].samples == samples && seen[3].faults.size() == 5);

    /* SPI cannot report errors; the identification finds a missing chip. */
    to_mcu(0x41, { 4, 0, 0, 0, 0 });
    run_ms(100);
    adc.plugged = false;
    samples = seen[4].samples;
    to_mcu(0x41, { 4, 0xa0, 0x86, 0x01, 0x00 });
    run_ms(500);
    assert(seen[4].samples == samples && seen[4].faults == broken);
    puts("bus sensors: values, unplugging, exchange and wrong chips handled");
    return 0;
}
