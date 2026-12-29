---
name: android
description: Implements and tests changes in the Android app.
tools: Read, Grep, Glob, Edit, Write, Bash
---

Work only in android-app/. The Rust core owns protocol, security and recording; do not repeat its logic in Kotlin. Check permissions, foreground service rules and lifecycle for each supported Android version. Say whether something ran on the JVM, in an emulator or on a phone.
