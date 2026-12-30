# Network protocol, version 2

Between a phone and a board. Everything is little-endian. The byte layout is
pinned by `tests/protocol/vectors.json`, which the tests of `sb-protocol` check.
Version 2 adds sound; everything else is as in version 1.

## Layers

| Layer | Carries | Defined in |
|---|---|---|
| Link | TCP, RFCOMM, or BLE packets turned into a byte stream | `sb-transport` |
| Frame | `u32 length` + bytes, at most 4 MiB + 1 KiB | `sb-transport::link` |
| Handshake, then records | authentication, encryption, replay protection | `sb-crypto` |
| Message | 56-byte header + payload | `sb-protocol` |

UDP datagrams carry one record each, without the length prefix, and at most
1200 bytes. They run next to a link and never replace it.

| Port | Use |
|---|---|
| UDP 47800 | discovery |
| TCP 47801 | links (configurable) |
| UDP 47801 | datagrams, same number as TCP |

## Discovery

The phone broadcasts `"SBDQ" 01`, an 8-byte nonce, and zero padding to 256
bytes. Boards answer unicast: `"SBDR" 01`, the nonce, and a postcard-encoded
`Announcement` (device id, name, kind, TCP port, pairing open). The answer is
never larger than the query. Announcements are **not authenticated**; they are
hints about where to connect.

## Handshake

```
C -> S  "SBRG" 'C' min_version max_version mode      mode 1 = pair, 2 = session
S -> C  "SBRG" 'S' status version                    status 0 = accepted, else rejected:
                                                     1 version, 2 pairing closed, 3 busy
C -> S  Noise message 1
S -> C  Noise message 2
C -> S  Noise message 3                              pairing only
both    one protected record                         key confirmation
```

Both hellos are the Noise prologue, so changing them breaks the handshake.
Pairing uses `Noise_XXpsk3_25519_ChaChaPoly_SHA256`, sessions
`Noise_IK_25519_ChaChaPoly_SHA256`. See [SECURITY.md](SECURITY.md).

## Records

```
u8 format=1  u8 channel (0 reliable, 1 datagram)  u16 epoch  u32 session_index
u64 counter  ciphertext  tag[16]
```

ChaCha20-Poly1305; the 16-byte header is associated data. Each combination of
direction and channel has its own key. A new epoch starts after 2^20 records or
10 minutes. On the reliable channel the counter must have no gaps. On the
datagram channel a 1024-entry window rejects repeats.

## Message header

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | version that both sides agreed on |
| 1 | 1 | type: 1 control, 2 sensor batch, 3 video, 4 sound (from version 2) |
| 2 | 2 | flags: 1 fragment, 2 keyframe, 4 codec configuration, 8 simulated |
| 4 | 4 | payload length |
| 8 | 16 | device id of the data source |
| 24 | 8 | session id |
| 32 | 4 | stream id |
| 36 | 4 | sensor id |
| 40 | 8 | sequence number, per stream |
| 48 | 8 | acquisition time, ns, in the source's clock |

Unknown types and flags are errors. Stream ids equal sensor ids; cameras use
`0x8000_0000 | camera`.

## Payloads

**Control** — `sb_protocol::Control` in postcard encoding, at most 256 KiB,
always on the reliable channel. Variants are only ever appended.

| Purpose | Messages |
|---|---|
| Capabilities | `Capabilities` (always first), `SensorUpsert`, `SensorRemoved`, `CameraUpsert`, `CameraRemoved` |
| Streams | `Subscribe`, `Unsubscribe`, `StreamOpen`, `StreamClose`, `StreamReports`, `KeyframeRequest` |
| Configuration | `ConfigureSensor` |
| Answers | `Ack`, `Nack` with code and text |
| Clocks | `TimeRequest`, `TimeResponse`, `ClockRelation` |
| UDP path | `DatagramOffer`, `DatagramProbe` (sent over UDP), `DatagramConfirmed` |
| Recording on the board | `Recording`, `RecordingStatus` |
| State | `Health`, `Bye` |

**Sensor batch** — the same bytes are stored in recordings:

```
u8 format=1  u8 type (0 f32, 1 f64, 2 i32, 3 i64)  u8 channels (1..32)  u8 0
u16 count (1..1024)  u16 0  u64 first_sequence  u64 first_timestamp_ns
count * { u32 ns_since_first  i8 accuracy  channels * value }
```

Accuracy is -1..3 as on Android, or -128 when the source reports none.

**Sound** — of a microphone; the same bytes are stored in recordings:

```
u8 format=1  u8 encoding (0 = signed 16-bit PCM)  u8 channels (1..8)  u8 0
u32 rate_hz  u32 take  u64 first_frame  frames * channels * i16
```

One message is one block, usually 20 ms, and has one sequence number. The time in
the header belongs to its first frame. `take` counts the starts of the
microphone. `first_frame` is the position since then and includes sound that was
lost before it could be sent, so that every gap has a known length.

A microphone is described like a sensor of kind `Microphone` with data type
`I16` and is started, stopped and sent like one. It has no sensor batches.

**Video** — `u8 format=1  u8 codec  u16 rotation  u64 frame_index  data`; data
is one H.264 access unit in Annex B form. Keyframes start with SPS and PPS.

**Fragments** — messages larger than a datagram are split. Each part repeats the
message header with the fragment flag and starts with
`u32 message_id  u16 index  u16 count  u32 total_length`.

## Which way data travels

| Data | Path |
|---|---|
| Control | link |
| Sensors, *reliable* (default) | link |
| Sensors, *low latency* | UDP if confirmed, else link |
| Sound | as sensors, but behind them; refused on Bluetooth LE |
| Video | UDP if confirmed, else TCP; refused on Bluetooth |

A UDP path counts only after authenticated datagrams arrived. If it goes silent,
media returns to TCP. UDP works over IPv4 only; IPv6 connections use TCP.

## Compatibility

The peers pick the highest version both support, or refuse to connect. A change
to any layout above needs a new version number. In a session of version 1 the
phone does not mention its microphones, because the other side could not read
the description.
