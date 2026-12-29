/* Stand-in for the core's Wire library; see Arduino_RouterBridge.h here. */
#pragma once
#include <Arduino_RouterBridge.h>

struct TwoWire {
    void begin() {}
    void beginTransmission(uint8_t address);
    size_t write(const uint8_t *data, size_t size);
    uint8_t endTransmission();
    size_t requestFrom(uint8_t address, size_t size);
    int read();
};
extern TwoWire Wire;
