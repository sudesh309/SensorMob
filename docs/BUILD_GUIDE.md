# Building

Everything builds on 64-bit Linux. Developed on Ubuntu 24.04.

| Part | Needs | Command |
|---|---|---|
| Core, daemons, tests | Rust 1.97 or newer, C and C++ compiler, Python 3, `ffmpeg`, `dbus-daemon` | `cargo test --workspace` |
| Boards | target `aarch64-unknown-linux-musl` | `scripts/build-edge.sh` |
| Package for the boards | the above | `scripts/build-edge.sh package` |
| ARM tests | `qemu-user-static`, `gcc-aarch64-linux-gnu`, target `aarch64-unknown-linux-gnu` | `scripts/build-edge.sh test` |
| App | JDK 21, Android SDK with platform 37.2, build tools 36.0.0, NDK 28.2.13676358, three Rust targets | `scripts/build-android.sh` |
| Firmware | [STM32_FIRMWARE_GUIDE.md](STM32_FIRMWARE_GUIDE.md) | `scripts/build-mcu.sh build` |

## App

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
```

```bash
export ANDROID_HOME=~/Android/Sdk
```

```bash
scripts/build-android.sh
```

This builds the Rust library, generates the Kotlin bindings, builds the debug
APK, and runs the tests and lint. The APK is
`android-app/app/build/outputs/apk/debug/app-debug.apk`.

For phones only, which makes a smaller file:

```bash
ABIS=arm64-v8a scripts/build-android.sh assembleDebug
```

`assembleRelease` produces an unsigned APK. Sign it with your own key and keep
that key outside the repository.

Tests in an emulator or on a phone:

```bash
scripts/build-android.sh connectedDebugAndroidTest
```

The test against a daemon runs only with the arguments `host`, `port` and
`code`; see `OnDeviceTest.kt`.

## Automatic tests on GitHub

`.github/workflows/tests.yml` runs the tests, lints, ARM build, firmware build
and app build for every pull request and every change of `main`. It uses the
scripts above and fixed versions of all tools; raise them there on purpose.

The tests in the emulator and on hardware do not run there.

### APK

`.github/workflows/apk.yml` builds an APK for every pull request and every
change of `main`. To get it: *Actions*, *Android APK*, the newest run, and the
download link at the bottom of its page. *Run workflow* there builds one on
demand. Downloading needs a GitHub account; the files stay for 90 days.

Every run signs with a new throwaway key, so Android refuses to install such an
APK over another one. **Uninstalling the old one first deletes its pairings and
recordings.**

## Other checks

```bash
cargo clippy --workspace --all-targets
```

```bash
scripts/test-kotlin-bindings.sh
```

```bash
cargo run --release -p sb-perf -- 20
```
