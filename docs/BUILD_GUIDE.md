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

`assembleRelease` produces an unsigned APK; `scripts/sign-apk.sh` signs it. Keep
your key outside the repository.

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

`.github/workflows/apk.yml` builds the app:

| When | Result |
|---|---|
| every change of `main`, or *Actions*, *Android APK*, *Run workflow* | a new release with `SensBridge.apk` |
| a release that you publish by hand | `SensBridge.apk` is added to it after about 10 minutes |
| every pull request | a test APK on the page of the run, for 30 days |

Test APKs, and releases without a signing key, are signed with a throwaway key.
Android refuses to install them over another build.

### Signing key

With a permanent key, a new release installs over the old one and keeps its
data. Create it once, on a computer with Java (Android Studio includes it), in a
folder **outside this repository**. Choose a password when asked:

```bash
keytool -genkeypair -keystore sensbridge.p12 -storetype PKCS12 -alias sensbridge -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=SensBridge"
```

**Keep `sensbridge.p12` and the password safe, in two places.** Without them no
update is possible; everyone has to uninstall first. GitHub does not give them
back.

Turn the key into text. Linux:

```bash
base64 -w0 sensbridge.p12
```

macOS:

```bash
base64 -i sensbridge.p12
```

Windows, in PowerShell, copies it to the clipboard:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\sensbridge.p12")) | Set-Clipboard
```

In the repository on GitHub, open *Settings*, *Secrets and variables*,
*Actions*, *New repository secret*, and create two:

| Name | Value |
|---|---|
| `APK_KEYSTORE_BASE64` | the text |
| `APK_KEYSTORE_PASSWORD` | the password |

The next build of `main` uses them. Every release names the fingerprint of its
key; it must stay the same. Only the job that signs and publishes gets the key,
and only for `main`. Still, whoever may write to this repository can change that
workflow and so use the key ([ADR 14](ADR/0014-signing-separate-from-building.md)).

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
