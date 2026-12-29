# 9. Recording by copy, never by control

Status: accepted

**Context.** Recording must not influence streams, and default to off.

**Decision.** Streams offer data to the recorder, which ignores or copies it into its own queue.

**Alternatives.** Recording inside the stream path ties the two together.

**Consequences.** A second bounded queue; its losses are reported separately.
