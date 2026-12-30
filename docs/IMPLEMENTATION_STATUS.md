# State of work

Updated 2026-12-30. For whoever continues, person or tool.

| Phase | State |
|---|---|
| 0 Feasibility and environment | done: [environment](../reports/ENVIRONMENT.md), [architecture](ARCHITECTURE.md), [requirements](REQUIREMENTS.md), [risks](RISKS.md) |
| 1 Contracts | done, protocol version 2 (sound) with test vectors |
| 2 Rust core | done |
| 3 Android app | done, with a design for all pages ([ADR 16](ADR/0016-one-design-from-few-parts.md)); tested in an emulator, not on a phone |
| 4 Raspberry Pi service | done; not run on a Pi |
| 5 UNO Q | done; not run on a board |
| 6 Integration | done on one PC and in the emulator; **open on hardware** |
| 7 Hardening | hostile input, limits, 30-minute load done; long runs on devices open |
| 8 Documentation and release | documents and automatic releases done; signing key and hardware results open |

Results: [TEST_REPORT.md](../reports/TEST_REPORT.md). GitHub repeats the host, ARM,
firmware and app tests for every pull request ([BUILD_GUIDE.md](BUILD_GUIDE.md)).

## Blockers

1. No phone, Raspberry Pi or UNO Q was available.
2. The owner has to create the signing key for the app and store it as a GitHub
   secret ([BUILD_GUIDE.md](BUILD_GUIDE.md)). Until then releases have a throwaway key.

## Next task

Carry out `tests/hardware/ANDROID.md`, steps 1 to 8 and 15 to 18, with a phone and a
Raspberry Pi or PC running `sensbridge-pi`. Then `RASPBERRY_PI.md` and
`UNO_Q.md`. Put the results into `reports/`.

## Ideas for later

- Emulator tests on GitHub, first of all `ScreensTest` with Google's accessibility checks
- Microphones of the boards (ALSA), compressed sound, a level meter on the boards
- Other languages in the app
- Video from the boards
- Moving Bluetooth on the boards to zbus 6
