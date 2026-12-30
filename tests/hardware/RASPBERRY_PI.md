# Raspberry Pi

| # | Step | Expected |
|---|---|---|
| 1 | Install as in docs/RASPBERRY_PI_GUIDE.md | service active, `check` valid |
| 2 | `sensors` without configuration | CPU temperature plausible against `vcgencmd measure_temp` |
| 3 | GPIO input, connect to ground by hand | value changes, times plausible |
| 4 | I2C sensor | value agrees with a reference instrument |
| 5 | Unplug it for 30 s, plug in again | Faulted, then Active without a restart |
| 6 | SPI ADC with known voltage | value within the ADC's tolerance |
| 7 | `sb-phone-sim` from a PC: find, pair, watch | samples arrive, `missing` 0 on a quiet network |
| 8 | Record 10 min, pull the power, boot, `verify` | session `recovered`, at most about 3 s missing |
| 9 | Fill the card to the reserve while recording | ends as `stopped_storage_low`, verifies intact |
| 10 | Bluetooth classic, then low energy, with the app | pairing and sensors work, video is refused |
| 11 | 24 h with all sensors | memory stable, no restarts |
| 12 | During step 7, `ffplay unix:/run/sensbridge/sound-....sock` | two clean tones, no clicks |
| 13 | `systemd-analyze security sensbridge`, journal | no denied device access |
