# 8. Own recording container and MP4 writer

Status: accepted

**Context.** Recordings must survive crashes and show damage.

**Decision.** A small chunk format with checksums, and fragmented MP4.

**Alternatives.** SQLite: harder to verify and recover piece by piece. Android's MediaMuxer leaves an unplayable file when interrupted, and does not exist on Linux. CSV: large and loses precision.

**Consequences.** The app uses MediaMuxer only to export a finished recording as
an ordinary MP4 file. Reading `.sbr` needs this software or the short description in RECORDING_FORMAT.md.
