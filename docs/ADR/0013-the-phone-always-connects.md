# 13. The phone always connects

Status: accepted

**Context.** Phones change networks, and Android limits background servers.

**Decision.** Boards listen, the phone opens every connection.

**Alternatives.** Listening on the phone needs an open port and a foreground service all the time.

**Consequences.** Boards cannot call the phone.
