# 5. TCP for sensors, UDP for video

Status: accepted

**Context.** Sensor samples should not get lost; late video is useless.

**Decision.** Sensors over TCP unless *low latency* is chosen; video over UDP with fallback to TCP.

**Alternatives.** UDP for all would lose samples; TCP for all makes video stall after losses.

**Consequences.** Two paths to maintain. Networks blocking UDP still work.
