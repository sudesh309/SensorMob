# 4. 16-character pairing code

Status: accepted

**Context.** Someone in the middle can test guesses offline against a captured pairing message.

**Decision.** 80 random bits as 16 letters and digits, valid once.

**Alternatives.** A 6-digit PIN is guessed offline in moments unless a PAKE is used; no audited PAKE fits as easily. A QR code needs a display on the board.

**Consequences.** More typing, once per device.
