# 10. Generic drivers configured by file

Status: accepted

**Context.** Wiring differs for every user and must not be guessed.

**Decision.** I2C, SPI, UART and GPIO drivers take addresses, registers and scaling from the configuration; anything complex goes through the sensor bridge.

**Alternatives.** A driver per chip: endless, and untestable without the parts.

**Consequences.** The user needs the data sheet.
