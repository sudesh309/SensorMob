# Deployment

| Target | Guide |
|---|---|
| Raspberry Pi | [RASPBERRY_PI_GUIDE.md](RASPBERRY_PI_GUIDE.md) |
| UNO Q, Linux side | [UNO_Q_GUIDE.md](UNO_Q_GUIDE.md) |
| UNO Q, microcontroller | [STM32_FIRMWARE_GUIDE.md](STM32_FIRMWARE_GUIDE.md) |

## Phone

On the phone, open
[the newest release](https://github.com/sudesh309/SensorMob/releases/latest),
download `SensBridge.apk` and open it; Android asks whether this source may
install apps. Or, with USB debugging switched on:

```bash
adb install -r SensBridge.apk
```

Android 9 or newer. An update keeps settings, pairings and recordings as long as
it is signed with the same key and not older. **Uninstalling deletes them**, so export first.

## Network

Phone and boards must reach each other: TCP and UDP 47801, for searching also
UDP 47800. Guest networks often separate devices. Do not make the ports
reachable from the internet.

## Release checklist

1. `cargo test --workspace`, `cargo clippy --workspace --all-targets`
2. `scripts/build-edge.sh package` and `scripts/build-edge.sh test`
3. `scripts/build-mcu.sh check`, `router`, `build`
4. `scripts/build-android.sh assembleRelease testDebugUnitTest lintDebug`
5. `cargo audit`
6. The procedures in `tests/hardware`, results in `reports/`
7. Version in `Cargo.toml` and `android-app/app/build.gradle.kts`
8. Licence chosen, notices of the dependencies included
9. The release names the same signing key as the one before
10. `docs/IMPLEMENTATION_STATUS.md`, `KNOWN_LIMITATIONS.md` and the report updated
