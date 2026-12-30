# Intel Display Controls

Shared context for every session working on this project. The owner's global rules (`~/.claude/CLAUDE.md`) apply on top of this file.

## What it is

A desktop app for GNOME on Wayland that offers every picture setting the Intel graphics driver has, per monitor: saturation, hue, warmth, light and signal settings. It replaces what the owner used in Intel's graphics app on Windows; saturation is the setting they missed. `ante.md` is the plan and the spec.

**State:** built, and confirmed by the owner on their laptop with its built-in panel (2026-12-30). Public on GitHub: https://github.com/Overhypedcat/intel-display-controls. Commits use GitHub's private address (`git config user.email` of this repository), not the global one; set it again in a new clone.

## Build, test, install

- Unit tests: `cargo test`. The keeper runs against a pretend computer (`service/src/keeper_tests.rs`), no display is touched.
- Package: `./packaging/build-rpm.sh` puts the RPM into `dist/`. Install it with `sudo dnf install ./dist/*.rpm` (`reinstall` for the same version). Installing enables and starts the service. The script fails if the package would contain paths of the computer it is built on.
- Release: raise `Version` in the spec and in `Cargo.toml`, build, then `gh release create v<version>` with the package attached as `intel-display-controls.rpm`. The name must stay without a version, because the README links to `releases/latest/download/`.
- Log of the service: `journalctl -u intel-display-controls`. The app writes to stderr, so to the user journal when started from the desktop.
- UI tests without touching the owner's desktop: run `gnome-shell --headless --unsafe-mode --virtual-monitor 1280x900 --no-x11 --wayland-display <name>` with its own `HOME`, `XDG_RUNTIME_DIR` and `dbus-daemon`, and give the app two more private buses with a pretend service and a pretend `org.gnome.Mutter.DisplayConfig`. Real input goes through `org.gnome.Mutter.RemoteDesktop` with a `ScreenCast` stream (needs `pipewire` in that session); turn off hot corners, and send one warm-up motion and key first, the first event of each new device is lost. Set `gtk-font-name=Adwaita Sans 11` in the `gtk-4.0/settings.ini` of that `HOME`: with the fallback font GTK leaves dotted traces of moved text, which do not appear with the real one.

## Architecture

- `core/`: `settings.rs` (every setting, range and name), `color.rs` (matrix and curve), `message.rs` (D-Bus types).
- `service/`: `keeper.rs` is the state machine and the gate: every request and every check goes through it on one thread. `driver.rs` is the only code that touches the hardware, `session.rs` asks logind, `store.rs` saves, `bus.rs` is the D-Bus interface.
- `app/`: `window.rs` (window, trial dialog, sending), `row.rs` (slider and choice), `gnome.rs` (settings GNOME owns), `service.rs` (client).
- The service checks once a second instead of listening to events: nothing announces reliably that GNOME cleared the matrix. It sleeps completely while nothing is changed on any monitor.
- A monitor without a serial number always has its connector in its id (`LGD-0739-00000000@eDP-1`), so the id never depends on which other monitors are connected.
- After an update of GNOME Shell the running one shows up as `/usr/bin/gnome-shell (deleted)`; `driver.rs` accepts that.
- Driver values travel as `f64`. Convert them with their sign (`to_message`, `from_message`): the sound setting uses -2 and -1.
- The slider for warmth runs backwards (`Slider::mirror`): warm is on the right, and has fewer kelvins.
- The wheel changes a slider only if the pointer moved since the page last scrolled (`page_moving`); otherwise scrolling the page would change whatever slider arrives under the pointer.
- `originals` in the settings file holds connector values from before the first change and is written before a trial starts, so a crash in a trial still goes back.

## Decisions by the owner

- An app with a simple GUI, not a GNOME extension.
- It offers everything the driver offers, including the settings GNOME already uses.
- Lower Brightness (`~/Projects/lower_brightness`) must not be changed. The two must work side by side.
- The repository is public since the owner confirmed on 2026-12-30 that the app works. Pushing later changes is their decision.

## Design decisions made while planning

These are proposals the owner has not commented on; change them for a good reason.

- **Two programs:** a GTK 4 app without root rights, and a small Rust service with them. The service also restores the settings at login, so the app need not run.
- **Matrix (`CTM`):** saturation, hue, warmth and tint. There are no separate red, green and blue sliders: warmth and tint already cover white balance.
- **Curve before the matrix (`DEGAMMA_LUT`):** brightness, contrast and gamma. `GAMMA_LUT` is left alone, because GNOME, Night Light and Lower Brightness use it.
- **Color range, color mode, variable refresh rate:** set through GNOME, never directly (see below).
- **Trial of 15 seconds** for direct changes that can lose the picture. GNOME asks for confirmation itself for permanent changes made through it, so the app adds no second dialog there.
- **Not a Flatpak:** the root service has to be installed on the system, so the plan is an RPM.

### Driver settings deliberately left out

| Setting | Reason |
|---|---|
| `Colorspace`, `HDR_OUTPUT_METADATA` | They tell the monitor how to read the picture, so they must match what GNOME draws. They follow the color mode |
| `Content Protection`, `HDCP Content Type` | Copy protection, requested by video players; no picture setting |
| `BACKGROUND_COLOR` | Only visible where nothing is drawn; GNOME fills the screen |
| All plane settings | Part of how GNOME draws its frames |
| `DPMS`, `link-status`, `ACTIVE`, `MODE_ID`, `CRTC_ID` and similar | Running the display, not picture settings |

## How the driver is reached

Only the DRM master may change display settings, and that is GNOME Shell. The service copies GNOME Shell's open file descriptor for `/dev/dri/cardN`; the copy shares its master status.

1. Find the `gnome-shell` process of the active session, and check its user and executable.
2. `pidfd_open(pid)`, then `pidfd_getfd(pidfd, n, 0)` for each entry in `/proc/<pid>/fd` whose device number is that of the card.
3. Keep the one for which `drmIsMaster()` is true, close the others.
4. Create a property blob, set the property, destroy the own blob handle, **close the copy**.

- Never hold the copy longer than one change. It is the same open file as GNOME's, so holding it could keep the display claimed after GNOME exits.
- Matrix blob: `struct drm_color_ctm`, nine `u64`, row by row, sign-magnitude S31.32 (bit 63 is the sign, not two's complement). Blob 0 means no matrix.
- Saturation `s`: `m[row][col] = (1 - s) * L[col] + (s if row == col else 0)`, with `L = 0.2126, 0.7152, 0.0722`.
- Reading settings needs no root and no master: open the card and set client capability 3 (atomic), and 2 (universal planes) for planes.

### Proven on 2026-12-30 on the owner's laptop

- As root through `sudo`: the driver accepted saturation 1.6, 1.8 and 0 (black and white) through `drmModeObjectSetProperty`. The matrix stayed for the full 10 seconds, and setting 0 restored the picture. No related log messages; GNOME kept running. The owner saw the change on the screen.
- Without root, `pidfd_getfd` fails with "Operation not permitted" (`kernel.yama.ptrace_scope` is 1). That is why the service needs root; look at `CAP_SYS_PTRACE` to limit it.

- From a systemd service with SELinux enforcing (`unconfined_service_t`), with only `CAP_SYS_PTRACE` and `CAP_DAC_READ_SEARCH`. Without the second, `/proc/<pid>/fd` of the user cannot be listed.
- `DEGAMMA_LUT` works. A falling curve and unequal channels are refused with `EINVAL`.
- 91 matrix changes in 3 seconds without one `EBUSY`; a blocking commit takes about 29 ms (two frames).
- `max bpc` needs `ALLOW_MODESET` and takes about a second; `scaling mode` and `SCALING_FILTER` pass the driver's test without it.
- A color range changed through GNOME does clear the matrix, and the service restores it within a second.

Never open `/dev/dri/cardN` while no program is its master: the opener becomes the master and locks GNOME out. `driver.rs` opens it only after it has found GNOME's master connection.

### Not proven yet

- External monitors, their settings (aspect ratio, content type, audio) and variable refresh rate: no such monitor was connected.
- Sleep and wake, Night Light fading and Lower Brightness at the same time.
- The `xe` driver, and a second graphics card.

## How GNOME treats settings changed from outside

Read in the source of Mutter 51.2 (`src/backends/native`). **It does not adopt them.** It keeps its own values and writes those.

- `CTM`: with a gamma table available, GNOME never puts anything in the matrix, Night Light included. But it sends its own empty matrix when it sets up the monitors and when the session resumes (`meta_onscreen_native_invalidate`), which removes ours. Apply ours again afterwards.
- `DEGAMMA_LUT`: GNOME reads it. The function that would write it has no caller.
- `Broadcast RGB`, `max bpc`, `Colorspace`, HDR metadata: written at every mode set. When GNOME re-reads the hardware and finds a different value, it rebuilds the whole monitor setup.
- A different `CTM` or curve found that way only makes it send `MonitorsChanged`. Do not answer that signal with an unconditional write, or the two may keep triggering each other: read first, and write only what differs.
- `ApplyMonitorsConfig` on `org.gnome.Mutter.DisplayConfig` accepts `color-mode`, `rgb-range` and `underscanning` per monitor and stores them. It replaces the whole layout: start from `GetCurrentState` and change one value. Variable refresh rate is a mode of its own, with the id of the fixed one plus `+vrr`. `rgb-range`: 1 automatic, 2 full, 3 limited; `color-mode`: 0 default, 1 BT.2100 (HDR), 2 SDR native.
- `max bpc` cannot be set that way, only through `maxbpc` in `monitors.xml`. GNOME writes it only if it is configured there. The service sets it directly.
- `scaling mode`, `SCALING_FILTER`, `content type`, `aspect ratio` and `audio` are not written by GNOME.
- `SetOutputCTM` on the same interface reports success but does nothing on Wayland.
- Screenshots do not show the matrix; judge the result by eye or by reading `CTM` back.

## What this laptop's driver offers

Acer Aspire A515-57, Alder Lake-P UHD Graphics `[8086:46a3]`, `i915`, `/dev/dri/card1`, built-in panel eDP-1 at 1920x1080. Object numbers change between boots; find settings by name.

| Where | Setting | Values |
|---|---|---|
| CRTC | `CTM` | 3x3 matrix |
| CRTC | `DEGAMMA_LUT` | 129 entries |
| CRTC | `GAMMA_LUT` | 1024 entries, used by GNOME |
| CRTC | `SCALING_FILTER` | Default, Nearest Neighbor |
| CRTC | `VRR_ENABLED` | the built-in panel reports it is not capable |
| Built-in | `Broadcast RGB` | Automatic, Full, Limited 16:235 |
| Built-in | `max bpc` | 6 to 12 |
| Built-in | `scaling mode` | Full, Center, Full aspect |
| HDMI | `max bpc` | 8 to 12 |
| HDMI | `content type` | No Data, Graphics, Photo, Cinema, Game |
| HDMI | `aspect ratio` | Automatic, 4:3, 16:9 |
| HDMI, DisplayPort | `audio` | force-dvi, off, auto, on |
| HDMI, DisplayPort | `Broadcast RGB` | as on the built-in panel |

Read the offered settings and ranges at run time; this table is only a reference.

## Environment

- Fedora 45, GNOME Shell and Mutter 51.2 on Wayland, kernel 7.3, SELinux enforcing, Rust 1.100, GTK 4.24, libadwaita 1.10.
- `rpm-build` pulls in `yama-ptrace-enable` through a weak dependency of `elfutils`. It sets `kernel.yama.ptrace_scope` to 0 for the whole computer. Remove it and set the value back to 1.
- zbus 6 has no blocking interface; the service uses `zbus::block_on`.
- Tests on the real screen: tell the owner first, limit the time, and restore the picture in a `finally` step. A mistake here can end the desktop session.

## Rejected alternatives

- **Saturation Extension** (extensions.gnome.org, 8148): a shader inside GNOME. Its author reports problems with screenshots, and it needs an update for every GNOME version. It is the fallback if the driver method fails.
- **Changing Mutter:** cleanest, but it has to be rebuilt with every update.
- **A color profile (ICC):** covers warmth, but works through the gamma table, which cannot mix channels, so no saturation.

## Checking `ante.md`

Follow `~/Projects/ante/docs/ante-for-agents.md` and verify with Ante's own parser after every change.
