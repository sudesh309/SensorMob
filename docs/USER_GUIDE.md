# User guide

SensBridge connects your phone with Raspberry Pis and Arduino UNO Qs. Sensors go
in both directions, camera and microphones go to the boards, and you can record.

Three things are independent of each other: whether a sensor **runs**, whether it
is **sent**, and whether it is **recorded**.

## Connect a board

1. Install the software on the board ([DEPLOYMENT_GUIDE.md](DEPLOYMENT_GUIDE.md)).
2. In the app: *Home*, *Find a device*, *Search*. If nothing appears, enter the
   address below.
3. On the board, run `sudo sensbridge-pi pair` (on a UNO Q `sensbridge-unoq`).
4. Choose *Pair* and type the code. It works once.

The app reconnects by itself from now on. In the device's page you choose
between Wi-Fi, Bluetooth and automatic, and can add Bluetooth later.

## Receive sensors of a board

*Devices*, the device, *Sensors of this device*: switch on what you want. *Live*
shows the values. Several boards can be connected at once.

## Send phone sensors

Open the device's page and switch them on under *Sent from this phone*. Android
asks for permission when you choose the location or a microphone. *Sensors and
microphones* on the home page is for using a sensor only on the phone and for
choosing its rate.

## Microphones

*Home*, *Sensors and microphones*: the microphones are at the top, each with its
own switch. Microphones that you plug in, or in a connected Bluetooth headset,
appear by themselves. While one is on, you see how loud it is.

- **To a board**: device page, *Sent from this phone*, one switch for each
  microphone. This needs Wi-Fi or Bluetooth Classic.
- **Rate**: *Details and rate*. 16000 Hz is enough for speech; 44100 or 48000 Hz
  is better for music and noise, and three times as much data.
- **Record and listen**: like a sensor. The page of a recording plays the sound
  and shares it as WAV.

*Physical microphones* on the details page tells what is inside: many phones
combine several microphones into one or two that apps can use. Whether several
microphones deliver at the same time depends on the phone. If Android takes
another one than you chose, or silences it because of a call, the app says so.

*Disconnect* on a device's page also ends everything sent to that device.

## Camera

*Home*, *Camera*: choose camera, size, frame rate and bitrate, start it, then
switch on the devices that receive it. Hold the phone the way you want the
picture before you start. Video needs Wi-Fi. When the connection is weak, the
bitrate goes down by itself.

## Record

*Record*, *Start recording*. This stores what is running and switches nothing
on. Choose beforehand:

- **What to store**: this phone, received data, both, only sensors and sound,
  only the camera, everything, or selected streams.
- **From which devices**: without a choice, all.

After stopping, the app reads the recording back and says whether it is intact.
*Recordings* lists everything; there you can check, play, export and delete.
CSV files open in any spreadsheet, video and WAV files in any player.

Recording is off after every start of the app.

A board can also record by itself, even while the phone is away: device page,
*Recording on the device*. Those files stay on the board.

## What the figures mean

| Figure | Meaning |
|---|---|
| Good | loss up to 1 %, round trip up to 150 ms, send queue up to 40 % |
| Fair | loss up to 5 %, round trip up to 500 ms, send queue up to 80 % |
| Poor | worse than that |
| Delay of readings | from measuring to arriving, including an uncertainty |
| simulated | generated, not measured |

## Settings

- *Lowest delay for sensors*: lost readings are not repeated.
- *Group readings to save battery*: the phone wakes up less often; values come
  up to half a second later.
- *Storage to keep free*, and whether video or the whole recording ends first.

Problems: [TROUBLESHOOTING.md](TROUBLESHOOTING.md).
