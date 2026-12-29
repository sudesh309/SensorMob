# 11. Text frames through arduino-router

Status: accepted

**Context.** On the UNO Q the router owns the serial line to the microcontroller.

**Decision.** Base64 frames in one string argument, with our own checksum, numbering and acknowledgements.

**Alternatives.** Opening the serial port directly fights the router. Binary arguments: support could not be confirmed.

**Consequences.** A third more bytes. Rates are limited; see the known limitations.
