# User guide

SensBridge connects your phone with Raspberry Pis and Arduino UNO Qs. Sensors go
in both directions, camera and microphones go to the boards, and you can record.

Three things are independent of each other: whether a sensor **runs**, whether it
is **sent**, and whether it is **recorded**.

## The pages

| Tab | What is there |
|---|---|
| Home | start and stop a recording, this phone's sensors and camera, your devices, *Stop everything* |
| Devices | paired devices, connect and disconnect, *Add a device* |
| Live | a chart of everything that runs now; touch a chart to read a value |
| Record | what to store, *Earlier recordings* |
| Settings | light or dark, saving battery, storage, security, diagnostics |

In a list of sensors the switch turns one on or off; its name leads to the chart,
the rate and details. While a recording runs, a red bar on every page shows its
time and *Stop recording*. A second tap on a tab leads to its first page.

## Connect a board

1. Install the software on the board ([DEPLOYMENT_GUIDE.md](DEPLOYMENT_GUIDE.md)).
2. In the app: *Devices*, *Add a device*. The app searches the network at once.
   Tap the board; if it does not appear, enter its address below.
3. On the board, run `sudo sensbridge-pi pair` (on a UNO Q `sudo sensbridge-unoq pair`).
4. Type the code and choose *Pair*. It works once.

The app reconnects by itself from now on. On the device's page, *Ways to
connect*, you choose between Wi-Fi, Bluetooth and automatic, and can add
Bluetooth later.

## Receive sensors of a board

*Devices*, the device, *Sensors of this device*: switch on what you want. *Live*
shows the values. Several boards can be connected at once.

## Send phone sensors

Open the device's page and switch them on under *Sent from this phone*. Android
asks for permission when you choose the location or a microphone. *Sensors and
microphones* on the home page is for using a sensor only on the phone and for
choosing its rate. A sensor that is being sent is shown as on there, too, with
the device that gets it; switching it off there also ends the sending.

If you refused a permission twice, Android no longer asks. The app then offers to
open Android's settings, where you can allow it under *Permissions*.

## Microphones

*Home*, *Sensors and microphones*: the microphones are at the top, each with its
own switch. Microphones that you plug in, or in a connected Bluetooth headset,
appear by themselves. While one is on, you see how loud it is.

- **To a board**: device page, *Sent from this phone*, one switch for each
  microphone. This needs Wi-Fi or Bluetooth Classic.
- **Rate**: tap the name of the microphone. 16 kHz is enough for speech; 44.1 or
  48 kHz is better for music and noise, and three times as much data.
- **Record and listen**: like a sensor. The page of a recording plays the sound
  and shares it as WAV.

*Physical microphones* on the same page tells what is inside: many phones
combine several microphones into one or two that apps can use. Whether several
microphones deliver at the same time depends on the phone. If Android takes
another one than you chose, or silences it because of a call, the app says so.

*Disconnect* on a device's page also ends everything sent to that device.

## Camera

*Home*, *Camera*: choose camera, resolution, pictures per second and data rate, start it, then
switch on the devices that receive it. Hold the phone the way you want the
picture before you start. Video needs Wi-Fi. When the connection is weak, the
data rate goes down by itself.

## Record

*Start recording*, on *Home* or *Record*. This stores what is running and switches
nothing on. On *Record* you can choose beforehand (*Home* stores everything):

- **What to store**: everything, this phone, received data, only sensors and
  sound, only the camera, or selected streams.
- **From which devices**: without a choice, all.

After stopping, the app reads the recording back and says whether it is intact.
*Earlier recordings* lists everything; there you can check, play, share and delete.
CSV files open in any spreadsheet, video and WAV files in any player.

Recording is off after every start of the app.

A board can also record by itself, even while the phone is away: device page,
*Recording on the device*. Those files stay on the board.

## What the figures mean

| Figure | Meaning |
|---|---|
| Connected (good) | loss up to 1 %, round trip up to 150 ms, send queue up to 40 % |
| Fair connection | loss up to 5 %, round trip up to 500 ms, send queue up to 80 % |
| Poor connection | worse than that |
| Delay of readings | from measuring to arriving, including an uncertainty |
| Simulated | generated, not measured |

## Settings

- *Appearance*: light, dark, or as the phone.
- *Lowest delay*: lost readings are not repeated.
- *Group readings to save battery*: the phone wakes up less often; values come
  up to half a second later.
- *Storage to keep free*, and whether video or the whole recording ends first.

Problems: [TROUBLESHOOTING.md](TROUBLESHOOTING.md).
