/* What the microcontroller should offer. Edit for your wiring.
 *
 * The defaults use only standard Arduino pin names and functions. NOT yet
 * verified on a physical UNO Q: see docs/STM32_FIRMWARE_GUIDE.md. */
#pragma once

/* Analog inputs. Voltages above the board's analog limit damage the chip;
 * check the UNO Q datasheet before connecting anything. */
#define SB_ANALOG_PINS { A0, A1, A2, A3 }

/* Readings are raw converter counts unless you calibrate: measure a known
 * voltage, divide it by the count shown, and enter the result, e.g.
 *   #define SB_ADC_VOLTS_PER_COUNT 0.00322f */

/* Digital inputs, read with the internal pull-up enabled. */
#define SB_DIGITAL_PINS { 2, 3 }

/* I2C and SPI sensors, described with the values from their data sheets. All
 * settings are explained in bus_sensors.h. Which pins belong to Wire, Wire1 and
 * SPI is in Arduino's documentation of the board. Two examples:
 *
 * #define SB_BUS_SENSORS { \
 *   { .name = "Room temperature", .kind = "temperature", .unit = "degC", \
 *     .wire = &Wire, .address = 0x48, .max_rate_hz = 4, \
 *     .request = { 0x00 }, .length = 2, \
 *     .fields = { { .bytes = 2, .shift = 4, .is_signed = true, .scale = 0.0625f } } }, \
 *   { .name = "Potentiometer", .kind = "voltage", .unit = "V", \
 *     .spi = &SPI, .select_pin = 10, .spi_hz = 1000000, .max_rate_hz = 200, \
 *     .request = { 0x01, 0x80, 0x00 }, \
 *     .fields = { { .bytes = 3, .bits = 10, .scale = 3.3f / 1024 } } } }
 *
 * They fit a TMP102 and channel 0 of an MCP3008 with a 3.3 V reference. */

/* Upper sampling limit. Sampling is timed in loop(), not by a hardware timer. */
#define SB_MAX_RATE_HZ 200

/* Adds a generated sawtooth, reported as simulated. For bring-up only. */
/* #define SB_SIMULATED_SENSOR 1 */
