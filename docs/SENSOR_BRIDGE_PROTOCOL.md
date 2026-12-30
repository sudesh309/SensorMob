# Sensor bridge: connecting your own programs, version 1

Any program on the board can offer sensors through the Unix socket
`/run/sensbridge/producers.sock`, one JSON object per line. The socket is
accessible to the user and group `sensbridge`. Ready-made clients without
dependencies: `edge-node/sensor-bridge/clients/python/sensbridge.py` and
`clients/cpp/sensbridge.hpp`, each with a simulated example.

## Producer

```
> {"type":"hello","version":1,"name":"bme280-reader"}
< {"type":"welcome","version":1}
> {"type":"register","sensor":"temp","kind":"temperature","name":"Room","unit":"degC",
   "channels":["value"],"data_type":"f32","max_rate_hz":10}
< {"type":"registered","sensor":"temp","sensor_id":4711}
< {"type":"configure","sensor":"temp","rate_hz":2.0}
> {"type":"data","sensor":"temp","t_ns":123456789,"values":[21.5]}
< {"type":"configure","sensor":"temp","rate_hz":null}
> {"type":"bye"}
```

| From the program | Meaning |
|---|---|
| `hello` | first line; `role` is `producer` (default) or `consumer` |
| `register` | required: `sensor` (key), `kind`, `name`, `unit`, `channels`, `data_type`. Optional: `vendor`, `range_min`, `range_max`, `resolution`, `min_rate_hz`, `max_rate_hz`, `simulated` |
| `data` | one value per channel; `t_ns` is `CLOCK_BOOTTIME`, the arrival time if absent; optional `accuracy` |
| `health` | `status`: `ok`, `unavailable`, `faulted`; optional `message` |
| `unregister` | sensor is gone for good |
| `bye` | orderly end; its sensors disappear |

| To the program | Meaning |
|---|---|
| `configure` | produce at `rate_hz`; `null` means nobody needs data now |
| `error` | `fatal: true` closes the connection |

Rules:

- **Set `"simulated": true` for generated data.** It is shown and recorded as such.
- Sensor ids derive from program name and key and survive restarts.
- If the connection breaks without `bye`, the sensors stay listed as
  temporarily unavailable. Reconnect and register again.
- Limits: 64 KiB per line, 32 programs, 64 sensors each. After 100 errors the
  connection is closed.

## Consumer

A program with `"role":"consumer"` receives what paired phones send:

```
< {"type":"samples","device":"<id>","stream":1,"seq":42,"t_ns":[...],"values":[[...],...]}
< {"type":"dropped","batches":3}
```

`dropped` reports what was skipped because the program read too slowly. `t_ns`
is the phone's clock.

Video from phones is on separate sockets, `video-<phone>-<camera>.sock` in the
same directory, as a raw H.264 byte stream.

Sound from phones is not part of this protocol either. It is raw audio on
`sound-<phone>-<microphone>.sock`, one socket for each microphone: a 44-byte WAV
header, then 16-bit samples without end. Most programs can play it, and your own
only has to skip the header:

```bash
ffplay unix:/run/sensbridge/sound-1a2b3c4d-2114977793.sock
```

The socket appears with the first sound. Sound lost on the way is left out. The
connection is closed when the rate or the number of channels changes, or when the
program reads too slowly; connect again to go on.
