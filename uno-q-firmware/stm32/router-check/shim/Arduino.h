/* Arduino's own API code (String, Stream, ...) without its Zephyr drivers. */
#pragma once
#include <stdlib.h> /* before Arduino redeclares atexit() */
#include <api/ArduinoAPI.h>
#include <api/HardwareSerial.h>
#include <zephyr/kernel.h>
using namespace arduino;
enum { A0 = 100, A1, A2, A3, A4, A5 };

/* A serial port that is a pseudo terminal, with the driver's 1024-byte
 * buffer and the speed of the real line. */
class PtySerial : public HardwareSerial {
public:
    void begin(unsigned long baud) override;
    void begin(unsigned long baud, uint16_t) override { begin(baud); }
    void end() override {}
    int available() override;
    int peek() override;
    int read() override;
    void flush() override {}
    size_t write(uint8_t c) override { return write(&c, 1); }
    size_t write(const uint8_t *data, size_t size) override;
    using Print::write;
    operator bool() override { return true; }
};
extern PtySerial Serial1;
