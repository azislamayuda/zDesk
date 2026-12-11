<img src="icon/zdesk.svg" alt="zDesk icon" width="64" height="64">

# zDesk

zDesk is a lightweight desktop widget for Ubuntu GNOME, similar to Conky, written in Rust. It draws on the desktop through XWayland and shows:

- a digital clock (24-hour or 12-hour)
- weekday labels with a dot for the current day
- a greeting that changes with the time of day
- circular CPU usage, CPU temperature and RAM usage rings, which you can hide

The widget is a small native process with transparent, click-through windows on every monitor. A separate GTK4/libadwaita app, **zDesk Settings**, edits the configuration and controls autostart. GTK is never loaded into the widget itself.

**Version:** 0.1.7 · **Author:** Azis Lamayuda · **License:** [MIT](LICENSE) · **History:** [CHANGELOG.md](CHANGELOG.md)

## Requirements

zDesk 0.1.7 was tested on:

- Ubuntu 26.04.1 LTS
- GNOME Shell 50.1, Wayland session with XWayland

Other distributions, desktops and compositors have not been tested.

To build it you need:

- Rust 1.88 or newer, with Cargo (tested with Rust 1.100.1)
- `build-essential` and `pkg-config`
- for zDesk Settings: GTK 4 and **libadwaita 1.9 or newer** development files (`settings/Cargo.toml` enables the libadwaita `v1_9` feature; tested with GTK 4.22.4 and libadwaita 1.9.1)
- the font files named in the configuration (see step 2 below)

## Installation

Run every command as your normal user. **Do not use `sudo`** with the zDesk scripts; they install into your home directory.

### 1. Install the build packages

```bash
sudo apt update
```

```bash
sudo apt install build-essential pkg-config git curl libgtk-4-dev libadwaita-1-dev
```

If Rust is not installed yet, install it with rustup and open a new terminal afterwards:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Check the versions:

```bash
cargo --version
```

```bash
pkg-config --modversion libadwaita-1
```

Expected: a Cargo version, and a libadwaita version of `1.9` or higher. If libadwaita is older than 1.9, zDesk Settings will not build on this Ubuntu release.

### 2. Install the fonts

Fonts are not bundled. The default configuration reads these exact paths:

| Used for | Path in `config/default.toml` |
| --- | --- |
| Clock | `~/.local/share/fonts/Monoton-Regular.ttf` |
| Greeting | `~/.local/share/fonts/BebasNeue-Regular.ttf` |
| Rings | `~/.local/share/fonts/Roboto/static/Roboto-Regular.ttf` |
| Weekday labels | `/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf` |

DejaVu Sans Mono ships with Ubuntu. Monoton and Bebas Neue are not in the Ubuntu archive. Download Monoton, Bebas Neue and Roboto from [Google Fonts](https://fonts.google.com), then extract each download (for example with the Files app) into your `Downloads` folder.

Create the font folders:

```bash
mkdir -p ~/.local/share/fonts/Roboto/static
```

Copy each file to its path. Change the part before the file name if you extracted the downloads somewhere else:

```bash
cp ~/Downloads/Monoton/Monoton-Regular.ttf ~/.local/share/fonts/
```

```bash
cp ~/Downloads/Bebas_Neue/BebasNeue-Regular.ttf ~/.local/share/fonts/
```

```bash
cp ~/Downloads/Roboto/static/Roboto-Regular.ttf ~/.local/share/fonts/Roboto/static/
```

Refresh the font cache:

```bash
fc-cache -f
```

Check that all four files are in place:

```bash
ls ~/.local/share/fonts/Monoton-Regular.ttf ~/.local/share/fonts/BebasNeue-Regular.ttf ~/.local/share/fonts/Roboto/static/Roboto-Regular.ttf /usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf
```

Expected: four paths listed and no `No such file or directory`. Install the fonts **before** step 5: `install.sh` checks the configuration first and stops if a font is missing. If you prefer other fonts, change the `font_path` values in your configuration instead (see [Configuration](#configuration)).

### 3. Get the source

```bash
git clone https://github.com/azislamayuda/zDesk.git
```

```bash
cd zDesk
```

### 4. Run the tests

```bash
cargo test --locked
```

```bash
cargo test --manifest-path settings/Cargo.toml --locked
```

Expected: each command ends with `test result: ok.` and `0 failed`.

### 5. Install the widget

```bash
bash scripts/install.sh
```

This builds the release binary, checks the configuration with it, then installs it with the configuration and the systemd user units. The check uses your existing `~/.config/zdesk/config.toml`, or `config/default.toml` on a first install. Expected output after the build:

```text
configuration and font OK: /home/<you>/.config/zdesk/config.toml
Installed: /home/<you>/.local/bin/zdesk
Service ready: /home/<you>/.config/systemd/user/zdesk.service
Safe startup timer ready: /home/<you>/.config/systemd/user/zdesk.timer
All zDesk autostart units are disabled. Enable only after manual GNOME/XWayland testing. Conky was not changed.
```

An existing `~/.config/zdesk/config.toml` is kept. If a font is missing, the script stops with an error before anything is stopped or copied; install the font and run the script again.

### 6. Install zDesk Settings

```bash
bash scripts/install-settings.sh
```

This builds both programs, installs `zdesk-settings`, its launcher and its icon (`~/.local/share/icons/hicolor/scalable/apps/id.lamayuda.zDesk.Settings.svg`), and reinstalls the `zdesk` widget binary from the same source. Expected last lines:

```text
Settings installed: /home/<you>/.local/bin/zdesk-settings
Open 'zDesk Settings' from the GNOME application menu.
The zDesk service and timer are unchanged; the settings app does not start automatically.
```

### 7. Check the installed version

```bash
zdesk --version
```

Expected: `zDesk 0.1.7`. If the shell reports `command not found`, log out and back in so that `~/.local/bin` is on your `PATH`.

```bash
zdesk --check-config
```

Expected: `configuration and font OK: /home/<you>/.config/zdesk/config.toml`. This check does not open a window.

### 8. Start the widget and turn on autostart

1. Open **zDesk Settings** from the GNOME application menu.
2. Under **Startup & Service**, press **Start** in the **Desktop widget** row. The clock and rings appear after a few seconds, and the row shows `Running · PID …`.
3. Log out and log in once while autostart is still off, to confirm the session behaves normally.
4. Turn on **Start automatically after login**. Expected message: `Autostart on. zDesk will start at the next login; it is not started now.`
5. Log out and log in. The widget appears a few seconds after the desktop is ready.

The same switch from a terminal:

```bash
systemctl --user enable zdesk.timer
```

Only the timer is enabled. Do not enable `zdesk.service` directly.

## Upgrading from an older version

From your existing clone:

```bash
git pull
```

If you replaced the source by unzipping an archive or copying files over an old folder, remove the old build output first, so that Cargo does not reuse stale files:

```bash
cargo clean
```

Then repeat steps 4 to 7 above. The installer **turns autostart off on purpose**: it stops and disables `zdesk.timer` and `zdesk.service` before replacing files. After installing:

1. Open zDesk Settings.
2. If **Recovery guard** says `Autostart paused`, press **Reset**.
3. Turn **Start automatically after login** on again.

The installer keeps a copy of any changed older unit file as `zdesk.service.pre-safe-start.bak` or `zdesk.timer.pre-safe-start.bak` in `~/.config/systemd/user/`.

## How startup works

An earlier version of this project was linked to a GNOME login loop, and zDesk 0.1.3 caused forced logouts: when it was the first X11 program after login, its connection started Xwayland on demand, and Xwayland sometimes crashed while starting, which ended the GNOME session. The startup path is built to avoid both. It reduces the risk; it cannot guarantee that GNOME or Xwayland never fail.

When autostart is on, each login runs these steps:

1. **Timer:** `zdesk.timer` starts `zdesk.service` 2 seconds after the graphical session starts.
2. **Check:** `login-guard.sh check` skips the start if a recovery marker from an earlier attempt still exists.
3. **Wait until ready:** `login-guard.sh wait-ready` waits until all of these are true:
   - `DISPLAY`, `WAYLAND_DISPLAY` and `XAUTHORITY` are set in the user session;
   - GNOME reports the session is running (`org.gnome.SessionManager.IsSessionRunning`);
   - your Xwayland process has been running for at least 10 seconds.

   It checks the Xwayland process with `pgrep` and never connects to the X socket, so **zDesk never starts Xwayland**. If it had to wait, it pauses 3 more seconds before continuing. If this is not reached within 90 seconds, the start is skipped with `desktop not ready`. On a desktop without GNOME's session manager it continues after a fixed 30-second delay instead.
4. **Arm:** `login-guard.sh arm` writes the recovery marker `~/.cache/zdesk/startup-pending`. The widget then waits up to 20 seconds for GNOME's window manager to appear on XWayland before showing any window.
5. **Stable:** after 60 seconds of running, the widget deletes the marker.

The service has `Restart=no`, so a failed widget is never restarted in a loop.

How the widget exits:

- If the X connection closes **after** the 60-second stable period (logout, or Xwayland stopped), zDesk logs `X connection closed (...); session ended, exiting` and exits with status 0.
- If it closes **within** the first 60 seconds, zDesk exits with status 1. The marker stays, and the next autostart is skipped until you press **Reset** in Settings.

### Tunables

All values are in seconds. Set them with a service drop-in:

```bash
systemctl --user edit zdesk.service
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `ZDESK_READY_TIMEOUT` | 90 | Give up and skip the start after this long. |
| `ZDESK_XWAYLAND_MIN_AGE` | 10 | How long Xwayland must already be running. |
| `ZDESK_SETTLE_DELAY` | 3 | Extra pause after everything is ready, only when the guard had to wait. |
| `ZDESK_FALLBACK_DELAY` | 30 | Fixed delay when GNOME's session manager is not found. |

Example drop-in content:

```ini
[Service]
Environment=ZDESK_XWAYLAND_MIN_AGE=20
Environment=ZDESK_READY_TIMEOUT=120
```

To add a fixed delay before the readiness check, use a timer drop-in. This adds waiting time; it does not change the steps above.

```bash
systemctl --user edit zdesk.timer
```

```ini
[Timer]
OnActiveSec=
OnActiveSec=30s
```

### Rolling back

To go back to the previous release, install the `v0.1.5` tag from your clone:

```bash
git fetch --tags
```

```bash
git checkout v0.1.5
```

```bash
bash scripts/install.sh
```

Run `bash scripts/install-settings.sh` as well if you want Settings at the same version; otherwise Settings warns that the versions differ. Then turn autostart on again from Settings. To return to the latest code later, run `git checkout main`.

If your config contains `enabled` under `[rings]` (written by **Show rings** in Settings), delete that line before installing v0.1.5, or the older widget rejects the file.

**Do not roll back to v0.1.3.** Its 2-second start could be the program that woke Xwayland right after login, which caused the Xwayland crashes and forced logouts fixed in 0.1.4.

## zDesk Settings

Open **zDesk Settings** from the GNOME application menu, or run:

```bash
zdesk-settings
```

Settings runs only while its window is open.

**Startup & Service**

- **Start automatically after login** enables or disables `zdesk.timer` only. Turning it on never starts the widget now. Turning it off cancels a pending start and leaves a running widget on screen.
- **Desktop widget** shows the service state and has **Start**, **Stop** and **Restart**.
- **Recovery guard** shows whether autostart is paused after an unclean start. **Reset** clears the marker so the next autostart may run.

**Status & Diagnostics**

- **Version:** widget and Settings versions, with a warning if they differ.
- **Service details:** service state, PID, RAM, last result, restart count and timer state.
- **Configuration:** whether the installed widget accepts your config file.
- **Recent log (this boot):** the last zDesk journal lines.
- The refresh button reloads the status. The copy button puts a full report on the clipboard.

All of these run as your user, without `sudo`.

The rest of the window edits the theme, clock, weekday labels, greeting, positions, ring colors and fonts, and the sensor refresh interval. **Show rings** in the rings section turns the ring window on or off; the theme preview follows it. **Save & Apply** validates the values, keeps unrelated values and comments in the file, and restarts the widget if it is running.

## Configuration

| File | Purpose |
| --- | --- |
| `~/.config/zdesk/config.toml` | The configuration the widget reads. Settings keeps up to 5 recent `config.toml.bak-*` backups on save. |
| `~/.config/zdesk/example.toml` | An untouched copy of `config/default.toml`, refreshed on install for reference. |

The file is TOML and must keep all of its sections; a file with only a few sections is rejected (`missing [window] section`). Edit values inside the full file, either in zDesk Settings or in a text editor. Changes take effect after a restart of the widget (Settings does this on **Save & Apply**).

Theme presets, set in `[theme]`:

- `default`, `custom`: use the colors saved in the clock, weekday, greeting and rings sections.
- `minimal_dark`, `nord`, `cyberpunk`: replace those colors when the widget loads the file; the colors saved in the file are not changed. Switch to `custom` to use your own colors again.

| Preset | Clock and text | First accent | Ring background |
| --- | --- | --- | --- |
| `default`, `custom` | from the file | from the file | from the file |
| `minimal_dark` | `#E5E7EB` | `#A3A3A3` | `#282828C8` |
| `nord` | `#ECEFF4` | `#88C0D0` | `#2E3440D1` |
| `cyberpunk` | `#F2EBFF` | `#DB56EF` | `#101122D8` |

A preset colors the clock, weekday labels and dots, greeting text and name, and the ring strokes, labels, values and background. Fonts and sizes are not part of a preset.

Clock format, set in `[clock]`: `24h` (default) or `12h` (shows AM/PM and shrinks to fit).

Rings, set in `[rings]`: `enabled = false` hides the rings. The widget then creates no ring window, reads no sensor files and does not load the ring font; the other ring settings stay in the file for later. Without the key, or with `enabled = true`, the rings are shown. zDesk 0.1.5 and older reject the `enabled` key, so remove that line before rolling back.

Example: change these lines in your existing `config.toml` for the Nord theme, a 12-hour clock and your own name:

```toml
[theme]
preset = "nord"

[clock]
format = "12h"

[greeting]
name = "YOUR NAME"
```

Check the file after editing:

```bash
zdesk --check-config
```

To check a different file, pass its path: `zdesk --check-config /path/to/file.toml`. The widget itself takes no config path argument; it always reads `~/.config/zdesk/config.toml`. Every available key is listed with comments in [config/default.toml](config/default.toml).

## Troubleshooting

Read the zDesk log for the current boot:

```bash
journalctl --user -b -u zdesk.service -u zdesk.timer -n 50 --no-pager
```

Check the service state:

```bash
systemctl --user --no-pager status zdesk.service
```

| Symptom | What to do |
| --- | --- |
| Widget does not appear after login; log shows `automatic start skipped: previous attempt is pending` | The recovery guard is pending from an earlier start that did not finish cleanly. Read the log, then press **Reset** in Settings → Recovery guard, or run `~/.local/lib/zdesk/login-guard.sh reset`. Reset only once the desktop is working normally. |
| Log shows `desktop not ready after 90s` | GNOME did not report a running session, or Xwayland was not running for 10 seconds, within the timeout. The message includes the state it saw. On a slow login, raise `ZDESK_READY_TIMEOUT` (see [Tunables](#tunables)). |
| Login fails, loops back to the login screen, or logs you out | Press `Ctrl` + `Alt` + `F3`, sign in on the text console, and run `systemctl --user disable --now zdesk.timer`. If the user service manager cannot be reached there, run `rm -f ~/.config/systemd/user/graphical-session.target.wants/zdesk.timer`. Return with `Ctrl` + `Alt` + `F2` (or `F1`) and log in. These only turn off zDesk autostart; they do not touch GNOME Shell or GDM. |
| `install.sh` or `--check-config` reports a font error | Install the font at the path in the config (see step 2), or change that `font_path`. |
| `zdesk: command not found` | Log out and back in so `~/.local/bin` is on `PATH`, or run `~/.local/bin/zdesk`. |
| Settings shows "versions differ" | Run `bash scripts/install-settings.sh` from the same source to install matching versions. |
| Changes in Settings do not show | Press **Save & Apply**. If the widget is not running, start it from Settings. |
| Log shows `sensor read failed` | A `/proc` read failed. The rings keep their last values, and the message is not repeated until a read succeeds again. |
| Window on the wrong place or monitor | Check `xrandr --listmonitors`. GNOME decides the final placement of XWayland desktop windows. |

## Uninstall

Stop and disable zDesk first:

```bash
systemctl --user disable --now zdesk.timer
```

```bash
systemctl --user stop zdesk.service
```

Remove the programs:

```bash
rm -f ~/.local/bin/zdesk ~/.local/bin/zdesk-settings
```

Remove the systemd units, their backups and any drop-ins:

```bash
rm -f ~/.config/systemd/user/zdesk.service ~/.config/systemd/user/zdesk.timer ~/.config/systemd/user/zdesk.service.pre-safe-start.bak ~/.config/systemd/user/zdesk.timer.pre-safe-start.bak
```

```bash
rm -rf ~/.config/systemd/user/zdesk.service.d ~/.config/systemd/user/zdesk.timer.d
```

Remove the login guard and its recovery marker:

```bash
rm -rf ~/.local/lib/zdesk ~/.cache/zdesk
```

Remove the Settings launcher and its icon:

```bash
rm -f ~/.local/share/applications/id.lamayuda.zDesk.Settings.desktop ~/.local/share/icons/hicolor/scalable/apps/id.lamayuda.zDesk.Settings.svg
```

Optional, removes your configuration and its backups:

```bash
rm -rf ~/.config/zdesk
```

Reload the user service manager:

```bash
systemctl --user daemon-reload
```

The fonts you installed in step 2 are not removed.

## Development

Format checks, tests and release builds for both packages:

```bash
cargo fmt --all -- --check
cargo test --locked
cargo build --release --locked
cargo fmt --manifest-path settings/Cargo.toml --all -- --check
cargo test --manifest-path settings/Cargo.toml --locked
cargo build --manifest-path settings/Cargo.toml --release --locked
```

The release widget binary for 0.1.7 is 681,360 bytes (built with Rust 1.100.1; size depends on the toolchain).

- `bash scripts/benchmark.sh 60` samples the running widget's CPU and memory from `/proc` for 60 seconds, and Conky's too if it is running. Results depend on the machine and monitor setup.
- The `toml` and `tiny-skia` crates are dev-dependencies only: tests compare zDesk's own TOML reader and rasterizer against them. They are not linked into the widget.

### Draft releases

Pushing a version change in both `Cargo.toml` files to `main` runs the `zDesk Draft Release` workflow ([.github/workflows/release-draft.yml](.github/workflows/release-draft.yml)). It can also be started from **Actions → zDesk Draft Release → Run workflow**. It tests both packages on Ubuntu 26.04 and creates an unpublished draft `vX.Y.Z` with notes from `CHANGELOG.md`. It never publishes, and an existing tag that points to another commit is never moved.

### Repository layout

```text
zDesk/
├── Cargo.toml, Cargo.lock
├── config/      default.toml (current), v0.1.toml (original clock-only config)
├── icon/        zdesk.svg, the zDesk Settings icon
├── src/         the widget (X11/XWayland, no GTK)
├── settings/    zDesk Settings, a separate GTK4/libadwaita Cargo package
├── scripts/     installers, login guard, benchmark
└── systemd/     zdesk.service and zdesk.timer (user units)
```

## Limitations

- Built for Ubuntu GNOME with XWayland; other environments are not verified.
- Needs a 32-bit ARGB X11 visual and the RandR, Render and Shape X11 extensions.
- No live config reload: changes apply after a widget restart.
- GNOME decides the final placement of XWayland desktop windows.

## License

MIT. See [LICENSE](LICENSE). Third-party Rust crates, GTK libraries and font files keep their own licenses.

Copyright © 2026 Azis Lamayuda.
