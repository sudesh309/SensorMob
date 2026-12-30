# Android app: how it is built

For using it, see [USER_GUIDE.md](USER_GUIDE.md); for building,
[BUILD_GUIDE.md](BUILD_GUIDE.md).

| File in `android-app/app/src/main/kotlin/org/sensbridge/app` | Content |
|---|---|
| `Bridge.kt` | connects core, sensors, microphones, camera and Bluetooth; one state for all screens |
| `BridgeService.kt` | foreground service while something runs |
| `Prefs.kt` | settings and known addresses; no secrets |
| `IdentityStore.kt` | the phone's identity, encrypted by the Android Keystore |
| `device/` | sensors and location, microphones, camera with encoder, Bluetooth, MP4 export |
| `ui/` | screens in Jetpack Compose |

The network, encryption and recording are in the Rust core, reached through
UniFFI ([ADR 1](ADR/0001-shared-rust-core-native-apps.md)). Android's own
interfaces stay in Kotlin.

## Threads

Calls into the core run on a background dispatcher. Sensors, camera and each
running microphone deliver on their own threads. Readings for the screen come through a separate bounded
queue; if the app cannot keep up, old ones are skipped there and counted under
*Diagnostics*, while sending and recording continue.

## Microphones

`Microphones.kt` lists every input of `AudioManager.getDevices` except those that
are no microphones (calls, radio, screen sound). Each is one sensor with an id
that stays the same after a restart, and records with an `AudioRecord` of its
own.

- **Source**: `UNPROCESSED` where the phone supports it, else
  `VOICE_RECOGNITION`; `MIC` for Bluetooth headsets.
- **Time**: from `AudioRecord.getTimestamp`. Without these times the app
  estimates and says so.
- **Lost sound**: Android discards sound if the app is too slow, and only the time
  shows it. Once 30 ms are missing, the position moves on by that length. Up to
  1 ms per second counts as the difference between the two clocks. A gap can
  appear up to half a second too early, because that much waits in the buffer.
- **Not the chosen microphone**: Android may route a recording elsewhere. The app
  compares once per second and names the one in use.
- **Silenced**: during calls, or if microphones are blocked, Android delivers
  zeros. They are not passed on; the microphone counts as unavailable.

## Service

The service runs only while the app records, is connected, or uses sensors,
microphones, the camera or the location, and its notification says which. The types it declares
depend on what is in use and allowed.

## Permissions

| Permission | Asked for when |
|---|---|
| Camera | the camera is started |
| Microphone | a microphone is switched on |
| Location | the location sensor is switched on |
| Bluetooth | a Bluetooth search is started |
| Notifications | together with the first sensor or the camera |

Refusing one disables only that function.

If Android does not ask any more, the app says so and opens its settings.

## Design

Material 3 with Jetpack Compose; reasons in
[ADR 16](ADR/0016-one-design-from-few-parts.md).

| File in `ui/` | Content |
|---|---|
| `Theme.kt` | all colours for light and dark, `Tone` for states |
| `Parts.kt` | page, section, rows, status chips, buttons, empty states |
| `Chart.kt` | line chart, loudness |
| `Common.kt` | words, symbols and formats for the core's types |
| `Navigation.kt` | tabs, title, the bar of a running recording |

Rules for new pages:

- Build them from `Parts.kt`; no colours of their own.
- A state has a symbol and a word, never a colour alone.
- One `MainButton` per page or card.
- An empty place says what to do about it (`Empty`).
- Generated data carries `Simulated()`.

The symbols (`sym_*.xml`) are Google's
[Material Symbols](https://github.com/google/material-design-icons), Apache
License 2.0.

## Keys

The identity is encrypted with a key that never leaves the Android Keystore. It
is excluded from backups, so a new phone must be paired again.

## Tests

`src/test` runs on a PC with the real core and a real daemon process.
`src/androidTest` needs an emulator or phone.

Both open every page. On the PC they are also opened with the largest text,
sideways and on Android 9, and checked for names and for touch areas that overlap;
`LogicTest` checks the contrast of the text colours. Every test class runs in a
process of its own: the versions of Android would otherwise share one Rust core.
`-Pshots=DIR` saves pictures of the pages.

Google's own accessibility checks do nothing on a PC, so `ScreensTest` runs them on
every page in the emulator. Faults go to the log (`adb logcat -s Accessibility`),
pictures to `cache/pages` of the app. Emulator images for automated tests (`atd`)
draw nothing: use a normal image, or contrast is not checked and pictures are empty.
