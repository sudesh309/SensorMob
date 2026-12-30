# 15. Microphones are sensors with their own data

Status: accepted

**Context.** A phone has one or more microphones, and more can be plugged in. They must be found, sent and recorded like everything else. Sensor batches carry a time and an accuracy with every reading, five extra bytes for a two-byte value, 48 000 times per second.

**Decision.** A microphone is listed, permitted, started and stopped as a sensor. Its data is a new message type with blocks of 16-bit PCM, unchanged from Android to the recording. Blocks carry their position since the start, so that lost sound is a gap of known length and never makes the rest too early. This is protocol version 2; older software is not told about microphones. Each input that Android lists is one microphone.

**Alternatives.** Sound as JSON lines for local programs, like other readings, would cost several times the processing for nothing; they get raw audio on a socket instead. Treating sound like video, with its own demand and permissions, would have repeated rules that keep boards from switching anything on. Opus would need a tenth of the bandwidth, but it changes the signal, which measurements cannot accept, and adds a large library. A WAV file as recording cannot be repaired chunk by chunk or show gaps.

**Consequences.** 16 kHz stereo needs 0.5 Mbit/s, 48 kHz stereo 1.5 Mbit/s: easy for Wi-Fi, often too much for Bluetooth, which is refused only for LE. Several physical microphones that Android combines remain one.
