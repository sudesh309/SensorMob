# SensorMob
Mobile sensor data

**[Download the Android app](https://github.com/sudesh309/SensorMob/releases/latest/download/SensBridge.apk)**
(open this on the phone; Android 9 or newer)

**SensBridge** connects an Android phone with Raspberry Pis and Arduino UNO Qs:

- sensors in both directions at the same time, from several boards at once
- live camera and all microphones from the phone to the boards
- recording on demand, independent of streaming
- encrypted, with a one-time code for pairing
- over Wi-Fi, with Bluetooth as a fallback for sensors

> **State:** complete in software, tested on a PC, as ARM code under emulation
> and in the Android emulator. **Not yet tried on a physical phone, Raspberry Pi
> or UNO Q.** See the [test report](reports/TEST_REPORT.md) and the
> [known limitations](docs/KNOWN_LIMITATIONS.md).

| I want to | Read |
|---|---|
| get the app | [All releases](https://github.com/sudesh309/SensorMob/releases) |
| use it | [User guide](docs/USER_GUIDE.md), [Troubleshooting](docs/TROUBLESHOOTING.md) |
| install it | [Deployment](docs/DEPLOYMENT_GUIDE.md), [Raspberry Pi](docs/RASPBERRY_PI_GUIDE.md), [UNO Q](docs/UNO_Q_GUIDE.md) |
| connect my own program | [Sensor bridge](docs/SENSOR_BRIDGE_PROTOCOL.md) |
| build it | [Build guide](docs/BUILD_GUIDE.md), [Firmware](docs/STM32_FIRMWARE_GUIDE.md) |
| understand it | [Architecture](docs/ARCHITECTURE.md), [Security](docs/SECURITY.md), [Protocol](docs/PROTOCOL.md), [Recordings](docs/RECORDING_FORMAT.md), [Decisions](docs/DECISIONS.md), [Android app](docs/ANDROID_GUIDE.md) |
| continue the work | [State of work](docs/IMPLEMENTATION_STATUS.md), [Requirements](docs/REQUIREMENTS.md) |

[MIT License](LICENSE)
