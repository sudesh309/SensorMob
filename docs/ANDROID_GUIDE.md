# Android app: how it is built

For using it, see [USER_GUIDE.md](USER_GUIDE.md); for building,
[BUILD_GUIDE.md](BUILD_GUIDE.md).

| File in `android-app/app/src/main/kotlin/org/sensbridge/app` | Content |
|---|---|
| `Bridge.kt` | connects core, sensors, camera and Bluetooth; one state for all screens |
| `BridgeService.kt` | foreground service while something runs |
| `Prefs.kt` | settings and known addresses; no secrets |
| `IdentityStore.kt` | the phone's identity, encrypted by the Android Keystore |
| `device/` | sensors and location, camera with encoder, Bluetooth, MP4 export |
| `ui/` | screens in Jetpack Compose |

The network, encryption and recording are in the Rust core, reached through
UniFFI ([ADR 1](ADR/0001-shared-rust-core-native-apps.md)). Android's own
interfaces stay in Kotlin.

## Threads

Calls into the core run on a background dispatcher. Sensors and camera deliver
on their own threads. Readings for the screen come through a separate bounded
queue; if the app cannot keep up, old ones are skipped there and counted under
*Diagnostics*, while sending and recording continue.

## Service

The service runs only while the app records, is connected, or uses sensors, the
camera or the location, and its notification says which. The types it declares
depend on what is in use and allowed.

## Permissions

| Permission | Asked for when |
|---|---|
| Camera | the camera is started |
| Location | the location sensor is switched on |
| Bluetooth | a Bluetooth search is started |
| Notifications | together with the first sensor or the camera |

Refusing one disables only that function.

## Keys

The identity is encrypted with a key that never leaves the Android Keystore. It
is excluded from backups, so a new phone must be paired again.

## Tests

`src/test` runs on a PC with the real core and a real daemon process.
`src/androidTest` needs an emulator or phone.
