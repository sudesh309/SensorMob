# Recordings

Recording is **off** until someone starts it, and off again after every restart.
While it is off, no sensor or camera payload is written. It does not depend on
streaming or acquisition: starting or stopping it changes neither.

## Modes

| Mode | Records |
|---|---|
| Uplink | what the recording device acquires itself |
| Downlink | what it receives |
| Bidirectional, Full | everything (currently the same selection) |
| Sensor only / Camera only | sensors and microphones / video |
| Selected | the devices or streams you name |

Naming devices or streams also narrows down the other modes.

## A session on disk

```
session_2026_001/
  manifest.json
  devices/<kind>/<device>/sensors/sensor_00001_name.sbr
  devices/<kind>/<device>/microphone/sound_2114977793_name.sbr
  devices/<kind>/<device>/camera/camera_0_000.mp4
  devices/arduino_uno_q/<device>/{linux_sensors,stm32_sensors}/...
  indexes/<device>_camera_0.frames.sbr
  checksums/SHA256SUMS
  recovery/in_progress          only while recording
```

**`manifest.json`** — status, selection, software version, start and end, clock
relations, and for every stream: full sensor description, files with checksums,
`records`, `missing` (lost on the network), `dropped` (lost while recording),
`skipped_before_keyframe` and `error`.

| Status | Meaning |
|---|---|
| `complete` | finished normally |
| `complete_with_errors` | finished, but a stream could not be written fully |
| `stopped_storage_low` | finished early to keep free space |
| `recovered` | repaired after an interruption |
| `recording` | still running or interrupted |

**A complete status does not mean nothing is missing**: look at `missing` and
`dropped`.

**`.sbr`** — append-only, every chunk with its own checksum:

```
file  = "SBREC" 00 00 version   u32 length  JSON metadata  u32 crc32   chunk*
chunk = "SBCH"  u8 kind  u8[3] 0  u32 payload_length  u32 count
        u64 first_sequence  u64 first_timestamp_ns  payload  u32 crc32
```

Kind 1 holds a sensor batch exactly as in [PROTOCOL.md](PROTOCOL.md). Kind 2
holds `{u64 sequence  u64 timestamp_ns  u32 size  u8 keyframe  u8 segment}` per
video frame: the exact capture times, which MP4 cannot express. Kind 3 holds a block of
sound exactly as in the network protocol. The version is 2 for files with sound
and 1 for all others; the manifest has version 2, and version 1 is still read.

**Video** — H.264 in fragmented MP4, playable while incomplete. A change of
resolution, or a new encoder configuration, begins a new file. After lost frames
writing resumes at the next keyframe.

## Time

Timestamps are always the original ones of the source. Every device has its own
clock. The manifest links them: `device_time = recorder_time + offset_ns`, true
within `uncertainty_ns` at `measured_at_ns`. No entry means the relation was
never measured.

## When something goes wrong

| Event | Result |
|---|---|
| Crash or power loss | data up to about 3 s before is safe; the next start repairs the session, moving damaged ends to `recovery/` |
| Storage low | video is dropped first if so configured; otherwise the session ends properly |
| Write error | that stream is marked, the others continue |
| Disk too slow | the bounded queue fills, further data counts as `dropped` |

`SHA256SUMS` reveals accidental damage. It does not prove who made a recording
or that nobody changed it. Recordings are not encrypted.

## Reading them

```bash
sha256sum -c checksums/SHA256SUMS
```

Run it inside the session directory. The app exports CSV, one file per sensor:
`sequence, timestamp_ns, recorder_time_ns, accuracy, channels...`. Video opens
in any player.

Sound is exported as WAV, one file per start of a microphone. Where sound was
lost the file contains **silence of the same length**, so that the rest stays in
time; the app says how much that is. A gap of more than a minute begins a new
file.
