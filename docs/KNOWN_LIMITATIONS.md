# Known limitations

## Not verified

- Nothing has run on a physical phone, Raspberry Pi or UNO Q. The procedures
  are in `tests/hardware`.
- Not executed anywhere yet: Bluetooth on the phone, location, sensor batching,
  GPIO lines and SPI on Linux, I2C and SPI on the microcontroller itself.
- 1080p30 is a target. The emulator test used a small picture.
- Delays, battery use and heat of a phone are unknown.

## By design

- Video is sent only over Wi-Fi, only from the phone, and only as H.264. There
  is no MJPEG fallback, and boards cannot send video.
- Switching between Wi-Fi and Bluetooth opens a new session. That causes a
  short gap, which is counted.
- Phones do not connect to each other, nor do boards.
- Recordings and exports are not encrypted; checksums do not prove origin.
- A board's key lies unencrypted on its storage.

## App

- English only.
- The picture keeps the orientation that the phone had when the camera started.
- Recording goes on in the background with a notification. Some manufacturers
  stop such apps anyway; exclude SensBridge from battery optimization then.
- Without a signing key from the owner, a new release cannot be installed over
  an old one ([BUILD_GUIDE.md](BUILD_GUIDE.md)).

## UNO Q

- The serial line to the microcontroller carries about 600 readings per second
  in total, or about 850 if losses are acceptable (measured on a PC with a
  slowed-down line). Losses are reported.
- Sampling is timed in software. Readings of one input can be up to 5 ms apart
  from the ideal moment at 200 Hz, more if a bus blocks. Each has its real time.
- With many readings per second they arrive in groups, up to a quarter of a
  second later.
- An SPI chip without an identification register cannot be noticed as missing.

## Maintenance

- Four dependencies are reported as unmaintained, without a known vulnerability.
- The automatic tests on GitHub cover neither the Android emulator nor hardware.
- No licence has been chosen, so others have no right to use the code yet.
