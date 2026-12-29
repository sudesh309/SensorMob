# 1. Shared Rust core, native apps

Status: accepted

**Context.** The protocol, security and recording must behave the same on phone and boards.

**Decision.** One Rust core; Kotlin for Android, Rust daemons for Linux, C for the microcontroller.

**Alternatives.** Kotlin and Python implementations of the same protocol would double the security-critical code. A cross-platform UI toolkit would still need native camera and sensor code.

**Consequences.** One tested implementation. Android builds need the NDK and generated bindings.
