# Risks

| Risk | Likelihood | Effect | Measure |
|---|---|---|---|
| Real hardware behaves differently from emulation | high | faults only seen on site | procedures in `tests/hardware`, faults and losses are shown |
| Manufacturers stop background apps | high | gaps while recording | foreground service, note in the troubleshooting guide |
| 1080p30 heats the phone or exceeds the Wi-Fi | medium | lower picture rate | bitrate adapts; size and rate can be chosen |
| Phones differ in microphones and how they combine and process them | high | fewer microphones than built in, other sound than expected | everything Android reports is shown; routing and silencing are checked while recording |
| Phones differ in camera and encoder | medium | camera does not start on some models | only announced sizes and rates are offered; errors are shown |
| Arduino changes core, library or router | medium | link to the microcontroller fails | versions are recorded; `build-mcu.sh router` tests against the real software |
| Bluetooth on phone and board does not fit together | medium | no fallback without Wi-Fi | to be tested on hardware first |
| Board stolen | low | its key can be copied | unpair it; documented |
| Unmaintained dependency gets a vulnerability | low | update needed | `cargo audit` in the release checklist |
| Wrong wiring of analog inputs | low | damaged chip | warnings in configuration and guide |
