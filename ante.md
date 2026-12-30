# Ante spec: Intel Display Controls
<!-- ante-format 3 -->

> Written in Ante for the builder. Conventions:
> - Parts form a tree. `in` names the containing part; `-` means top level.
> - `kind` gives the part's category and, in parentheses, what that category means.
> - Other fields are the author's answers. A missing field is unanswered: choose sensibly and state the choice.
> - `tech.<key>: decide` leaves that technical choice to you.
> - Links read `from -> to: what passes between them`.
> - Flow steps run in listed order. A `question` jumps along its branches; an `end` stops. `by` names the part doing the step.
> - Values are single lines; `\n` is a line break. `[Name]` after an id is a reminder of that part's name.
> - `## Style` is the look of the software; `decide` leaves a value to you.
> - `## Screens` sketches each page on a frame of `frame` pixels: shapes at `x,y` with size `WxH`, later ones drawn on top, a shape inside another listed under it. The sketch is a reference: build the page responsive, as each shape's text and `note` say.
> - In a screen, `-> P5` goes to page P5, or opens it if it is a dialog, sheet or pop-up; `=> P7` sends to part P7; `-> close` closes the dialog it is on.

Status: planned, not built (2026-12-30). The basic method is proven on the target laptop: a matrix set through GNOME's connection changed the saturation visibly, stayed for the whole test and was removed cleanly. CLAUDE.md holds the evidence, the open risks and the reasons behind the plan.

Build order:
1. Prove the open risks with throwaway programs: the service running under systemd with SELinux enforcing, the curve before the matrix, wake and monitor changes, an external monitor. Drop or change what fails, here first.
2. Display service with saturation only, from request to login restore, with unit tests.
3. The remaining color and light settings, then the signal settings with their trial.
4. The app, then the settings owned by GNOME.
5. RPM package that installs with a double click, code review, UX test.

## Overview
A simple desktop app for Linux that offers, per monitor, every picture setting the Intel graphics driver has: saturation, hue, warmth, brightness, contrast, gamma and the signal options of the monitor. It does what Intel's graphics app does on Windows. Changes show at once, survive login, sleep and monitor changes, and can always be undone.

## Style
- theme: both
- background: decide
- surface: decide
- text: decide
- accent: decide
- font: decide
- corners: squircle
- density: comfortable

## Parts
### P1: Computer user
- kind: user (a person or role who uses or is affected by the software; context only, nothing to build)
- in: -
- does: Uses a Linux PC with Intel graphics and GNOME
- wants: The picture settings Intel offers on Windows, such as saturation, in one simple window

### P2: Intel Display Controls
- kind: frontend (the user-facing application: a web app, desktop app or mobile app; its pages go inside it)
- in: -
- does: Shows every picture setting the driver offers for each monitor and changes it at once
- users: The person at the computer
- tech.platform: Linux desktop, GNOME on Wayland
- tech.framework: Rust with GTK 4 and libadwaita

### P3: Main window
- kind: page (one page, screen or window of a frontend)
- in: P2 [Intel Display Controls]
- does: Change the settings of one monitor
- shows: Only the settings this monitor really has, in three groups: Color, Light and Signal. The reason of a failure, only while it lasts
- actions: Pick a monitor, move sliders, pick choices, reset the monitor to normal

### P4: Keep changes
- kind: page (one page, screen or window of a frontend)
- in: P2 [Intel Display Controls]
- does: Protects against a signal setting that leaves the monitor black or unreadable
- shows: The changed setting and the seconds left before it is undone
- actions: Keep it or go back. Doing nothing goes back

### P5: GNOME settings client
- kind: module (a piece of code with one job inside a frontend or backend: a component, library or service class)
- in: P2 [Intel Display Controls]
- does: Reads and changes the settings GNOME owns by asking GNOME: color range, color mode and variable refresh rate
- trigger: The main window opens, a choice is changed, or GNOME reports a monitor change
- result: The value GNOME now uses, or the reason it refused
- tech.language: Rust
- tech.runtime: Inside the app, on the session bus

### P6: Display service
- kind: backend (a server-side application that holds the business logic and serves frontends or other systems through an API)
- in: -
- does: The only part with root rights. Applies the settings GNOME does not manage, keeps them applied and restores them at login
- api: On the system bus: list monitors with their settings, ranges and values; change a setting; change it on trial; keep or undo the trial; reset a monitor. Signals: values changed, a failure began, a failure ended
- tech.language: Rust
- tech.framework: decide
- tech.hosting: systemd system service on the same computer

### P7: Request gate
- kind: module (a piece of code with one job inside a frontend or backend: a component, library or service class)
- in: P6 [Display service]
- does: Accepts requests only from the user of the active local session, and only known settings with values inside the range the driver reports
- trigger: A call on the system bus
- result: A checked request for the keeper, or a refusal with its reason
- tech.language: Rust
- tech.runtime: Display service

### P8: Keeper
- kind: module (a piece of code with one job inside a frontend or backend: a component, library or service class)
- in: P6 [Display service]
- does: Holds the wanted values and makes the screen match them. Reads the hardware once a second and writes only what differs, so login, wake, monitor changes and GNOME setting up the monitors again are all covered; retries failures with growing pauses, and undoes a trial that is not confirmed in 15 seconds
- trigger: A checked request, a change of the active session, the check that runs every second, or a retry that is due
- result: The wanted picture, or a failure with its reason
- tech.language: Rust
- tech.runtime: Display service

### P9: Color math
- kind: module (a piece of code with one job inside a frontend or backend: a component, library or service class)
- in: P6 [Display service]
- does: Turns saturation, hue, warmth and tint into one 3x3 matrix, and brightness, contrast and gamma into one curve
- trigger: The keeper has new wanted values
- result: A matrix and a curve in the form the driver takes. Neutral values give no matrix and no curve
- tech.language: Rust
- tech.runtime: Display service, no side effects

### P10: Driver access
- kind: module (a piece of code with one job inside a frontend or backend: a component, library or service class)
- in: P6 [Display service]
- does: Finds the settings the driver offers, reads them, and changes them through a short-lived copy of the connection GNOME has open. Tests every change with the driver before making it
- trigger: The keeper wants to read or change the hardware
- result: The current values, or the error of the driver in plain words
- tech.language: Rust
- tech.runtime: Display service

### P11: Saved settings
- kind: database (structured persistent data the software stores and queries)
- in: -
- does: The chosen values of every user and monitor
- records: Monitor settings: user, monitor identity (maker, model, serial; the connector when these are missing), setting, value\nOriginal values: monitor identity, connector setting, value before the first change
- lifetime: Until reset, or until the app is removed with its data
- access: Only the display service writes it
- tech.storage: decide

### P12: GNOME
- kind: external (a third-party API or platform the software uses but does not build, such as payments, email, maps, AI or sign-in)
- in: -
- does: Draws the desktop, holds the only connection that may change the display, and manages color range, color mode and variable refresh rate itself
- which: Mutter in GNOME Shell 51 on Wayland, org.gnome.Mutter.DisplayConfig on the session bus
- account: No
- tech.api: D-Bus, and a copy of its open driver connection

### P13: systemd-logind
- kind: external (a third-party API or platform the software uses but does not build, such as payments, email, maps, AI or sign-in)
- in: -
- does: Tells which user session is active
- which: org.freedesktop.login1 on the system bus
- account: No
- tech.api: D-Bus

### P14: Intel graphics
- kind: device (hardware the software runs on or talks to)
- in: -
- does: The graphics chip and its driver, which change the picture on its way to the monitor
- needs: A color matrix (CTM), a curve before it (DEGAMMA_LUT) and the connector settings; each one is optional and its control is left out when it is missing
- tech.model: Linux DRM/KMS with i915 or xe; first target is Alder Lake-P UHD Graphics [8086:46a3]

## Links
- L1: P1 [Computer user] -> P2 [Intel Display Controls]: changes picture settings
- L2: P2 [Intel Display Controls] -> P6 [Display service]: asks for monitors and their settings, sends new values, keeps or undoes a trial, resets
- L3: P6 [Display service] -> P2 [Intel Display Controls]: changed values, and the start and end of a failure
- L4: P2 [Intel Display Controls] -> P12 [GNOME]: reads and sets color range, color mode and variable refresh rate
- L5: P6 [Display service] -> P11 [Saved settings]: saves and loads the wanted values
- L6: P6 [Display service] -> P12 [GNOME]: copies its driver connection for one change, then closes the copy
- L7: P13 [systemd-logind] -> P6 [Display service]: which session is active, and of which user
- L8: P6 [Display service] -> P14 [Intel graphics]: reads the offered settings, tests and applies matrix, curve and connector values
- L9: P3 [Main window] -> P5 [GNOME settings client]: reads and changes the settings GNOME owns
- L10: P7 [Request gate] -> P8 [Keeper]: checked requests
- L11: P8 [Keeper] -> P9 [Color math]: wanted color and light values, answered with a matrix and a curve
- L12: P8 [Keeper] -> P10 [Driver access]: values to read, test and apply

## Screens
> - rect: a box: an area of the page or a control in it; its text and note say which
> - text: text as it reads on the page; its note says what it is, such as a title, a label or a paragraph

### P3: Main window
- entry: yes
- frame: 520x1028
- E1 rect 0,0 520x48 | fill: surface | note: header bar with the window buttons of the system
  - E2 rect 12,8 220x32: "Built-in display" | round: 8 | note: monitor chooser; plain text while there is only one monitor
  - E3 rect 340,8 72x32: "Reset" => P6 [Display service] | round: 8 | note: sets everything on this monitor back to normal, the settings GNOME owns through P5; not clickable while everything is normal
- E4 rect 16,60 488x56 | round: 12 | fill: surface | note: problem banner; takes no space unless something fails; disappears by itself when it works again
  - E5 text 32,78 456x20: "Saturation could not be applied" | note: what failed and why; wraps
- E6 text 28,128 200x20: "Color" | note: group title
- E7 rect 16,156 488x192 | round: 12 | fill: surface | note: Color sliders; each changes the picture while it is dragged; one scroll notch or arrow key is one step
  - E8 text 32,170 110x20: "Saturation" | note: label
  - E9 rect 150,172 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: 0 to 200%, normal 100; 0 is black and white
  - E10 text 436,170 56x20: "100%" | note: current value
  - E11 text 32,218 110x20: "Hue" | note: label
  - E12 rect 150,220 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: -180 to 180, normal 0
  - E13 text 436,218 56x20: "0°" | note: current value
  - E14 text 32,266 110x20: "Warmth" | note: label
  - E15 rect 150,268 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: cool to warm, 10000 to 3000 K, normal 6500; adds to Night Light
  - E16 text 436,266 56x20: "6500 K" | note: current value
  - E17 text 32,314 110x20: "Tint" | note: label
  - E18 rect 150,316 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: green to magenta, -100 to 100, normal 0
  - E19 text 436,314 56x20: "0" | note: current value
- E20 text 28,364 200x20: "Light" | note: group title
- E21 rect 16,392 488x144 | round: 12 | fill: surface | note: Light sliders; left out when the curve before the matrix proves unusable
  - E22 text 32,406 110x20: "Brightness" | note: label
  - E23 rect 150,408 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: -50 to 50, normal 0; never dark enough to lose the window
  - E24 text 436,406 56x20: "0" | note: current value
  - E25 text 32,454 110x20: "Contrast" | note: label
  - E26 rect 150,456 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: 50 to 150%, normal 100
  - E27 text 436,454 56x20: "100%" | note: current value
  - E28 text 32,502 110x20: "Gamma" | note: label
  - E29 rect 150,504 270x16 => P6 [Display service] | round: 8 | fill: accent | note: slider: 0.5 to 2.0, normal 1.0
  - E30 text 436,502 56x20: "1.0" | note: current value
- E31 text 28,552 200x20: "Signal" | note: group title
- E32 rect 16,580 488x432 | round: 12 | fill: surface | note: Choices sent to the monitor; a row exists only when this monitor has the setting; the built-in display has the first four and possibly the fifth
  - E33 text 32,594 200x20: "Color range" | note: label
  - E34 rect 300,588 188x32: "Automatic" => P5 [GNOME settings client] | round: 8 | note: choice: automatic, full or limited; set through GNOME, which asks for confirmation itself
  - E35 text 32,642 200x20: "Color depth limit" | note: label
  - E36 rect 300,636 188x32: "12 bit" -> P4 [Keep changes] | round: 8 | note: choice: the steps the driver reports, 6 to 12 bit
  - E37 text 32,690 200x20: "Scaling" | note: label
  - E38 rect 300,684 188x32: "Keep proportions" -> P4 [Keep changes] | round: 8 | note: choice: fill, center or keep proportions; for resolutions below that of the panel
  - E39 text 32,738 200x20: "Scaling filter" | note: label
  - E40 rect 300,732 188x32: "Smooth" => P6 [Display service] | round: 8 | note: choice: smooth or sharp pixels
  - E41 text 32,786 200x20: "Color mode" | note: label
  - E42 rect 300,780 188x32: "Standard" => P5 [GNOME settings client] | round: 8 | note: choice: the modes GNOME reports, HDR included; set through GNOME, which asks for confirmation itself
  - E43 text 32,834 200x20: "Variable refresh rate" | note: label
  - E44 rect 300,828 188x32: "Off" => P5 [GNOME settings client] | round: 8 | note: choice: only on capable monitors; set through GNOME, which asks for confirmation itself
  - E45 text 32,882 200x20: "Aspect ratio" | note: label
  - E46 rect 300,876 188x32: "Automatic" -> P4 [Keep changes] | round: 8 | note: choice: HDMI only
  - E47 text 32,930 200x20: "Content type" | note: label
  - E48 rect 300,924 188x32: "None" => P6 [Display service] | round: 8 | note: choice: HDMI only: none, graphics, photo, cinema or game
  - E49 text 32,978 200x20: "Sound over HDMI" | note: label
  - E50 rect 300,972 188x32: "Automatic" -> P4 [Keep changes] | round: 8 | note: choice: HDMI and DisplayPort: automatic, on or off

### P4: Keep changes
- variant: dialog
- frame: 400x192
- E51 text 24,24 352x28: "Keep this change?" | note: title
- E52 text 24,64 352x40: "Scaling: Center\nGoing back in 15 seconds" | note: the changed setting and a live countdown; the countdown runs in the display service, so it works even if the app is closed or unreadable
- E53 rect 24,128 168x40: "Go back" -> close | round: 10 | note: undoes the change; also what Escape and closing do; has the focus
- E54 rect 208,128 168x40: "Keep" -> close | round: 10 | fill: accent | note: keeps and saves the change

## Flows
### F1: Change a color or light setting
- S1 step by P3 [Main window]: The user drags a slider; the app sends the newest value, at most once per frame, and drops older ones
- S2 step by P7 [Request gate]: Checks the caller, the setting and the range
- S3 step by P9 [Color math]: Calculates the matrix and the curve
- S4 step by P10 [Driver access]: Copies GNOME's connection, tests the values with the driver, applies them and closes the copy
- S5 question by P8 [Keeper]: Did the driver accept them?
  - "yes" -> S6
  - "no" -> S7
- S6 step by P11 [Saved settings]: Saves the values once the slider rests
- S8 end: The picture shows the new setting
- S7 step by P8 [Keeper]: Reports the reason to the app and retries with growing pauses, at once when the session or a monitor changes
- S9 end: The banner shows the reason until a retry succeeds, then disappears

### F2: Change a signal setting that could lose the picture
- S10 step by P3 [Main window]: The user picks another choice; the row takes no more input until this is settled
- S11 step by P8 [Keeper]: Applies it on trial and starts 15 seconds
- S12 question by P4 [Keep changes]: Does the user keep it in time?
  - "yes" -> S13
  - "no" -> S15
- S13 step by P11 [Saved settings]: Saves it
- S14 end: The new choice stays
- S15 step by P8 [Keeper]: Puts the earlier value back
- S16 end: The monitor is as it was before

### F3: Change a setting GNOME owns
- S17 step by P3 [Main window]: The user picks another color range, color mode or variable refresh rate
- S18 step by P5 [GNOME settings client]: Reads GNOME's current monitor layout, changes only this value in it and asks GNOME to apply it permanently
- S19 question by P12 [GNOME]: Does GNOME accept it, and does the user confirm it in GNOME's own dialog?
  - "yes" -> S20
  - "no" -> S21
- S20 end: GNOME stores the value and keeps it applied; the app shows it
- S21 end: The app shows the value GNOME went back to, and the reason if GNOME refused

### F4: Login, wake, a monitor change, or GNOME clears the picture
- S22 step by P8 [Keeper]: Once a second, and at once when the active session changes, looks at the session and the monitors. This also notices a matrix that GNOME removed, for example after a new resolution or color range
- S23 question by P8 [Keeper]: Is the active session a GNOME session on Intel graphics?
  - "yes" -> S24
  - "no" -> S27
- S24 step by P11 [Saved settings]: Gives the values saved for this user and each connected monitor
- S25 step by P10 [Driver access]: Reads what is applied, and writes only what differs; when it keeps being undone, the pauses grow
- S26 end: Every monitor has its saved picture
- S27 end: Nothing is changed, and the app says why if it is open

### F5: Reset a monitor
- S28 step by P3 [Main window]: The user clicks Reset
- S29 step by P8 [Keeper]: Removes matrix and curve, and sets its connector values back to what they were before the first change
- S30 step by P11 [Saved settings]: Deletes the saved values of this monitor
- S32 question by P5 [GNOME settings client]: Is a setting GNOME owns changed from its normal value?
  - "yes" -> S33
  - "no" -> S31
- S33 step by P5 [GNOME settings client]: Asks GNOME to set all of them back in one change; GNOME asks for confirmation itself
- S34 question by P12 [GNOME]: Does the user confirm it?
  - "yes" -> S31
  - "no" -> S35
- S31 end: The monitor looks as it does without the app
- S35 end: The color and light settings are normal; the rows GNOME owns show the values it went back to

<!-- ante-layout {"P1":[0,0],"P10":[920,220],"P11":[920,220],"P12":[460,-220],"P13":[460,220],"P14":[1380,0],"P2":[460,0],"P3":[0,0],"P4":[0,220],"P5":[460,0],"P6":[920,0],"P7":[0,0],"P8":[460,0],"P9":[920,0]} -->
