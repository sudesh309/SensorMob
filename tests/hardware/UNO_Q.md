# Arduino UNO Q

| # | Step | Expected |
|---|---|---|
| 1 | `ls -l /var/run/arduino-router.sock` | exists; note owner and group |
| 2 | `scripts/build-mcu.sh build` | builds; note core and library versions |
| 3 | Upload, start `sensbridge-unoq` | `mcu_link_up` true within 5 s |
| 4 | Log at debug level | no rejected frames; frames of 216 characters pass |
| 5 | A0 to ground, then to a permitted known voltage | counts follow; calibrate |
| 6 | Digital pin to ground | value changes |
| 6a | I2C sensor with `check`; unplug, plug in again | values plausible; fault, then recovery within 2 s |
| 6b | SPI sensor with `check`; start without it | fault, no values |
| 7 | One, then all sensors at 200 Hz for 10 min | note `samples_dropped`, CPU load, real rate |
| 8 | Reset the microcontroller | link back within 5 s, clock relation renewed |
| 9 | Restart the service, then the router | link back each time; note whether the microcontroller was reset with the router |
| 10 | Record together with the phone | both clocks in the manifest |
