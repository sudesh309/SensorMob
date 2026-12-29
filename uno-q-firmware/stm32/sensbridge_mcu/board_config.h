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

/* Upper sampling limit. Sampling is timed in loop(), not by a hardware timer. */
#define SB_MAX_RATE_HZ 200

/* Adds a generated sawtooth, reported as simulated. For bring-up only. */
/* #define SB_SIMULATED_SENSOR 1 */
