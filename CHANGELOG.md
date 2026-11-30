# Changelog

## 0.1.5

### Stability
- When the X connection closes after the 60-second stable period (logout, or Xwayland stopped), zDesk logs the reason and exits with success instead of failing. During the first 60 seconds it still exits with an error, so the login guard keeps its recovery marker and the next autostart stays paused.
- Fonts are read into memory instead of memory-mapped. Overwriting a font file in place while zDesk runs (for example with `cp` or a file manager) could crash the widget with SIGBUS. This removes three `unsafe` blocks; the font files now count toward the widget's private memory (about 0.6 MiB for the four fonts tested).
- A failed `/proc/stat` or `/proc/meminfo` read no longer stops the widget. The rings keep their last values, and the error is logged once until a read succeeds again.
- Replaced the panic-capable calls found in the audit: the configuration reader returns errors instead of `expect()`, the X11 screen is looked up with a bounds check, and the Settings drop-downs handle GTK's "nothing selected" position.

### Dependencies
- Widget: `libc` 0.2.191 and `rustix` 1.1.6 (fixes RUSTSEC-2026-0486; zDesk does not use the affected xattr functions). `ttf-parser` is flagged as unmaintained (RUSTSEC-2026-0192) with no fixed release; it stays, because it only reads local font files and every replacement is larger.
- Settings: `toml_edit` 0.25.21 and gtk-rs 0.22.11 patch releases.
- The `toml` and `tiny-skia` dev-dependencies are unchanged; they are only used by tests to check zDesk's own TOML reader and rasterizer.

### Cleanup
- Code uses `as_chunks` (Rust 1.88 or newer) for pixel loops, as Rust 1.100's clippy recommends.
- Settings text uses colons instead of em dashes; the error window is titled "zDesk Settings".
- Startup path unchanged: `zdesk.service`, `zdesk.timer`, `login-guard.sh` and the startup guard code were not modified.
- README rewritten for v0.1.5: step-by-step install with expected output, font setup, upgrade and rollback (to v0.1.4, never v0.1.3), how startup works and all four `ZDESK_*` tunables, Settings sections as they appear, configuration example, troubleshooting table, and uninstall.

## 0.1.4

- Fix forced logouts after login: when the v0.1.3 widget was the first X11 app after login, its connection started Xwayland on demand and Xwayland sometimes crashed while starting, which ended the GNOME session (9 times in a week, always within 2 seconds of zDesk starting; never when Xwayland was already running).
- `login-guard.sh wait-ready` now also waits until the user's Xwayland process has been running for at least 10 seconds (`ZDESK_XWAYLAND_MIN_AGE`). It checks the process, never the X socket, so zDesk can no longer be what wakes Xwayland. If Xwayland does not start within 90 seconds the start is skipped instead of forced.

## 0.1.3

### Faster, safer autostart
- Replace the blind 30-second timer delay with a readiness check: the service waits until GNOME reports the session is running (`org.gnome.SessionManager.IsSessionRunning`) and the display variables are imported, then starts after a 3-second settle. Typical start is a few seconds after login instead of 30. Non-GNOME sessions fall back to the old 30-second delay; if GNOME is not ready within 90 seconds the start is skipped, not forced.
- The widget also waits for GNOME's window manager to announce itself on XWayland before mapping any window.
- Login guard, `Restart=no`, timer-only autostart and installer opt-in are unchanged. New guard commands: `wait-ready` and `status`.

### Binary size and memory
- Replace `toml` + `serde` with a small built-in TOML reader and `tiny-skia` with a compact glyph/shape rasterizer; both remain dev-dependencies only, so tests compare zDesk's output against them. Release profile now uses `opt-level = "s"`.
- Executable about 44% smaller (1,226,552 → 688,392 bytes in the same build environment).
- Font files are memory-mapped instead of copied to the heap; one paint strip, one GC and one colormap are shared by all windows. Private memory fell from about 2.0 MiB to 0.4 MiB (RSS about 5.4 → 3.9 MiB with three monitors).

### Sensor updates
- `/proc/stat`, `/proc/meminfo` and the temperature sensor are opened once and re-read without allocation.
- Ring windows are repainted only when the displayed number or the visible arc length changes; the weekday/greeting scene is rebuilt only when the day or greeting period changes.
- A lost temperature sensor (e.g. after suspend) is re-detected automatically.

### Multi-monitor reliability
- Monitor changes are debounced (500 ms) so a hotplug burst triggers one re-layout; failed updates are retried instead of stopping the widget; brief "no monitor" states during a change keep the current windows.
- Large offsets are clamped instead of failing; sleep is capped at 10 seconds so the clock recovers quickly after suspend or a time change. X11 errors are logged rather than fatal.

### Settings: Startup & Service, Status & Diagnostics
- **Start automatically after login** switch (user timer only; never starts the widget immediately), Start/Stop/Restart buttons, and a recovery-guard row with **Reset**.
- Diagnostics show widget/Settings versions (with a mismatch warning), service state, PID, RAM, last result and restarts, configuration validity, and the recent journal; **Copy** puts a full report on the clipboard. All commands run asynchronously as the user, without sudo.

### Code cleanup
- Event loop split into small methods around one `App` state; repeated window, field and choice code in the widget and Settings consolidated without behavior changes. Clock format is a typed enum.

### Customization (prepared earlier in this cycle)
- Add 24-hour / 12-hour clock format option (12-hour shows AM/PM and scales down if necessary to fit), with backward-compatible 24-hour default.
- Add lightweight Default, Minimal Dark, Nord, Cyberpunk, and Custom theme presets for the clock, weekday, greeting, and CPU/temperature/RAM ring colors; switching presets never changes saved base colors.
- Extend GTK Settings with theme selector and live theme preview; clock and widget font paths, weekday dot colors, ring foreground/background/opacity editing, and per-time custom greetings with live text preview.
- Add user-timer Enable/Disable buttons and read-only Diagnostics in Settings, without sudo or enabling the service directly; preserve the 30-second delay and startup guard.
- Add opt-in release-size comparison script (`scripts/compare-release-size.sh`) to benchmark `opt-level` 3/s/z without installing a new binary; do not change the default release profile until measured.
- Add GitHub Actions draft release workflow: detects version bump on main or runs manually, validates both Rust packages, creates/reuses version tag safely, and creates an unpublished draft using CHANGELOG.md.
- Keep legacy TOML files compatible; update both packages and lockfiles to v0.1.3 and add regression tests for preset validation and safely inserting the theme section.

## 0.1.2

- Read only the aggregate CPU line from `/proc/stat` and reuse sensor reading buffers instead of allocating fresh file contents on every refresh.
- Keep prepared ring labels and unchanged numeric glyph layouts across sensor updates; refresh the ring arcs every sample to preserve the existing display behavior.
- Add focused unit tests for ring value formatting and fraction calculations.
- Retain the existing XWayland rendering, GTK4 Settings, configuration format, 30-second opt-in startup timer, and login recovery guard.

## 0.1.1

- Reduce the optional GNOME autostart timer from 45 to 30 seconds; the existing crash-recovery guard and `Restart=no` behavior remain unchanged.
- Let the widget event loop sleep until its next clock, sensor, or startup-guard deadline instead of waking every second unnecessarily.
- Reuse the X11 upload buffer during RGBA-to-BGRA conversion to avoid incremental appends for each pixel.
- Update version metadata for the widget and GTK4 Settings, with a version-aware changelog test.
- Preserve visuals, configuration schema, multi-monitor behavior, Save & Apply, and the opt-in startup policy.

## 0.1.0

- Rebranded the desktop widget and its settings application as zDesk.
- Reset the release version to 0.1.0 for both Rust packages.
- Renamed binaries, user configuration paths, systemd units, desktop launcher, and startup guard paths to zdesk.
- Retained clock, weekday, greeting, CPU/temperature/RAM rings, multi-monitor support, settings, and safe delayed startup.
- Preserved previous development notes in `docs/LEGACY-CHANGELOG.md`.
- Stop on unexpected XWayland desktop-window destruction rather than risk a window recreation loop.
- Disable previously enabled zDesk startup units during installation; automatic startup remains opt-in.
