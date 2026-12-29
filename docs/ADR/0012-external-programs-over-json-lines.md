# 12. External programs over JSON lines

Status: accepted

**Context.** Users bring sensors in Python or C++.

**Decision.** One JSON object per line on a Unix socket.

**Alternatives.** gRPC or MQTT need libraries or a broker. Plugins loaded into the daemon could crash it.

**Consequences.** Costs more CPU per sample than a binary format.
