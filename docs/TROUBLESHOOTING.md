# Troubleshooting

First look at *Settings*, *Diagnostics* in the app and at the log of the board:

```bash
journalctl -u sensbridge -e
```

## Connecting

| Problem | Check |
|---|---|
| Search finds nothing | Same network? Guest networks and some access points block searching: enter the address. `discovery` on? |
| Cannot connect by address | `systemctl status sensbridge`; firewall for TCP and UDP 47801 |
| Code is refused | It works once and expires. Run `pair` again. After several wrong attempts a new code is needed |
| Worked before, now refused | Board or phone was reinstalled: unpair on both sides and pair again |
| Microphone cannot be sent | *Too slow*: connected over Bluetooth LE. *Too old*: update the software on the board |
| Connected, but no video | Video needs Wi-Fi and UDP 47801. Switched on for this device on the camera page? |
| Connection drops when the screen is off | Exclude SensBridge from battery optimization |
| Bluetooth finds nothing | `classic` or `low_energy` set on the board and the service restarted? `bluetoothctl show` must say *Powered: yes* |

## Sensors

| Problem | Check |
|---|---|
| Sensor is *Faulted* | Its page shows the reason. On the board: `sudo sensbridge-pi sensors` |
| I2C sensor missing | `i2cdetect -y 1` shows the address? Interface enabled? User `sensbridge` in group `i2c`? |
| Values are wrong | Compare byte order, sign, shift and scale with the data sheet |
| *Temporarily unavailable* | The program or microcontroller behind it does not answer; it returns by itself |
| Lower rate than chosen | *Live* shows the measured rate. Android limits rates and may round them |
| Microphone missing | The app lists what Android offers; see *Physical microphones* on the details page. Plugged-in ones need an adapter that supports sound input |
| Microphone does not start | Permission in Android's settings for SensBridge? In use by another app? |
| Microphone *Temporarily unavailable* | A call or another app uses it, or microphones are blocked in Android's quick settings |
| *Android records from another microphone instead* | This phone cannot select it, often while another one runs. Switch the other one off |
| Marked as simulated | It is generated: `simulated = true` or a producer that says so |

## UNO Q

| Problem | Check |
|---|---|
| Permission denied for `arduino-router.sock` | `id sensbridge` lists `arduino-router`? Otherwise run the installer again |
| Board sensors missing | `systemctl status arduino-router`; is the sketch uploaded? |
| *Samples dropped by the microcontroller* | Too much for the serial line: lower rates or fewer inputs |
| I2C or SPI sensor faulted | Wiring, address, and `check_value` in `board_config.h` |

## Recording

| Problem | Check |
|---|---|
| Recording is empty | It stores only what runs: switch on a sensor or the camera |
| It ended by itself | Storage below the limit in the settings |
| `missing` is not zero | Lost on the network before it arrived |
| `dropped` is not zero | The storage was too slow |
| Damaged | *Check for damage* lists the files; the rest can still be exported |

When reporting a problem, include the diagnostics. They contain no readings,
pictures or keys, but device names and addresses.
