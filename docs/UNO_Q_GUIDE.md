# Arduino UNO Q: integration

The UNO Q combines a Linux processor and an STM32 microcontroller. SensBridge
runs a service on Linux and a sketch on the microcontroller.

> **Nothing here has been tried on a physical UNO Q.** The firmware builds with
> Arduino's tools. On a PC, the sketch, Arduino's library, the real
> `arduino-router` 0.11.0 and our service work together. The first steps on a
> real board are listed in `tests/hardware/UNO_Q.md`.

## Linux side

As on the [Raspberry Pi](RASPBERRY_PI_GUIDE.md), with `unoq` and
`sensbridge-unoq` in place of `pi` and `sensbridge-pi`:

```bash
sudo scripts/install-edge.sh install unoq
```

The service needs access to `/var/run/arduino-router.sock`, which belongs to the
group `arduino-router`. The installer adds the service to that group if it
exists. If the log says "permission denied", check the socket's group:

```bash
ls -l /var/run/arduino-router.sock
```

## Microcontroller side

See [STM32_FIRMWARE_GUIDE.md](STM32_FIRMWARE_GUIDE.md).

## Check

```bash
sudo sensbridge-unoq status
```

`mcu_link_up` must be true, and `sensors` must list the microcontroller's inputs.
They have the clock `McuUptime`; Linux sensors have `LinuxBoottime`.

## Behaviour

- If the service, the router or the microcontroller restarts, the link recovers
  by itself, normally within seconds.
- Readings lost on the way or not taken in time appear as a health warning in
  the app.
- Without the link, its sensors show as temporarily unavailable.
- Protocol: [MCU_BRIDGE_PROTOCOL.md](MCU_BRIDGE_PROTOCOL.md).
