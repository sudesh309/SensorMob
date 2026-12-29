# Arduino UNO Q: integration

The UNO Q combines a Linux processor and an STM32 microcontroller. SensBridge
runs a service on Linux and a sketch on the microcontroller.

> **Nothing here has been tried on a physical UNO Q.** The two sides were tested
> against each other on a PC with an imitation of Arduino's router. The first
> steps on a real board are listed in `tests/hardware/UNO_Q.md`.

## Linux side

As on the [Raspberry Pi](RASPBERRY_PI_GUIDE.md), with `unoq` and
`sensbridge-unoq` in place of `pi` and `sensbridge-pi`:

```bash
sudo scripts/install-edge.sh install unoq
```

The service needs access to `/var/run/arduino-router.sock`. If the log says
"permission denied", look at the group that owns the socket and add it to
`SupplementaryGroups` in the service.

## Microcontroller side

See [STM32_FIRMWARE_GUIDE.md](STM32_FIRMWARE_GUIDE.md).

## Check

```bash
sudo sensbridge-unoq status
```

`mcu_link_up` must be true, and `sensors` must list the microcontroller's inputs.
They have the clock `McuUptime`; Linux sensors have `LinuxBoottime`.

## Behaviour

- If either side restarts, the link recovers by itself, normally within seconds.
- Without the link, its sensors show as temporarily unavailable.
- Protocol: [MCU_BRIDGE_PROTOCOL.md](MCU_BRIDGE_PROTOCOL.md).
