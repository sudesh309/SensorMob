# Android phone

Note model, Android version and sensors.

| # | Step | Expected |
|---|---|---|
| 1 | Install, start, refuse all permissions | app usable, says what is missing |
| 2 | Sensor list | agrees with another sensor app |
| 3 | Enable accelerometer, lie the phone flat | about 9.8 m/s² on z |
| 4 | Find and pair a board | listed; code accepted once |
| 5 | Send phone sensors and receive board sensors together | both move live |
| 6 | Camera stream 10 min | picture on the board (`ffplay`), note frame rate, latency, temperature |
| 7 | Recording off: inspect storage | nothing written |
| 8 | Record all modes for 1 min each | verify intact, video plays |
| 9 | Screen off 10 min while recording | no gaps beyond the reported ones |
| 10 | Kill the app while recording, start again | session recovered |
| 11 | Leave Wi-Fi with Bluetooth configured, return | continues over Bluetooth, returns to Wi-Fi |
| 12 | Incoming call, camera used by another app | camera fault shown, recovers |
| 13 | Two boards at once | both live, disconnecting one leaves the other |
| 14 | Android versions: oldest supported, 14, newest | steps 1 to 8 |
| 15 | List of microphones | note all with *Physical microphones*; compare with the phone's data sheet |
| 16 | Each microphone alone: rub or tap at its opening | its level moves most; note any *another microphone instead* |
| 17 | All microphones at once, sent to a board for 10 min | level moves for each; note which ones the phone refuses, and the losses |
| 18 | Listen on the board (`ffplay` on the sound socket) | understandable, no clicks |
| 19 | Record 10 min with a click every minute, export WAV | clicks 60 s apart in the file |
| 20 | USB and Bluetooth headset: plug in and out while running | appears, records, disappears without a crash |
| 21 | Call while a microphone runs; block microphones in quick settings | *Temporarily unavailable*, afterwards sound again |
| 22 | Screen off 10 min with a microphone running | no gaps beyond the reported ones |
| 23 | TalkBack on: pair a board, switch a sensor on, record, stop | possible without looking; every control says what it is and its state |
| 24 | Largest text and display size; dark mode; phone sideways | nothing cut off or out of reach |
| 25 | Refuse the microphone twice, switch it on again | the app offers Android's settings; works after allowing it there |
