# SensBridge

Android phone <-> Raspberry Pi / Arduino UNO Q: sensors both ways, camera, and
recording. Overview: `docs/ARCHITECTURE.md`. State of work: `docs/IMPLEMENTATION_STATUS.md`.

## Commands

| Task | Command |
|---|---|
| All host tests | `cargo test --workspace` |
| Lints (must be clean) | `cargo clippy --workspace --all-targets` |
| Boards, ARM binaries / tests under QEMU | `scripts/build-edge.sh` / `scripts/build-edge.sh test` |
| Firmware on the PC / real build | `scripts/build-mcu.sh check` / `build` |
| Android | `scripts/build-android.sh` |
| Load measurement | `cargo run --release -p sb-perf -- 20` |

## Rules

- **Never call something verified on hardware unless it ran on that hardware.**
  Name the level: host, emulated CPU, emulator, physical.
- Never invent sensor values, pin mappings, hardware interfaces or test results.
  Generated data is marked `simulated`. Unknown values stay absent.
- Recording is off by default. It must not change streaming or acquisition, and
  whatever it loses must be counted.
- No unbounded queues. No own cryptography. No keys, codes or payloads in logs.
- Paired boards may never switch on phone sensors, the camera or recording.
- A change of any wire or disk layout needs a new version, new vectors
  (`SB_WRITE_VECTORS=1 cargo test -p sb-protocol`) and updated docs. `Control`
  variants are only appended.
- Do not silence compiler or lint messages to get a green build.
- Keep docs equal to the code. Decisions go to `docs/ADR`.

## Style

`rustfmt` is not applied to this code (long lines are intended); follow the
surrounding style. Comments say why, not what.
