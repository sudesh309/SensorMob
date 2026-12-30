# Test and validation report

2026-12-30, version 0.1.0. **No test ran on a physical phone, Raspberry Pi or
UNO Q.** All readings were generated or came from the emulator.

## Results

| Level | What | Result |
|---|---|---|
| Host | `cargo test --workspace` | 147 passed |
| Host | Kotlin bindings on the JVM with a real daemon | 3 passed |
| Host | App tests (Robolectric) with the real core and a real daemon | 29 passed |
| Host | among them: every page light, dark, sideways, with the largest text and on Android 9; names and touch areas of everything that can be tapped; contrast of the 18 pairs of text and background colour in each theme | passed |
| Host | generated tones from `sb-phone-sim` through the daemon to its sound socket | 440 and 880 Hz, each on its channel, no jump in the signal |
| Host | version before sound against this one, both ways round | sensors work; the older side gets no sound and the reason is shown |
| Host | Sketch with an imitated Arduino core, I2C and SPI chips | passed |
| Host | Sketch with Arduino's real library and router, and our service | 2 passed |
| ARM code under QEMU | core, protocol, recorder, drivers | 131 passed |
| Android 14 emulator | Keystore, sensor, camera to MP4, daemon both ways | 4 passed |
| Android 14 emulator | its microphone at 8 and 48 kHz: recorded, checked, exported; microphones blocked in Android | 2 passed |
| Android 14 emulator | by hand: switch a microphone on, answer Android's questions, send the app to the background | records 16 kHz stereo, not silenced, also in the background |
| Android 14 emulator | release build with code shrinking: start, sensor page, switch a sensor on | works |
| Android 14 emulator | new design: Google's accessibility checks on 12 pages, light and dark, with real drawing | 24 of 24 without error or remark, after three corrections |
| Android 14 emulator | new design, release build, by hand: start, camera on and off, a question, launcher icon | works |
| Android 14 emulator | published APK (build 7): install, start, pair with a real daemon by code, connect | works |
| Android 14 emulator | update signed with the same key | pairing and identity kept, reconnects by itself |
| Android 14 emulator | update with another key; older version | Android refuses both |
| Build | firmware for the UNO Q with Arduino's tools | 88 kB flash, 40 kB RAM |
| Build | daemons for 64-bit ARM | build, start under QEMU |
| Lint | clippy; Android lint | clean; 0 errors, 9 warnings |

Android's warnings: six constants that older versions ignore, target version
36 instead of the newest, a wake lock without a time limit (held only while
recording or connected), and the permission for high sensor rates.

The tests of the daemons and of the Python and C++ clients do not run under
QEMU, because they start further programs.

## Load on one PC

`sb-perf`: a simulated phone and board on one machine, over the loopback
interface. 8 sensors with 3 values at 200 Hz in each direction, video data of
8 Mbit/s, recording on. These figures show the cost of the software, **not what
a phone or a board achieves**.

| | 30 seconds | 30 minutes |
|---|---|---|
| Readings each way | 48,000 | 2,880,000 |
| Frames | 900 | 54,000 |
| Missing or dropped | 0 | 0 |
| Recorded | 96,900 of 96,900 | 5,814,000 of 5,814,000 |
| Delay of readings, median and 99 % | 7.2 ms, 12.9 ms up; 7.8 ms, 15.2 ms down | 7.0 ms, 13.5 ms up; 7.6 ms, 15.2 ms down |
| Delay of video frames, median and 99 % | 1.8 ms, 2.2 ms | 1.7 ms, 4.3 ms |
| Processor, both nodes | 8.4 % of one core | 7.3 % of one core |

Up to 10 ms of the delay is intended: readings wait to be sent together. The
delay in the long run covers the first 2,000,000 readings each way. Memory
stayed constant once the tool's own list of delays was full.

## Serial line of the UNO Q

Measured on a PC with the line slowed down to 115200 baud, 6 inputs:

| Asked for, each | Readings per second | Share |
|---|---|---|
| 25 Hz | 149 | 99 % |
| 50 Hz | 301 | 100 % |
| 100 Hz | 599 | 100 % |
| 200 Hz | 838 | 70 %, the rest reported as lost |

## Defects found by these tests and corrected

- A slow app delayed control messages by up to 35 s (emulator).
- `analogRead` errors would have been sent as readings (Arduino's source).
- After a restart of the router, Linux could not reach the sketch (real router).
- At 100 Hz on 6 inputs, 43 % of the readings were skipped without notice (real
  router).
- The installer did not give the service access to the router (router's source).
- Choosing another connection briefly showed the device as disconnected.
- After *Disconnect* and *Stop everything*, phone sensors that had been sent to a
  device kept running (found while adding microphones).
- Sound that Android discarded in pieces under 30 ms was not counted: 1.2 s of
  17 s (emulator). Now the length of the sound agrees with the clock: 6.366 s of
  sound in 6.368 s, a third of it reported as lost, because the emulated
  processor is much too slow for 48 kHz.
- The switch of a microphone or sensor that was only being sent to a board said
  "off" while it ran (seen in pictures of the pages).
- The first draft of the new design needed Android 10 and would have crashed on
  Android 9 (Android lint).
- In the bar of a running recording, *Stop recording* lay inside a larger area
  that opened another page (app tests).
- *Back* while pairing left the search instead of returning to the devices found
  (reading the code; now an app test).
- Border colour slightly below the contrast that Google's check asks for; a button
  on *Live* with the same name as a tab; the camera picture had sharp corners
  (emulator).
- After *Stop camera* the last picture stayed visible behind "Camera is off"
  (emulator).
- An app test failed now and then because two versions of Android in one process
  shared the Rust core. Only tests were affected.
- A status that was already outdated could replace a newer one for up to a second
  (emulator).

## Not explained

Once, the daemon gave an app test no pairing code. 522 further starts, 115 of them
under full load, did not repeat it. The test now waits until the daemon reports that
it listens, and prints the daemon's messages if there is no code.

## Not tested

See [KNOWN_LIMITATIONS.md](../docs/KNOWN_LIMITATIONS.md).
