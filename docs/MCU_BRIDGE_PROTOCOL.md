# UNO Q: link between Linux and the microcontroller, version 1

On the UNO Q, Arduino's `arduino-router` service owns the serial connection and
offers remote procedure calls to both sides. SensBridge sends text frames
through it: method `sb_up` (microcontroller to Linux) and `sb_down` (back), each
with one string.

> The microcontroller code runs in tests on a PC against the real Linux code.
> The router's behaviour comes from public documentation and source code and is
> **not verified on a physical UNO Q**.

## Frame

Base64 of: `u8 version=1  u8 type  u16 seq  u8 flags  u8 length  payload  u32 crc32`.
The payload has at most 150 bytes, so a frame is at most 216 characters.
Flag 1 asks for an acknowledgement. Frames with a wrong checksum are counted and
ignored; unknown types are ignored.

| Type | From | Payload |
|---|---|---|
| 1 Hello | MCU | `u64 uptime_us  u8 sensors` |
| 2 SensorInfo | MCU | `u8 id  u8 method  u8 type  u8 channels  f32 min  f32 max  f32 resolution  u32 max_rate_mHz  name  kind  unit` (texts: `u8 length` + UTF-8) |
| 3 Samples | MCU | `u8 id  u8 type  u8 channels  u8 count  u32 first_seq  u64 first_us  count * {u32 us_since_first  channels * value}` |
| 4 Health | MCU | `u64 uptime_us  u32 samples_dropped  u32 frames_rejected` |
| 5 Fault | MCU | `u8 id  u8 code` |
| 6 TimeResponse | MCU | `u64 t1  u64 t2_us  u64 t3_us` |
| 0x40 Welcome | Linux | the `uptime_us` of the hello, or empty: "say hello first" |
| 0x41 Config | Linux | `u8 id  u32 rate_mHz` (0 = stop) |
| 0x42 TimeRequest | Linux | `u64 t1` |
| 0x80 Ack | both | `u16 seq` |
| 0x81 Nack | both | `u16 seq  u8 code` |

Method: 0 ADC, 1 GPIO, 2 I2C, 3 SPI, 4 simulated. Type: 0 f32, 1 i32. Codes: 1
unknown sensor, 2 rate, 3 hardware. NaN means unknown.

## Behaviour

- The microcontroller says hello every 500 ms until welcomed, then announces
  each sensor until it is acknowledged (every 200 ms).
- Silence of 3 s ends the link on either side; both start over by themselves.
- Linux recognizes a reset because the uptime no longer fits the elapsed time.
- Configurations are repeated up to 5 times, 250 ms apart.
- Samples wait 10 ms to be sent together. When many readings per second would
  not fit the serial line that way, they wait longer (at most 250 ms), because
  a frame costs the same however many samples it holds. The target is three
  quarters of the line. Frames of several sensors are spaced out.
- Readings that the microcontroller could not take in time are counted in
  `samples_dropped`.
- Without a link samples are dropped and counted, never replayed later as if
  they were new.
- Without a link the microcontroller registers `sb_down` with the router again
  every 2 s: the router forgets it when it restarts or reopens the serial port.
- Sample times are the microcontroller's own clock. Linux measures how it
  relates to its clock and passes that relation on.
