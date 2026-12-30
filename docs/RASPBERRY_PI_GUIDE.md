# Raspberry Pi: installation

For 64-bit Raspberry Pi OS or another 64-bit Linux with systemd.
**Not yet tried on a physical Raspberry Pi**; the binaries were cross-built and
the core tests ran as ARM code under QEMU.

## Install

You need `sensbridge-boards.tar.gz`. To make it on a PC with this repository
(see [BUILD_GUIDE.md](BUILD_GUIDE.md)), it is then in `target/`:

```bash
scripts/build-edge.sh package
```

Copy it to the Pi, and there:

```bash
tar xzf sensbridge-boards.tar.gz
```

```bash
cd sensbridge
```

```bash
sudo scripts/install-edge.sh install pi
```

This creates the user `sensbridge`, installs `/usr/local/bin/sensbridge-pi`, the
service, and `/etc/sensbridge/sensbridge.toml` unless it exists.

## Enable the buses you use

`sudo raspi-config`, *Interface Options*: I2C, SPI, serial port (without login
shell). Then restart.

## Configure sensors

Edit `/etc/sensbridge/sensbridge.toml`. It contains commented examples for GPIO,
I2C, SPI, an ADC and UART. Take address, registers and scaling from the data
sheet. The Pi has no analog inputs; use an external ADC.

```bash
sudo sensbridge-pi check
```

```bash
sudo systemctl restart sensbridge
```

```bash
sudo sensbridge-pi sensors
```

Temperatures and voltages known to the kernel appear by themselves. For anything
the generic drivers cannot do, write a small program:
[SENSOR_BRIDGE_PROTOCOL.md](SENSOR_BRIDGE_PROTOCOL.md).

## Pair the phone

```bash
sudo sensbridge-pi pair
```

Enter the code in the app. It works once and expires.

## Bluetooth

Set `classic = true` or `low_energy = true` under `[bluetooth]` and restart. It
carries sensors and control, no video. Sound needs `classic`; with `low_energy` it is
refused. BlueZ must be running.

## Firewall

If one is active, open UDP 47800 and TCP and UDP 47801 for the local network.
Do not forward these ports from the internet.

## Update and remove

Run `install` again to update; the configuration stays. To remove:

```bash
sudo scripts/install-edge.sh uninstall pi
```

Keys and recordings remain in `/var/lib/sensbridge`; the script says so.
