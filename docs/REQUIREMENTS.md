# Requirements and where they are met

Highest level at which each item was tested. No item was tested on a physical
phone, Raspberry Pi or UNO Q.

| Level | Meaning |
|---|---|
| host | on a PC, with generated data |
| ARM/QEMU | the same tests as ARM code under emulation |
| emulator | Android 14 in the Android emulator |
| build | compiles for the target, not executed there |

## Phone to boards

| Requirement | Where | Tested by | Level |
|---|---|---|---|
| Find and describe phone sensors, accuracy, original time | `PhoneSensors.kt` | `recordsTheAccelerometer`, `LogicTest` | emulator |
| Rate per sensor, each switched on its own | `PhoneSensors.kt`, `Node::enable_sensor` | `a_shared_sensor_runs_at_the_highest_demanded_rate` | host |
| Batching | setting *Group readings* | none; needs a phone with a sensor memory | build |
| Location | `PhoneSensors.kt` | none | build |
| Find all microphones, also when plugged in later | `Microphones.kt` | `microphonesAreFoundAlsoWhenPluggedInLater` with imitated microphones; `recordsEveryMicrophone` with the emulator's | host, emulator |
| Send and record all of them, unchanged | `Microphones.kt`, `Node::publish_sound` | `allMicrophonesAreSentAndRecorded`, `sound_arrives_and_is_recorded_bit_by_bit` | host |
| Lost and silenced sound is visible as a gap | `Microphones.kt`, `export_wav` | `recordsEveryMicrophone`, `aBlockedMicrophoneIsReported`, `soundClockFindsLostSound`, `sound_is_stored_and_exported_bit_by_bit` | emulator |
| Camera2 and MediaCodec H.264, size, rate, bitrate, front or rear | `CameraStreamer.kt` | `recordsTheCameraAndExportsAnMp4` | emulator |
| Orientation, keyframes | `CameraStreamer.kt` | `rotationFollowsAndroidsRule`, `video_starts_and_resumes_at_keyframes` | host |
| MJPEG fallback | **not implemented** (was optional) | | |
| Several devices, each with own session and state | `Node` | `several_devices_are_independent` | ARM/QEMU |

## Boards to phone

| Requirement | Where | Tested by | Level |
|---|---|---|---|
| GPIO, I2C, SPI, UART, IIO, hwmon, external ADC | `edge-node/common/src/drivers` | `tests/sources.rs`; GPIO and SPI only compiled | ARM/QEMU |
| Sensor bridge for Python and C++ | `edge-node/sensor-bridge` | `python_client`, `cpp_client` and others | host |
| Link to the UNO Q microcontroller | `uno-q-firmware/bridge-protocol` | `against_firmware.rs`, `real_router.rs` | host, protocol also ARM/QEMU |
| Firmware: ADC, GPIO, I2C, SPI | `sensbridge_mcu` | `build-mcu.sh check`, `router`, `build` | host, build |
| Capability registry, six states, versions | `rust-core/registry` | `capabilities_and_faults_propagate` | ARM/QEMU |

## Recording

| Requirement | Tested by | Level |
|---|---|---|
| Off by default, leaves nothing on disk | `off_by_default_and_leaves_no_trace` | ARM/QEMU |
| On, off and restart leave streams and links alone | `recording_toggles_do_not_disturb_streams_or_links`, `restart_creates_a_second_session_without_losing_samples` | ARM/QEMU |
| Modes, chosen streams and devices | `modes_select_the_right_streams`, `onlyTheChosenDeviceIsRecorded` | ARM/QEMU, host |
| Local recording on a board, also during an outage | `embedded_node_records_locally_on_request_and_through_an_outage` | ARM/QEMU |
| Overflow and full disk are reported | `queue_overflow_never_blocks_and_is_reported`, `disk_full_stops_recording_cleanly` | ARM/QEMU |
| Recovery, checksums, damage detection | `interrupted_session_is_recovered_up_to_the_damage`, `verification_detects_every_kind_of_damage` | ARM/QEMU |
| Playable video with an index | `video_is_a_decodable_mp4_with_a_frame_index` | ARM/QEMU |
| Read back and checked after every stop | `recordsAPhoneSensorAndShowsIt` | host |

## Connection and security

| Requirement | Tested by | Level |
|---|---|---|
| Pairing, identity, person in the middle | `mitm_during_pairing_is_detected`, `phone_does_not_trust_an_impostor_during_pairing` | ARM/QEMU |
| Replay, tampering, key rotation, expiry | `rust-core/crypto/tests/security.rs`, `sessions_are_rekeyed_...` | ARM/QEMU |
| Fragments, order, duplicates, limits | `rust-core/protocol/tests/codec.rs` | ARM/QEMU |
| Bounded queues, priorities | `rust-core/buffer/tests/queues.rs` | ARM/QEMU |
| Failover between Wi-Fi and Bluetooth | `failover_and_return_keep_the_recording_consistent` | ARM/QEMU, with imitated links |
| Bluetooth Classic and LE on the board | `phone_pairs_and_receives_data_over_both_bluetooth_services` | host, imitated BlueZ |
| Bluetooth on the phone | none; the emulator's Bluetooth does not work here | build |
| Clock relation with error bound | `sb-clock`, `microcontroller_clocks_can_be_aligned_from_a_recording` | ARM/QEMU |
| Identity in the Android Keystore | `identityIsKeptInTheKeystore` | emulator |

## App

| Requirement | Where |
|---|---|
| 13 screens | dashboard, find and pair, devices, device, sensors, sensor, live, camera, recording, recordings, one recording with export and playback, settings, security, diagnostics |
| Dashboard: quality, transport, streams, camera, recording, throughput, loss, delay, queue, storage, health | `HomeScreen` |
| Wi-Fi, Bluetooth or automatic per device; rename; unpair | `DeviceScreen` |

Opened and operated in `AppTest` (host) and partly by hand in the emulator.
