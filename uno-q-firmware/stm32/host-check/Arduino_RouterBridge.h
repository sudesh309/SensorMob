/* Stand-in for the Arduino core and RouterBridge, only to compile and run the
 * sketch on a PC. It encodes our reading of the public library documentation
 * and proves nothing about the real libraries or the board. */
#pragma once
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <string>

enum { A0 = 100, A1, A2, A3, A4, A5 };
enum { LOW, HIGH };
enum { INPUT, OUTPUT, INPUT_PULLUP };
enum { MSBFIRST = 1 };
uint32_t micros();
uint32_t millis();
int analogRead(int pin);
int digitalRead(int pin);
void digitalWrite(int pin, int level);
void pinMode(int pin, int mode);
void delay(uint32_t ms);
struct SerialPort {
    size_t write(const uint8_t *data, size_t size);
};
extern SerialPort Serial1;

class String {
    std::string s;
public:
    String(const char *t = "") : s(t) {}
    const char *c_str() const { return s.c_str(); }
    unsigned length() const { return (unsigned)s.size(); }
};

struct BridgeClass {
    void (*down)(String) = nullptr;
    void begin(unsigned long = 115200) {}
    bool provide_safe(const char *, void (*f)(String)) { down = f; return true; }
    void notify(const char *method, String text);
};
extern BridgeClass Bridge;
