//! Transparent, click-through XWayland windows and the event loop.

use crate::clock::{self, LocalClock};
use crate::config::{Anchor, Settings, Window as WindowConfig};
use crate::lite_font::{LiteFont, PreparedText};
use crate::metrics::Sampler;
use crate::monitor::{Layout, MonitorSource, Rect};
use crate::raster::Canvas;
use crate::widgets::{self, MainScene, RingScene, SceneKey};
use crate::AppResult;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::errors::{ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::randr::{ConnectionExt as RandrConnectionExt, NotifyMask};
use x11rb::protocol::render::{ConnectionExt as RenderConnectionExt, PictType};
use x11rb::protocol::shape::{ConnectionExt as ShapeConnectionExt, SK, SO};
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ColormapAlloc, ConfigureWindowAux, ConnectionExt as XConnectionExt,
    CreateGCAux, CreateWindowAux, EventMask, ImageFormat, ImageOrder, PropMode, VisualClass,
    WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

/// Rows painted and sent per PutImage. One strip is shared by every window.
const STRIP_ROWS: usize = 32;
/// RandR sends bursts of events during a hotplug; act once it is quiet.
const MONITOR_SETTLE: Duration = Duration::from_millis(500);
/// Retries while RandR briefly reports no monitor during a change.
const FALLBACK_RETRIES: u32 = 4;
/// Consecutive monitor-update failures tolerated before giving up.
const MONITOR_FAILURES: u32 = 10;
/// The login guard marker is cleared after this much stable runtime.
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// How long to wait for GNOME's window manager to manage XWayland.
const WM_WAIT: Duration = Duration::from_secs(20);
/// Upper bound for sleeping, so the clock recovers quickly after suspend or
/// a system time change (poll() uses a clock that stops during suspend).
const MAX_SLEEP_MS: i32 = 10_000;

struct Atoms {
    window_type: u32,
    desktop_type: u32,
    wm_desktop: u32,
    user_time: u32,
    supporting_wm_check: u32,
}

/// The X11 connection and the resources shared by every zDesk window.
struct Display {
    conn: RustConnection,
    root: u32,
    visual: u32,
    colormap: u32,
    gc: u32,
    max_request_bytes: usize,
    atoms: Atoms,
    monitors: MonitorSource,
}

impl Display {
    fn connect() -> AppResult<Self> {
        let (conn, screen_number) = x11rb::connect(None)
            .map_err(|error| format!("cannot connect to XWayland via DISPLAY: {error}"))?;
        let setup = conn.setup();
        let root = setup
            .roots
            .get(screen_number)
            .ok_or("X11 screen number is not present in the server setup")?
            .root;
        let format = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == 32);
        if setup.image_byte_order != ImageOrder::LSB_FIRST
            || !format
                .is_some_and(|format| format.bits_per_pixel == 32 && format.scanline_pad == 32)
        {
            return Err("zDesk requires the little-endian 32-bit XWayland image format".into());
        }
        let shape = conn.shape_query_version()?.reply()?;
        if (shape.major_version, shape.minor_version) < (1, 1) {
            return Err("XWayland SHAPE input regions are unavailable".into());
        }
        let visual = find_argb_visual(&conn, screen_number)?;
        let atoms = intern_atoms(&conn)?;

        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?
            .check()?;
        // A GC works with any drawable of the same depth and root, so one
        // GC created on a temporary 32-bit pixmap serves every window.
        let pixmap = conn.generate_id()?;
        conn.create_pixmap(32, pixmap, root, 1, 1)?.check()?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, pixmap, &CreateGCAux::new())?.check()?;
        conn.free_pixmap(pixmap)?;

        let monitors = MonitorSource::new(&conn, screen_number)?;
        if monitors.randr() {
            // Subscribe before the first query so a hotplug during startup is not lost.
            conn.randr_select_input(
                root,
                NotifyMask::SCREEN_CHANGE
                    | NotifyMask::CRTC_CHANGE
                    | NotifyMask::OUTPUT_CHANGE
                    | NotifyMask::RESOURCE_CHANGE,
            )?
            .check()?;
        }
        // Core requests are limited to maximum_request_length four-byte units.
        let max_request_bytes = usize::from(setup.maximum_request_length) * 4;
        Ok(Self {
            conn,
            root,
            visual,
            colormap,
            gc,
            max_request_bytes,
            atoms,
            monitors,
        })
    }

    /// GNOME's window manager announces itself with _NET_SUPPORTING_WM_CHECK.
    /// Desktop windows are mapped only after that, so they never race the
    /// compositor while it is still adopting XWayland at login.
    fn wait_for_window_manager(&self) -> AppResult<()> {
        let deadline = Instant::now() + WM_WAIT;
        loop {
            let reply = self
                .conn
                .get_property(
                    false,
                    self.root,
                    self.atoms.supporting_wm_check,
                    AtomEnum::WINDOW,
                    0,
                    1,
                )?
                .reply()?;
            if reply
                .value32()
                .and_then(|mut values| values.next())
                .unwrap_or(0)
                != 0
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                eprintln!(
                    "zdesk: no window manager announced on XWayland after {}s; continuing",
                    WM_WAIT.as_secs()
                );
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn rows_per_request(&self, width: u16, height: u16) -> AppResult<usize> {
        let stride = usize::from(width) * 4;
        // Leave ample room for the PutImage header.
        let rows = (self.max_request_bytes.saturating_sub(64) / stride.max(1))
            .min(STRIP_ROWS)
            .min(usize::from(height));
        if rows == 0 {
            return Err("window is too wide or too small for XWayland PutImage".into());
        }
        Ok(rows)
    }
}

fn intern_atoms(conn: &RustConnection) -> AppResult<Atoms> {
    // Send every request first, then collect the replies: one round trip.
    let cookies = [
        conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE")?,
        conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE_DESKTOP")?,
        conn.intern_atom(false, b"_NET_WM_DESKTOP")?,
        conn.intern_atom(false, b"_NET_WM_USER_TIME")?,
        conn.intern_atom(false, b"_NET_SUPPORTING_WM_CHECK")?,
    ];
    let mut atoms = [0; 5];
    for (slot, cookie) in atoms.iter_mut().zip(cookies) {
        *slot = cookie.reply()?.atom;
    }
    Ok(Atoms {
        window_type: atoms[0],
        desktop_type: atoms[1],
        wm_desktop: atoms[2],
        user_time: atoms[3],
        supporting_wm_check: atoms[4],
    })
}

struct DesktopWindow {
    id: u32,
    width: u16,
    height: u16,
    dirty: bool,
}

impl DesktopWindow {
    fn create(
        display: &Display,
        monitor: Rect,
        config: &WindowConfig,
        title: &[u8],
    ) -> AppResult<Self> {
        let conn = &display.conn;
        let (x, y) = position(config, monitor);
        let id = conn.generate_id()?;
        conn.create_window(
            32,
            id,
            display.root,
            x,
            y,
            config.width,
            config.height,
            0,
            WindowClass::INPUT_OUTPUT,
            display.visual,
            &CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .colormap(display.colormap)
                .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;

        // Desktop hints must be set before the window is mapped. Failures
        // arrive as X11 error events and are logged by the event loop.
        let atoms = &display.atoms;
        conn.change_property32(
            PropMode::REPLACE,
            id,
            atoms.window_type,
            AtomEnum::ATOM,
            &[atoms.desktop_type],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            id,
            atoms.wm_desktop,
            AtomEnum::CARDINAL,
            &[u32::MAX],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            id,
            atoms.user_time,
            AtomEnum::CARDINAL,
            &[0],
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"zdesk\0zDesk\0",
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title,
        )?;
        // An empty input region lets clicks pass through to the desktop.
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, id, 0, 0, &[])?
            .check()?;
        Ok(Self {
            id,
            width: config.width,
            height: config.height,
            dirty: true,
        })
    }

    fn move_to(&self, display: &Display, config: &WindowConfig, monitor: Rect) -> AppResult<()> {
        let (x, y) = position(config, monitor);
        display
            .conn
            .configure_window(
                self.id,
                &ConfigureWindowAux::new().x(i32::from(x)).y(i32::from(y)),
            )?
            .check()?;
        Ok(())
    }
}

/// The main widget window and the optional ring window on one monitor.
struct MonitorWindows {
    monitor: Rect,
    main: DesktopWindow,
    rings: Option<DesktopWindow>,
}

impl MonitorWindows {
    fn create(display: &Display, monitor: Rect, settings: &Settings) -> AppResult<Self> {
        let main = DesktopWindow::create(display, monitor, &settings.window, b"zDesk")?;
        let rings = match &settings.rings_window {
            Some(config) => match DesktopWindow::create(display, monitor, config, b"zDesk Rings") {
                Ok(window) => Some(window),
                Err(error) => {
                    destroy_window(display, main.id);
                    return Err(error);
                }
            },
            None => None,
        };
        display.conn.map_window(main.id)?;
        if let Some(window) = &rings {
            display.conn.map_window(window.id)?;
        }
        Ok(Self {
            monitor,
            main,
            rings,
        })
    }

    fn windows_mut(&mut self) -> impl Iterator<Item = &mut DesktopWindow> {
        std::iter::once(&mut self.main).chain(self.rings.as_mut())
    }

    fn contains(&self, id: u32) -> bool {
        self.main.id == id || self.rings.as_ref().is_some_and(|rings| rings.id == id)
    }

    fn destroy(self, display: &Display) {
        // The DestroyNotify for a retired pair arrives later, when the pair
        // is no longer in the live list, so it is not mistaken for a crash.
        destroy_window(display, self.main.id);
        if let Some(rings) = self.rings {
            destroy_window(display, rings.id);
        }
    }
}

fn destroy_window(display: &Display, id: u32) {
    if let Ok(cookie) = display.conn.destroy_window(id) {
        cookie.ignore_error();
    }
}

/// Everything drawn on screen and the timers that refresh it.
struct App<'a> {
    display: Display,
    settings: &'a Settings,
    clock_font: &'a LiteFont,
    clock_size: f32,
    fonts: &'a widgets::Fonts,
    windows: Vec<MonitorWindows>,
    strip: Canvas,
    clock: LocalClock,
    clock_text: PreparedText,
    scene_key: SceneKey,
    main_scene: MainScene,
    sampler: Option<Sampler>,
    ring_scene: Option<RingScene>,
    ring_interval: Option<Duration>,
    next_ring: Option<Instant>,
    monitor_due: Option<Instant>,
    monitor_failures: u32,
    fallback_retries: u32,
    settle_at: Option<Instant>,
    settle_error_reported: bool,
    sensor_error_reported: bool,
    x_errors: u32,
}

pub fn run(
    settings: &Settings,
    clock_font: &LiteFont,
    clock_size: f32,
    fonts: &widgets::Fonts,
) -> AppResult<()> {
    let display = Display::connect()?;
    display.wait_for_window_manager()?;

    let clock = clock::local_clock()?;
    let mut sampler = settings
        .rings
        .as_ref()
        .map(|style| Sampler::new_with_preference(&style.temperature_zone_types))
        .transpose()?;
    let ring_scene = match sampler.as_mut() {
        Some(sampler) => fonts.prepare_rings(settings, &sampler.sample()?)?,
        None => None,
    };
    let ring_interval = settings
        .rings
        .as_ref()
        .map(|style| Duration::from_millis(style.refresh_ms));
    let mut app = App {
        clock_text: widgets::prepare_clock(clock_font, clock_size, settings, clock)?,
        scene_key: widgets::scene_key(settings, clock),
        main_scene: fonts.prepare_main(settings, clock)?,
        display,
        settings,
        clock_font,
        clock_size,
        fonts,
        windows: Vec::new(),
        strip: Canvas::new(0, 0),
        clock,
        sampler,
        ring_scene,
        ring_interval,
        next_ring: ring_interval.map(|interval| Instant::now() + interval),
        monitor_due: None,
        monitor_failures: 0,
        fallback_retries: FALLBACK_RETRIES,
        settle_at: Some(Instant::now() + STABLE_AFTER),
        settle_error_reported: false,
        sensor_error_reported: false,
        x_errors: 0,
    };
    let layout = app.display.monitors.query(&app.display.conn)?;
    app.reconcile(layout)?;
    let result = app.event_loop();
    exit_result(result, app.settle_at.is_none())
}

/// A lost X connection after the stable period means the session ended, so
/// exit cleanly. Earlier it stays a failure and the login guard keeps its marker.
fn exit_result(result: AppResult<()>, stable: bool) -> AppResult<()> {
    match result {
        Err(error) if stable && connection_lost(error.as_ref()) => {
            eprintln!("zdesk: X connection closed ({error}); session ended, exiting");
            Ok(())
        }
        result => result,
    }
}

fn connection_lost(error: &(dyn std::error::Error + 'static)) -> bool {
    error.is::<ConnectionError>()
        || matches!(
            error.downcast_ref::<ReplyError>(),
            Some(ReplyError::ConnectionError(_))
        )
        || matches!(
            error.downcast_ref::<ReplyOrIdError>(),
            Some(ReplyOrIdError::ConnectionError(_))
        )
}

impl App<'_> {
    fn event_loop(&mut self) -> AppResult<()> {
        loop {
            while let Some(event) = self.display.conn.poll_for_event()? {
                self.handle_event(event)?;
            }
            let now = Instant::now();
            if self.monitor_due.is_some_and(|due| now >= due) {
                self.refresh_monitors()?;
            }
            self.tick_clock()?;
            self.tick_sensors(now)?;
            self.tick_guard(now);
            self.paint()?;
            self.display.conn.flush()?;
            // Replies read while drawing can leave events queued inside
            // x11rb, where poll() on the socket cannot see them.
            if let Some(event) = self.display.conn.poll_for_event()? {
                self.handle_event(event)?;
                continue;
            }
            self.sleep()?;
        }
    }

    fn handle_event(&mut self, event: Event) -> AppResult<()> {
        match event {
            Event::RandrNotify(_) | Event::RandrScreenChangeNotify(_) => {
                self.monitor_due = Some(Instant::now() + MONITOR_SETTLE);
            }
            Event::Expose(expose) => {
                if let Some(window) = self.window_mut(expose.window) {
                    window.dirty = true;
                }
            }
            Event::ConfigureNotify(configure) => {
                if let Some(window) = self.window_mut(configure.window) {
                    if (window.width, window.height) != (configure.width, configure.height) {
                        window.width = configure.width;
                        window.height = configure.height;
                        window.dirty = true;
                    }
                }
            }
            Event::DestroyNotify(destroy) => {
                // If the compositor unexpectedly removes a live desktop window,
                // stop instead of repeatedly recreating XWayland windows.
                if self
                    .windows
                    .iter()
                    .any(|pair| pair.contains(destroy.window))
                {
                    return Err("XWayland unexpectedly destroyed a zDesk window; \
                                stopping to avoid a recreation loop"
                        .into());
                }
            }
            Event::Error(error) => {
                self.x_errors += 1;
                // Log the first few, then one in every hundred.
                if self.x_errors <= 5 || self.x_errors.rem_euclid(100) == 0 {
                    eprintln!("zdesk: X11 error #{}: {error:?}", self.x_errors);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn window_mut(&mut self, id: u32) -> Option<&mut DesktopWindow> {
        self.windows
            .iter_mut()
            .flat_map(MonitorWindows::windows_mut)
            .find(|window| window.id == id)
    }

    fn refresh_monitors(&mut self) -> AppResult<()> {
        self.monitor_due = None;
        let result = self
            .display
            .monitors
            .query(&self.display.conn)
            .and_then(|layout| self.reconcile(layout));
        match result {
            Ok(()) => self.monitor_failures = 0,
            Err(error) => {
                self.monitor_failures += 1;
                if self.monitor_failures >= MONITOR_FAILURES {
                    return Err(format!("monitor layout could not be applied: {error}").into());
                }
                eprintln!("zdesk: monitor change failed ({error}); retrying");
                self.monitor_due = Some(Instant::now() + Duration::from_secs(2));
            }
        }
        Ok(())
    }

    /// Match one window pair to each monitor, reusing existing windows.
    fn reconcile(&mut self, layout: Layout) -> AppResult<()> {
        // During a hotplug RandR can briefly report no monitor at all. Keep
        // the current windows instead of stretching them over the whole root.
        if layout.fallback && !self.windows.is_empty() && self.fallback_retries > 0 {
            self.fallback_retries -= 1;
            self.monitor_due = Some(Instant::now() + Duration::from_secs(1));
            return Ok(());
        }
        self.fallback_retries = FALLBACK_RETRIES;
        while self.windows.len() > layout.monitors.len() {
            if let Some(pair) = self.windows.pop() {
                pair.destroy(&self.display);
            }
        }
        for (index, &monitor) in layout.monitors.iter().enumerate() {
            match self.windows.get_mut(index) {
                Some(pair) if pair.monitor == monitor => {}
                Some(pair) => {
                    pair.main
                        .move_to(&self.display, &self.settings.window, monitor)?;
                    if let (Some(window), Some(config)) = (&pair.rings, &self.settings.rings_window)
                    {
                        window.move_to(&self.display, config, monitor)?;
                    }
                    pair.monitor = monitor;
                }
                None => self.windows.push(MonitorWindows::create(
                    &self.display,
                    monitor,
                    self.settings,
                )?),
            }
        }
        self.display.conn.flush()?;
        Ok(())
    }

    fn tick_clock(&mut self) -> AppResult<()> {
        let current = clock::local_clock()?;
        if current == self.clock {
            return Ok(());
        }
        self.clock = current;
        self.clock_text =
            widgets::prepare_clock(self.clock_font, self.clock_size, self.settings, current)?;
        let key = widgets::scene_key(self.settings, current);
        if key != self.scene_key {
            self.scene_key = key;
            self.main_scene = self.fonts.prepare_main(self.settings, current)?;
        }
        for pair in &mut self.windows {
            pair.main.dirty = true;
        }
        Ok(())
    }

    fn tick_sensors(&mut self, now: Instant) -> AppResult<()> {
        let (Some(due), Some(interval), Some(sampler)) =
            (self.next_ring, self.ring_interval, self.sampler.as_mut())
        else {
            return Ok(());
        };
        if now < due {
            return Ok(());
        }
        // Keep a steady cadence, but never try to catch up missed samples.
        let next = due + interval;
        self.next_ring = Some(if next > now { next } else { now + interval });
        let readings = match sampler.sample() {
            Ok(readings) => {
                self.sensor_error_reported = false;
                readings
            }
            Err(error) => {
                if !self.sensor_error_reported {
                    eprintln!("zdesk: sensor read failed ({error}); keeping the last values");
                    self.sensor_error_reported = true;
                }
                return Ok(());
            }
        };
        let changed = match self.ring_scene.as_mut() {
            Some(scene) => self.fonts.update_rings(self.settings, scene, &readings)?,
            None => false,
        };
        if changed {
            for window in self
                .windows
                .iter_mut()
                .filter_map(|pair| pair.rings.as_mut())
            {
                window.dirty = true;
            }
        }
        Ok(())
    }

    fn tick_guard(&mut self, now: Instant) {
        if !self.settle_at.is_some_and(|due| now >= due) {
            return;
        }
        match crate::startup_guard::clear_stable_marker() {
            Ok(cleared) => {
                if cleared {
                    eprintln!("zdesk: startup stable for 60s; recovery marker cleared");
                }
                self.settle_at = None;
            }
            Err(error) => {
                if !self.settle_error_reported {
                    eprintln!("zdesk: could not clear startup marker: {error}");
                    self.settle_error_reported = true;
                }
                self.settle_at = Some(now + Duration::from_secs(10));
            }
        }
    }

    fn paint(&mut self) -> AppResult<()> {
        let Self {
            display,
            windows,
            strip,
            clock_text,
            main_scene,
            ring_scene,
            ..
        } = self;
        for pair in windows.iter_mut() {
            if pair.main.dirty {
                upload(display, strip, &pair.main, |strip, y| {
                    clock_text.draw_strip(strip, y);
                    main_scene.draw_strip(strip, y);
                })?;
                pair.main.dirty = false;
            }
            if let Some(window) = pair.rings.as_mut().filter(|window| window.dirty) {
                upload(display, strip, window, |strip, y| {
                    if let Some(scene) = ring_scene.as_ref() {
                        scene.draw_strip(strip, y);
                    }
                })?;
                window.dirty = false;
            }
        }
        Ok(())
    }

    /// Sleep until the next visible update, timer or X11 event.
    fn sleep(&self) -> AppResult<()> {
        let now = Instant::now();
        let mut timeout = clock::milliseconds_to_next_minute()?.min(MAX_SLEEP_MS);
        for deadline in [self.next_ring, self.settle_at, self.monitor_due]
            .into_iter()
            .flatten()
        {
            let remaining = deadline.saturating_duration_since(now).as_millis();
            timeout = timeout.min(remaining.min(i32::MAX as u128) as i32);
        }
        let mut descriptor = libc::pollfd {
            fd: self.display.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd for the duration of the call.
        let result = unsafe { libc::poll(&mut descriptor, 1, timeout) };
        if result < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        } else if descriptor.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            let closed = std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "XWayland connection closed",
            );
            return Err(ConnectionError::IoError(closed).into());
        }
        Ok(())
    }
}

/// Paint and send a window in strips. The strip is cleared before `paint`
/// draws into it, then converted to BGRA in place for the wire.
fn upload<F>(
    display: &Display,
    strip: &mut Canvas,
    window: &DesktopWindow,
    mut paint: F,
) -> AppResult<()>
where
    F: FnMut(&mut Canvas, u32),
{
    let rows_per_request = display.rows_per_request(window.width, window.height)?;
    strip.reshape(u32::from(window.width), rows_per_request as u32);
    let stride = usize::from(window.width) * 4;
    let height = usize::from(window.height);
    let mut y = 0;
    while y < height {
        let rows = rows_per_request.min(height - y);
        strip.clear();
        paint(strip, y as u32);
        // Premultiplied RGBA to little-endian ARGB32 (BGRA bytes).
        let bytes = &mut strip.data_mut()[..rows * stride];
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        // No round trip per strip: an error arrives later as an event.
        display.conn.put_image(
            ImageFormat::Z_PIXMAP,
            window.id,
            display.gc,
            window.width,
            rows as u16,
            0,
            y as i16,
            0,
            32,
            bytes,
        )?;
        y += rows;
    }
    Ok(())
}

fn find_argb_visual(conn: &RustConnection, screen_number: usize) -> AppResult<u32> {
    let screen = conn
        .setup()
        .roots
        .get(screen_number)
        .ok_or("X11 screen number is not present in the server setup")?;
    let formats = conn.render_query_pict_formats()?.reply()?;
    let pict_screen = formats
        .screens
        .get(screen_number)
        .ok_or("XRender screen is missing")?;
    let depth = screen
        .allowed_depths
        .iter()
        .find(|depth| depth.depth == 32)
        .ok_or("XWayland has no 32-bit visual")?;

    for pict_depth in pict_screen.depths.iter().filter(|depth| depth.depth == 32) {
        for pict_visual in &pict_depth.visuals {
            let Some(info) = formats
                .formats
                .iter()
                .find(|info| info.id == pict_visual.format)
            else {
                continue;
            };
            let direct = info.direct;
            if info.type_ != PictType::DIRECT
                || info.depth != 32
                || (
                    direct.red_shift,
                    direct.green_shift,
                    direct.blue_shift,
                    direct.alpha_shift,
                ) != (16, 8, 0, 24)
                || (
                    direct.red_mask,
                    direct.green_mask,
                    direct.blue_mask,
                    direct.alpha_mask,
                ) != (255, 255, 255, 255)
            {
                continue;
            }
            if depth.visuals.iter().any(|visual| {
                visual.visual_id == pict_visual.visual
                    && visual.class == VisualClass::TRUE_COLOR
                    && visual.red_mask == 0x00ff_0000
                    && visual.green_mask == 0x0000_ff00
                    && visual.blue_mask == 0x0000_00ff
            }) {
                return Ok(pict_visual.visual);
            }
        }
    }
    Err("XWayland has no premultiplied ARGB32 visual with alpha".into())
}

/// Window origin on a monitor. Large offsets are clamped to the X11
/// coordinate range instead of stopping the widget.
fn position(window: &WindowConfig, monitor: Rect) -> (i16, i16) {
    let (mx, my) = (i32::from(monitor.x), i32::from(monitor.y));
    let (mw, mh) = (i32::from(monitor.width), i32::from(monitor.height));
    let (ww, wh) = (i32::from(window.width), i32::from(window.height));
    let (x, y) = match window.anchor {
        Anchor::Center => (mx + (mw - ww) / 2, my + (mh - wh) / 2),
        Anchor::TopLeft => (mx, my),
        Anchor::BottomCenter => (mx + (mw - ww) / 2, my + mh - wh),
    };
    let clamp = |value: i32| value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    (
        clamp(x + i32::from(window.offset_x)),
        clamp(y + i32::from(window.offset_y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_each_window_with_offsets_relative_to_its_monitor() {
        let primary = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let hdmi = Rect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let main = WindowConfig {
            width: 620,
            height: 650,
            anchor: Anchor::Center,
            offset_x: 20,
            offset_y: -10,
        };
        assert_eq!(position(&main, primary), (670, 205));
        assert_eq!(position(&main, hdmi), (2590, 205));

        let rings = WindowConfig {
            width: 420,
            height: 115,
            anchor: Anchor::BottomCenter,
            offset_x: 0,
            offset_y: -30,
        };
        assert_eq!(position(&rings, primary), (750, 935));
        assert_eq!(position(&rings, hdmi), (2670, 935));
    }

    #[test]
    fn lost_connection_exits_cleanly_only_after_the_stable_period() {
        let lost = || -> AppResult<()> { Err(ConnectionError::UnknownError.into()) };
        let lost_reply =
            || -> AppResult<()> { Err(ReplyError::from(ConnectionError::UnknownError).into()) };
        let other = || -> AppResult<()> { Err("monitor layout could not be applied".into()) };
        assert!(exit_result(lost(), true).is_ok());
        assert!(exit_result(lost_reply(), true).is_ok());
        assert!(exit_result(lost(), false).is_err());
        assert!(exit_result(other(), true).is_err());
        assert!(exit_result(Ok(()), false).is_ok());
    }

    #[test]
    fn extreme_offsets_are_clamped_instead_of_failing() {
        let far = Rect {
            x: 32000,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let window = WindowConfig {
            width: 64,
            height: 64,
            anchor: Anchor::TopLeft,
            offset_x: 2000,
            offset_y: -2000,
        };
        assert_eq!(position(&window, far), (i16::MAX, -2000));
    }
}
