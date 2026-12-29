# 3. Noise for pairing and sessions

Status: accepted

**Context.** Devices meet without internet, certificates or accounts, over Wi-Fi and Bluetooth.

**Decision.** Noise XXpsk3 with a one-time code to pair, Noise IK with pinned keys afterwards, through the `snow` crate.

**Alternatives.** TLS with self-signed certificates: pinning and pairing would have to be added, and it does not cover UDP. DTLS/QUIC: heavier, and awkward over Bluetooth. Bluetooth pairing: differs per device and leaves Wi-Fi uncovered.

**Consequences.** The same protection on every transport. The record layer above Noise is specific to this project, so it deserves independent review.
