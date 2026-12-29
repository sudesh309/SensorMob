# 11. Text frames through arduino-router

Status: accepted

**Context.** On the UNO Q the router owns the serial line to the microcontroller.

**Decision.** Base64 frames in one string argument, with our own checksum, numbering and acknowledgements.

**Alternatives.** Opening the serial port directly fights the router. Binary arguments: support could not be confirmed.

**Consequences.** A third more bytes on a line of 115200 baud. Readings are
therefore sent in groups as large as the load requires. Measured limits are in
the [firmware guide](../STM32_FIRMWARE_GUIDE.md).
