# Security

No independent review, certification or formal verification has taken place.

## What is protected

Sensor data, sound, camera pictures and location; control over sensors,
microphones, cameras and recording; the identity of paired devices.

## Trust boundaries

| Boundary | Trusted? |
|---|---|
| Network and radio, including Bluetooth and discovery answers | no |
| Peer before the handshake | no |
| Paired peer | for what its permissions allow; its messages are still validated |
| Local programs on the bridge, video and sound sockets | members of group `sensbridge` |
| Admin socket | user `sensbridge` and root |
| Microcontroller and `arduino-router` | yes, on the same board; malformed frames are tolerated |
| Operating systems, key storage | yes |

## Assumptions

The pairing code is read from the board's own console or an authenticated
shell. Both devices have a good random generator. Nobody else has root on them.

## Threats and measures

| Threat | Measure |
|---|---|
| Eavesdropping, tampering | all traffic after the handshake is encrypted and authenticated, on every transport |
| Impersonation, person in the middle | pairing needs the code; later sessions accept only the pinned key. The device id is a hash of that key |
| Guessing the code | 80 random bits, valid once, limited time, 5 attempts |
| Recording traffic and stealing keys later | ephemeral keys per session (forward secrecy); session keys move on every 2^20 records or 10 minutes; a new handshake after 12 hours |
| Replays | counters on links, a window on datagrams, key confirmation before a session counts |
| Downgrade | version negotiation is part of the handshake hash |
| Flooding | limits on connection attempts per address, on parallel handshakes, sizes, queues and clients |
| Amplification through discovery | answers are never larger than queries |
| Paired board misusing the phone | boards cannot switch on phone sensors, microphones, the camera or recording |
| Microphone stays on unnoticed | it runs only for a switch that the user set; the notification names it, *Stop everything* and *Disconnect* end it, and nothing resumes it after a start of the app |
| Hostile names and descriptions | length and character checks; file names are cleaned; CSV cells cannot become formulas |
| Secrets in logs | codes and keys have no printable form; payloads are never logged |

No cryptography is implemented here: handshakes come from `snow`, the rest from
the RustCrypto crates.

## Keys at rest

| Where | How |
|---|---|
| Phone | identity encrypted with a key in the Android Keystore; excluded from backups |
| Board | file with mode 0600 in `/var/lib/sensbridge` (mode 0700); **not** encrypted: whoever reads the storage card can impersonate the board |

If a board is lost, unpair it on every phone. If a phone is lost, run
`sensbridge-pi unpair DEVICE_ID` (or `sensbridge-unoq ...`) on every board.

## Service

The systemd unit runs as its own user without capabilities, with a read-only
system and a system call filter.

## Known limits

- Recordings and exports are not encrypted, and checksums do not prove origin.
- Observers see that devices communicate, how much, and the names in discovery
  answers. Discovery can be switched off.
- Someone on the network can block communication.
- A paired phone may, by default, configure sensors and start recording on the
  board. Restrict this under `[permissions]`.
- Bluetooth uses unauthenticated radio links on purpose; protection is entirely
  in the layers above.
- `zvariant` and `zbus_names`, used for Bluetooth on the boards, are reported as
  unmaintained because they moved into zbus 6 (no known vulnerability). Moving
  there means rewriting `bluetooth.rs` for its new interface.

## Reporting

Report problems privately to the repository owner, not in a public issue.
