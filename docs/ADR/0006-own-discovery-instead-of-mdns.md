# 6. Own discovery instead of mDNS

Status: accepted

**Context.** The app must find boards on the local network.

**Decision.** A small broadcast query with unicast answers.

**Alternatives.** mDNS needs a multicast lock on Android and Avahi or similar on boards.

**Consequences.** Not visible to generic tools. Networks that filter broadcasts need the address typed in.
