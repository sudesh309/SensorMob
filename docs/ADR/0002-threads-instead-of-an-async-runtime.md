# 2. Threads instead of an async runtime

Status: accepted

**Context.** A phone talks to a handful of boards.

**Decision.** Plain threads, blocking I/O, bounded queues.

**Alternatives.** tokio: scales to thousands of connections, which are not needed, and complicates callbacks into Kotlin.

**Consequences.** About four threads per session. Not suited to hundreds of peers.
