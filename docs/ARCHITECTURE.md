# Architecture

## Context

```mermaid
flowchart LR
  user([User]) --> phone[Android app]
  phone <-->|"Wi-Fi: TCP + UDP<br/>Bluetooth: RFCOMM or GATT"| pi[Raspberry Pi<br/>sensbridge-pi]
  phone <-->|same| uno[UNO Q Linux side<br/>sensbridge-unoq]
  uno <-->|arduino-router| mcu[UNO Q STM32<br/>firmware]
  pi --- hw1[GPIO, I2C, SPI, UART,<br/>IIO, hwmon]
  prog[Your programs] <-->|JSON lines| pi
  prog2[Your programs] <-->|JSON lines| uno
  mcu --- hw2[Analog and digital pins]
```

One phone connects to several boards at once. Each board has its own session,
state and statistics. Boards do not talk to each other.

## Components

```mermaid
flowchart TB
  subgraph android[Android process]
    ui[Compose screens] --> repo[Kotlin services:<br/>sensors, camera, Bluetooth]
    repo --> ffi[UniFFI bindings]
  end
  subgraph board[Board process]
    d[drivers] --> hub[SensorHub]
    br[sensor bridge] --> hub
    mb[MCU bridge] --> hub
  end
  ffi --> core
  hub --> core
  subgraph core[Shared Rust core, sb-core]
    node[Node] --> reg[registry]
    node --> tr[transport]
    node --> cr[crypto]
    node --> rec[recorder]
    node --> clk[clock-sync]
    tr & rec --> buf[bounded queues]
    reg & cr & rec & clk --> pr[protocol]
  end
```

| Directory | Crate | Task |
|---|---|---|
| `rust-core/protocol` | `sb-protocol` | encoding only: no sockets, threads or clocks |
| `rust-core/crypto` | `sb-crypto` | identity, pairing, handshake, records |
| `rust-core/buffer` | `sb-buffer` | bounded queues with priorities |
| `rust-core/clock-sync` | `sb-clock` | relation between two clocks, with error bound |
| `rust-core/registry` | `sb-registry` | what devices can do |
| `rust-core/transport` | `sb-transport` | links, discovery, pacing, rate control |
| `rust-core/recorder` | `sb-recorder` | recording, recovery, verification, export |
| `rust-core/core-api` | `sb-core` | the `Node`: everything above combined |
| `rust-core/uniffi-bindings` | `sb-uniffi` | the core for Kotlin |
| `edge-node/common` | `sb-edge-common` | board runtime, drivers, Bluetooth, commands |
| `edge-node/sensor-bridge` | `sb-sensor-bridge` | JSON lines socket |
| `edge-node/raspberry-pi`, `uno-q` | `sensbridge-pi`, `-unoq` | the two daemons |
| `uno-q-firmware` | `sb-mcu-bridge` | microcontroller link: C firmware side and Rust side |
| `android-app` | | the app |

Phone and boards run the same `Node`; there is no separate client and server
logic. The phone always opens the connection.

## Three independent switches

| Switch | Question | Changed by |
|---|---|---|
| Acquisition | is the sensor running? | `enable_sensor` |
| Streaming | is it sent, and to whom? | `subscribe`, `push_stream` |
| Recording | is it stored? | `start_recording` |

A sensor runs at the highest rate anyone wants. Slower subscribers get fewer
samples. Recording takes a copy of what is there and never starts a stream.

## Data flow

```mermaid
flowchart LR
  src[Sensor or encoder] --> pub[publish]
  pub --> thin[rate per subscriber] --> batch[batches, max 10 ms] --> q[bounded send queue]
  q --> seal[encrypt] --> net((network))
  net --> open[decrypt, check replay] --> seq[count losses] --> cb[callback: screen, consumers]
  pub -->|offer| rq[bounded recorder queue]
  seq -->|offer| rq
  rq --> w[writer thread] --> disk[(storage)]
```

`publish` never waits for network or disk. Each queue has a limit, and what is
lost is counted where it is lost.

| Queue full | What gives way |
|---|---|
| Sending | control, sensors, sound and video each have their own limit and go in this order. Video loses old frames up to the next keyframe, sensors and sound lose the oldest; control is never dropped, a full control queue ends the session |
| Recording | new data; counted as `dropped` |
| Bridge consumer | whole batches; reported to it |

## Connections

`connect` stands until `disconnect`. The core tries the given ways in order
(Wi-Fi, then Bluetooth), waits longer after each failure (0.25 to 15 s), and
restores subscriptions afterwards. `disconnect` ends what was sent to the device, so
that no microphone stays on for it. While on Bluetooth it retries Wi-Fi every
20 s and switches only once the new session works. A link without any valid
record for 6 s is dead.

Video is sent only over Wi-Fi. Its bitrate follows measured losses and queueing.
Sound is sent over Wi-Fi and Bluetooth Classic, always uncompressed.

## Sound

A microphone is a sensor whose data are blocks of PCM instead of samples: same
switches, same rules about who may start it
([ADR 15](ADR/0015-microphones-are-sensors-with-their-own-data.md)). Boards offer
what arrives on a local socket ([SENSOR_BRIDGE_PROTOCOL.md](SENSOR_BRIDGE_PROTOCOL.md)).

## Clocks

Every sample keeps its original timestamp and names its clock: Android's
`elapsedRealtimeNanos`, Linux `CLOCK_BOOTTIME`, or microcontroller uptime.
Peers measure their offset continuously, as NTP does, and state a hard error
bound of half the round trip plus drift. Nothing is rewritten; conversions use
the relation. Latency figures include that uncertainty.

## Capability registry

Each device describes its sensors, microphones and cameras; peers mirror this. A change
raises `capability_version`, and older updates are ignored.

| State | Meaning |
|---|---|
| Available | ready, not running |
| Active | delivering |
| Inactive | present but switched off |
| Unsupported | the platform lists it but cannot use it |
| TemporarilyUnavailable | may return by itself, e.g. its program restarts |
| Faulted | errors; `error` says which. Retried automatically |

A value the platform does not report is absent, never guessed. `simulated` is
part of the description, of every message and of recordings.

## Threads

The core uses plain threads with blocking I/O: per session one reader and one
writer, one UDP reader, one recorder writer, one per polled sensor. The expected
number of peers is small, and blocking code is easier to follow and test than an
async runtime across the Kotlin border.

Readings for the screen go through their own bounded queue and thread, because
an app that is slow to draw must not hold up the connection or a recording.
What is older than half a second is skipped there and counted; recordings and
other devices still get it.

Decisions with their alternatives: [DECISIONS.md](DECISIONS.md).
