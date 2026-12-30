# Intel Display Controls

A small desktop app for GNOME on Wayland that changes the picture of each monitor connected to Intel graphics.

## Features

- **Color:** saturation (from black and white to double), hue, warmth and tint.
- **Light:** brightness, contrast and gamma.
- **Signal:** color range, color depth limit, scaling, scaling filter, color mode (HDR included), variable refresh rate, aspect ratio, content type and sound over HDMI. Only the settings a monitor really has are shown.
- Every monitor has its own settings. They show at once and return after login, sleep and monitor changes.
- A change that could leave a monitor black goes back by itself after 15 seconds unless it is confirmed.
- One click sets a monitor back to normal.
- Works next to Night Light, because it does not use the gamma table GNOME writes.

## How it works

Two programs written in Rust share the work:

- **The app** (`app/`, GTK 4 and libadwaita) is the window. It has no special rights. Color range, color mode and variable refresh rate belong to GNOME, so the app asks GNOME to change them.
- **The display service** (`service/`) is a systemd service that talks to the app over D-Bus and keeps the other settings applied. It answers only the user whose session is on the screen.
- `core/` holds what both need: the settings, the color math and the messages.

On Wayland only GNOME Shell may change the display. For each change, the service takes a short-lived copy of the connection GNOME Shell has open to the graphics driver (`pidfd_getfd`), checks the change with the driver, applies it and closes the copy. Saturation, hue, warmth and tint become one color matrix (`CTM`); brightness, contrast and gamma become a curve before it (`DEGAMMA_LUT`). GNOME removes the matrix whenever it sets up the monitors, so the service compares the hardware with the wanted values once a second and writes only what differs.

The service needs root because of that copy. It runs with two capabilities (`CAP_SYS_PTRACE`, `CAP_DAC_READ_SEARCH`), without network and with a read-only system. Settings are stored in `/var/lib/intel-display-controls/settings.json`.

## Installation

Needs Fedora 45 with GNOME on Wayland, and Intel graphics with the `i915` or `xe` driver.

Download [intel-display-controls.rpm](https://github.com/Overhypedcat/intel-display-controls/releases/latest/download/intel-display-controls.rpm) and open it with a double click, or run:

```sh
sudo dnf install https://github.com/Overhypedcat/intel-display-controls/releases/latest/download/intel-display-controls.rpm
```

The app appears as "Intel Display Controls". It works at once, without a restart.

### Build it yourself

```sh
git clone https://github.com/Overhypedcat/intel-display-controls.git
cd intel-display-controls
sudo dnf install --setopt=install_weak_deps=False cargo gcc gtk4-devel libadwaita-devel rpm-build desktop-file-utils systemd-rpm-macros
./packaging/build-rpm.sh
sudo dnf install ./dist/*.rpm
```

Run the tests with `cargo test`.

What the service does and why something failed is in its log: `journalctl -u intel-display-controls`.

## Notes

- Tested with GNOME 51 on Fedora 45 and Alder Lake graphics (`i915`) with a built-in panel and an external monitor. The `xe` driver is not tested yet.
- Screenshots do not show the changed colors, because they are applied after GNOME has drawn the picture.
- Reset the monitors before removing the package. Otherwise the last picture stays until the next login.
- Removing the package also deletes the saved settings.
