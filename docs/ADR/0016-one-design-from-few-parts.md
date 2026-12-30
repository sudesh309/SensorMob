# 16. One design from few parts

Status: accepted

**Context.** The first version of the app was built function by function. Everything was a grey card with a table, the state of a connection was one word among many, *Back* was text, and colours came half from the app and half from Material's defaults. Some pages contradicted what ran: a microphone that was only being sent showed its switch as off.

**Decision.** All pages are built from the parts in `Parts.kt`, following Material 3. A row either switches, leads on, or does something, and looks accordingly. States are chips with a symbol and a word. Both colour schemes are complete and made from the blue of the icon; one test calculates the contrast of the pairs of text and background colour (WCAG 2.2, AA), another lets Google's accessibility checks measure it on every page in the emulator. A switch shows whether the sensor runs, for whatever reason, and off ends all of them. Of recording modes that store the same, one is offered.

**Alternatives.** Colours taken from the phone's wallpaper would fit the phone, but red for recording and green for connected could then not be relied on. Material's adaptive navigation library does what twenty lines do here, for another dependency. Google no longer recommends its large icon library; the few symbols needed are files.

**Consequences.** New pages look right without effort. All texts are in English and in the code; other languages would need them moved to resources first.
