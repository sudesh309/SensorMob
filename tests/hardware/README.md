# Tests on real hardware

**Status: none of these has been carried out.** Copy the table of a procedure
into `reports/` with date, device, OS version and result. Only then may the
documentation call something verified on hardware.

| Procedure | Needs |
|---|---|
| [RASPBERRY_PI.md](RASPBERRY_PI.md) | Pi, one sensor, PC |
| [UNO_Q.md](UNO_Q.md) | UNO Q |
| [ANDROID.md](ANDROID.md) | phone, board or PC running a daemon |

A PC can stand in for the phone: `sb-phone-sim STATE_DIR find`,
`pair ADDRESS CODE`, `watch ADDRESS SECONDS`. It sends a simulated
accelerometer and a simulated microphone: 440 Hz left, 880 Hz right.
