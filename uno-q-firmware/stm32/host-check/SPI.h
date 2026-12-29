/* Stand-in for the core's SPI library; see Arduino_RouterBridge.h here. */
#pragma once
#include <Arduino_RouterBridge.h>

#define SPI_MIN_CLOCK_FREQUENCY 1000000
namespace arduino {
enum SPIMode { SPI_MODE0, SPI_MODE1, SPI_MODE2, SPI_MODE3 };
struct SPISettings {
    SPISettings(uint32_t, int, SPIMode) {}
};
struct ZephyrSPI {
    void begin() {}
    void beginTransaction(SPISettings) {}
    void endTransaction() {}
    void transfer(void *data, size_t size);
};
}
using arduino::SPISettings;
extern arduino::ZephyrSPI SPI;
