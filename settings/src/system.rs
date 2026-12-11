//! Startup control, service control and diagnostics.
//!
//! Everything runs as the user: `systemctl --user` and `journalctl --user`,
//! never sudo. Autostart is the user timer only; the service is never enabled
//! directly, and turning autostart on does not start the widget immediately.

use adw::gtk;
use adw::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;

const SERVICE: &str = "zdesk.service";
const TIMER: &str = "zdesk.timer";
const LOG_LINES: &str = "8";

/// Output of a finished helper command.
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// The most useful text: errors when there are any, otherwise output.
    pub fn message(&self) -> &str {
        if self.stderr.is_empty() {
            &self.stdout
        } else {
            &self.stderr
        }
    }
}

/// Run a program without blocking the GTK main loop.
pub async fn run(program: &OsStr, args: &[&str]) -> Result<Output, String> {
    let arguments: Vec<&OsStr> = std::iter::once(program)
        .chain(args.iter().map(OsStr::new))
        .collect();
    let process = adw::gio::Subprocess::newv(
        &arguments,
        adw::gio::SubprocessFlags::STDOUT_PIPE | adw::gio::SubprocessFlags::STDERR_PIPE,
    )
    .map_err(|error| error.to_string())?;
    let (stdout, stderr) = process
        .communicate_utf8_future(None)
        .await
        .map_err(|error| error.to_string())?;
    Ok(Output {
        success: process.is_successful(),
        stdout: stdout
            .map(|text| text.trim().to_owned())
            .unwrap_or_default(),
        stderr: stderr
            .map(|text| text.trim().to_owned())
            .unwrap_or_default(),
    })
}

pub async fn systemctl(args: &[&str]) -> Result<Output, String> {
    let mut full = vec!["--user"];
    full.extend_from_slice(args);
    run(OsStr::new("systemctl"), &full).await
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn widget_binary() -> PathBuf {
    home().join(".local/bin/zdesk")
}

fn guard_script() -> PathBuf {
    home().join(".local/lib/zdesk/login-guard.sh")
}

fn guard_marker() -> PathBuf {
    home().join(".cache/zdesk/startup-pending")
}

/// Match login-guard.sh: any existing file or symlink counts as pending.
fn read_guard_marker(path: &std::path::Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(boot) => {
            let boot = boot.trim();
            Some(if boot.is_empty() {
                "unknown".to_owned()
            } else {
                boot.to_owned()
            })
        }
        Err(_) if std::fs::symlink_metadata(path).is_ok() => Some("unknown".to_owned()),
        Err(_) => None,
    }
}

/// `systemctl show` output as key/value pairs.
struct Properties(Vec<(String, String)>);

impl Properties {
    fn parse(text: &str) -> Self {
        Self(
            text.lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
        )
    }

    fn get(&self, key: &str) -> &str {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map_or("", |(_, value)| value.as_str())
    }
}

/// Everything shown in the two groups, read in one pass.
struct Snapshot {
    // Set when `systemctl --user` itself could not be used.
    manager_error: Option<String>,
    widget_version: Result<String, String>,
    config: Result<String, String>,
    service: Properties,
    timer: Properties,
    guard: Option<String>,
    rss_kib: Option<u64>,
    log: Vec<String>,
}

impl Snapshot {
    async fn collect() -> Self {
        let binary = widget_binary();
        let widget_version = match run(binary.as_os_str(), &["--version"]).await {
            Ok(output) if output.success => Ok(output.stdout),
            Ok(output) => Err(output.message().to_owned()),
            Err(_) => Err("not installed".to_owned()),
        };
        let config = match run(binary.as_os_str(), &["--check-config"]).await {
            Ok(output) if output.success => Ok(output.stdout),
            Ok(output) => Err(output.message().to_owned()),
            Err(error) => Err(error),
        };
        let show = |unit: &'static str, properties: &'static [&'static str]| async move {
            let mut args = vec!["show", unit];
            for property in properties {
                args.extend(["-p", property]);
            }
            match systemctl(&args).await {
                Ok(output) if output.success => Ok(Properties::parse(&output.stdout)),
                Ok(output) => Err(output.message().to_owned()),
                Err(error) => Err(error),
            }
        };
        let service = show(
            SERVICE,
            &[
                "LoadState",
                "ActiveState",
                "SubState",
                "Result",
                "NRestarts",
                "MainPID",
                "ExecMainStatus",
                "ActiveEnterTimestamp",
            ],
        )
        .await;
        let timer = show(TIMER, &["LoadState", "UnitFileState", "ActiveState"]).await;
        let manager_error = service.as_ref().err().cloned();
        let service = service.unwrap_or(Properties(Vec::new()));
        let timer = timer.unwrap_or(Properties(Vec::new()));
        let log = run(
            OsStr::new("journalctl"),
            &[
                "--user",
                "-b",
                "-u",
                SERVICE,
                "-u",
                TIMER,
                "-n",
                LOG_LINES,
                "--no-pager",
                "-o",
                "short",
            ],
        )
        .await
        .map(|output| {
            output
                .stdout
                .lines()
                .filter(|line| !line.starts_with("-- "))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
        let guard = read_guard_marker(&guard_marker());
        let rss_kib = service
            .get("MainPID")
            .parse::<u32>()
            .ok()
            .filter(|pid| *pid > 0)
            .and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/status")).ok())
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("VmRSS:"))
                    .and_then(|value| value.split_whitespace().next()?.parse().ok())
            });
        Self {
            manager_error,
            widget_version,
            config,
            service,
            timer,
            guard,
            rss_kib,
            log,
        }
    }

    fn installed(&self) -> bool {
        self.service.get("LoadState") == "loaded" && self.timer.get("LoadState") == "loaded"
    }

    fn active(&self) -> &str {
        self.service.get("ActiveState")
    }

    fn autostart(&self) -> bool {
        matches!(
            self.timer.get("UnitFileState"),
            "enabled" | "enabled-runtime"
        )
    }

    fn service_summary(&self) -> String {
        if let Some(error) = &self.manager_error {
            return format!("Cannot reach the user service manager: {error}");
        }
        if self.service.get("LoadState") != "loaded" {
            return "Not installed. Run scripts/install.sh from the zDesk folder.".into();
        }
        match self.active() {
            "active" => {
                let mut text = format!("Running · PID {}", self.service.get("MainPID"));
                if let Some(kib) = self.rss_kib {
                    text.push_str(&format!(" · {:.1} MiB RAM", kib as f64 / 1024.0));
                }
                text
            }
            "activating" => "Starting: waiting until the GNOME session is ready".into(),
            "deactivating" => "Stopping…".into(),
            _ => match self.service.get("Result") {
                "success" | "" => "Stopped".into(),
                result => format!(
                    "Stopped with an error ({result}, exit status {}). See the log below.",
                    self.service.get("ExecMainStatus")
                ),
            },
        }
    }

    fn service_details(&self) -> String {
        if let Some(error) = &self.manager_error {
            return format!("systemctl --user is unavailable: {error}");
        }
        if self.service.get("LoadState") != "loaded" {
            return "zdesk.service is not installed".into();
        }
        let mut text = format!(
            "{} ({}) · last result {} · restarts {} · timer {}",
            self.active(),
            self.service.get("SubState"),
            self.service.get("Result"),
            self.service.get("NRestarts"),
            self.timer.get("UnitFileState"),
        );
        let since = self.service.get("ActiveEnterTimestamp");
        if !since.is_empty() && self.active() == "active" {
            text.push_str(&format!(" · since {since}"));
        }
        text
    }

    fn guard_summary(&self) -> (String, bool) {
        match &self.guard {
            None => (
                "Ready. If a start fails or is interrupted, autostart pauses until you reset it."
                    .into(),
                false,
            ),
            Some(_) if matches!(self.active(), "active" | "activating") => (
                "Armed for this start; it clears itself after 60 seconds of stable running.".into(),
                false,
            ),
            Some(boot) => (
                format!(
                    "Autostart paused: an earlier start did not finish cleanly (boot {}). \
                     Check the log, then press Reset.",
                    boot.get(..8).unwrap_or(boot)
                ),
                true,
            ),
        }
    }

    fn version_summary(&self) -> String {
        let settings = env!("CARGO_PKG_VERSION");
        match &self.widget_version {
            Ok(text) => {
                let widget = text.strip_prefix("zDesk ").unwrap_or(text);
                if widget == settings {
                    format!("zDesk {settings} (widget and Settings)")
                } else {
                    format!(
                        "Widget {widget} · Settings {settings}: versions differ; \
                         reinstall both with the install scripts"
                    )
                }
            }
            Err(error) => format!("Settings {settings} · widget: {error}"),
        }
    }

    fn report(&self) -> String {
        let mut lines = vec![
            format!("zDesk diagnostics ({})", self.version_summary()),
            format!("Service: {}", self.service_summary()),
            format!("Service details: {}", self.service_details()),
            format!(
                "Autostart timer: {} ({})",
                self.timer.get("UnitFileState"),
                self.timer.get("ActiveState")
            ),
            format!("Recovery guard: {}", self.guard_summary().0),
            match &self.config {
                Ok(text) => format!("Configuration: {text}"),
                Err(error) => format!("Configuration error: {error}"),
            },
            "Recent log:".into(),
        ];
        lines.extend(self.log.iter().map(|line| format!("  {line}")));
        lines.join("\n")
    }
}

/// Startup & Service and Status & Diagnostics groups for the Settings window.
pub struct System {
    pub startup: adw::PreferencesGroup,
    pub diagnostics: adw::PreferencesGroup,
    autostart: adw::SwitchRow,
    widget: adw::ActionRow,
    start: gtk::Button,
    stop: gtk::Button,
    restart: gtk::Button,
    guard: adw::ActionRow,
    reset: gtk::Button,
    version: adw::ActionRow,
    service: adw::ActionRow,
    config: adw::ActionRow,
    log: adw::ExpanderRow,
    log_rows: RefCell<Vec<adw::ActionRow>>,
    report: RefCell<String>,
    // The switch is also set from code; that must not run enable/disable.
    updating: Cell<bool>,
    refreshing: Cell<bool>,
    refresh_again: Cell<bool>,
    toast: Box<dyn Fn(&str)>,
}

fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    // Dynamic text (paths, journal lines) must not be parsed as markup.
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_subtitle_selectable(true);
    row
}

fn button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_valign(gtk::Align::Center);
    button
}

impl System {
    pub fn new(toast: impl Fn(&str) + 'static) -> Rc<Self> {
        let startup = adw::PreferencesGroup::new();
        startup.set_title("Startup &amp; Service");
        startup.set_description(Some(
            "zDesk starts after GNOME has finished logging in and Xwayland has been running \
             for a few seconds; it never starts Xwayland itself. The recovery guard skips \
             autostart if an earlier start did not finish cleanly.",
        ));
        let autostart = adw::SwitchRow::new();
        autostart.set_use_markup(false);
        autostart.set_title("Start automatically after login");
        autostart.set_subtitle("Reading status…");
        startup.add(&autostart);

        let widget = row("Desktop widget", "Reading status…");
        let (start, stop, restart) = (button("Start"), button("Stop"), button("Restart"));
        widget.add_suffix(&start);
        widget.add_suffix(&stop);
        widget.add_suffix(&restart);
        startup.add(&widget);

        let guard = row("Recovery guard", "Reading status…");
        let reset = button("Reset");
        guard.add_suffix(&reset);
        startup.add(&guard);

        let diagnostics = adw::PreferencesGroup::new();
        diagnostics.set_title("Status &amp; Diagnostics");
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_tooltip_text(Some("Refresh status"));
        refresh.add_css_class("flat");
        let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
        copy.set_tooltip_text(Some("Copy a diagnostics report"));
        copy.add_css_class("flat");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.append(&copy);
        header.append(&refresh);
        diagnostics.set_header_suffix(Some(&header));
        let version = row("Version", "Reading…");
        let service = row("Service details", "Reading…");
        let config = row("Configuration", "Reading…");
        let log = adw::ExpanderRow::new();
        log.set_use_markup(false);
        log.set_title("Recent log (this boot)");
        diagnostics.add(&version);
        diagnostics.add(&service);
        diagnostics.add(&config);
        diagnostics.add(&log);

        let system = Rc::new(Self {
            startup,
            diagnostics,
            autostart,
            widget,
            start,
            stop,
            restart,
            guard,
            reset,
            version,
            service,
            config,
            log,
            log_rows: RefCell::new(Vec::new()),
            report: RefCell::new(String::new()),
            updating: Cell::new(false),
            refreshing: Cell::new(false),
            refresh_again: Cell::new(false),
            toast: Box::new(toast),
        });

        let weak = Rc::downgrade(&system);
        system.autostart.connect_active_notify(move |switch| {
            let Some(system) = weak.upgrade() else { return };
            if system.updating.get() {
                return;
            }
            let enable = switch.is_active();
            system.action(
                if enable {
                    "Autostart on. zDesk will start at the next login; it is not started now."
                } else {
                    "Autostart off. The widget currently on screen keeps running."
                },
                if enable {
                    &[&["enable", TIMER]]
                } else {
                    // Stopping the timer only cancels a pending start.
                    &[&["disable", TIMER], &["stop", TIMER]]
                },
            );
        });
        for (button, message, command) in [
            (&system.start, "zDesk started.", "start"),
            (&system.stop, "zDesk stopped.", "stop"),
            (&system.restart, "zDesk restarted.", "restart"),
        ] {
            let weak = Rc::downgrade(&system);
            button.connect_clicked(move |_| {
                if let Some(system) = weak.upgrade() {
                    system.action(message, &[&[command, SERVICE]]);
                }
            });
        }
        let weak = Rc::downgrade(&system);
        system.reset.connect_clicked(move |_| {
            if let Some(system) = weak.upgrade() {
                system.reset_guard();
            }
        });
        let weak = Rc::downgrade(&system);
        refresh.connect_clicked(move |_| {
            if let Some(system) = weak.upgrade() {
                system.refresh();
            }
        });
        let weak = Rc::downgrade(&system);
        copy.connect_clicked(move |button| {
            if let Some(system) = weak.upgrade() {
                button.clipboard().set_text(&system.report.borrow());
                (system.toast)("Diagnostics copied to the clipboard");
            }
        });
        system.refresh();
        system
    }

    /// Re-read every status value without blocking the window.
    pub fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.refresh_again.set(true);
            return;
        }
        let system = Rc::clone(self);
        adw::glib::spawn_future_local(async move {
            loop {
                system.refresh_again.set(false);
                let snapshot = Snapshot::collect().await;
                system.show(&snapshot);
                if !system.refresh_again.get() {
                    break;
                }
            }
            system.refreshing.set(false);
        });
    }

    fn set_controls_sensitive(&self, sensitive: bool) {
        for widget in [
            self.start.upcast_ref::<gtk::Widget>(),
            self.stop.upcast_ref(),
            self.restart.upcast_ref(),
            self.reset.upcast_ref(),
            self.autostart.upcast_ref(),
        ] {
            widget.set_sensitive(sensitive);
        }
    }

    /// Run one or more systemctl commands in order, then refresh.
    fn action(self: &Rc<Self>, success: &'static str, commands: &[&[&'static str]]) {
        let commands: Vec<Vec<&'static str>> = commands.iter().map(|c| c.to_vec()).collect();
        self.set_controls_sensitive(false);
        let system = Rc::clone(self);
        adw::glib::spawn_future_local(async move {
            let mut failure = None;
            for command in &commands {
                match systemctl(command).await {
                    Ok(output) if output.success => {}
                    Ok(output) => failure = Some(output.message().to_owned()),
                    Err(error) => failure = Some(error),
                }
                if failure.is_some() {
                    break;
                }
            }
            let is_start = commands.first().and_then(|c| c.first()).copied() == Some("start");
            match failure {
                Some(error) => (system.toast)(&format!("Failed: {error}")),
                None => {
                    // A start is skipped silently when the recovery guard is pending.
                    let skipped = is_start
                        && guard_marker().symlink_metadata().is_ok()
                        && systemctl(&["is-active", SERVICE])
                            .await
                            .is_ok_and(|output| output.stdout != "active");
                    if skipped {
                        (system.toast)("Start skipped by the recovery guard. Press Reset first.");
                    } else {
                        (system.toast)(success);
                    }
                }
            }
            system.set_controls_sensitive(true);
            system.refresh();
        });
    }

    fn reset_guard(self: &Rc<Self>) {
        self.set_controls_sensitive(false);
        let system = Rc::clone(self);
        adw::glib::spawn_future_local(async move {
            let script = guard_script();
            let result = if script.exists() {
                run(script.as_os_str(), &["reset"])
                    .await
                    .and_then(|output| {
                        if output.success {
                            Ok(())
                        } else {
                            Err(output.message().to_owned())
                        }
                    })
            } else {
                std::fs::remove_file(guard_marker()).map_err(|error| error.to_string())
            };
            match result {
                Ok(()) => (system.toast)("Recovery guard reset; autostart may run again."),
                Err(error) => (system.toast)(&format!("Could not reset the guard: {error}")),
            }
            system.set_controls_sensitive(true);
            system.refresh();
        });
    }

    fn show(&self, snapshot: &Snapshot) {
        let installed = snapshot.installed();
        let active = matches!(snapshot.active(), "active" | "activating");

        self.updating.set(true);
        self.autostart.set_active(snapshot.autostart());
        self.updating.set(false);
        self.autostart.set_subtitle(if !installed {
            "zDesk's user units are not installed."
        } else if snapshot.autostart() {
            "On: starts a few seconds after login, once GNOME is ready."
        } else {
            "Off: start zDesk here or turn this on for the next login."
        });
        self.autostart.set_sensitive(installed);

        self.widget.set_subtitle(&snapshot.service_summary());
        self.start.set_visible(installed && !active);
        self.stop.set_visible(active);
        self.restart.set_visible(snapshot.active() == "active");

        let (guard, can_reset) = snapshot.guard_summary();
        self.guard.set_subtitle(&guard);
        self.reset.set_visible(can_reset);

        self.version.set_subtitle(&snapshot.version_summary());
        self.service.set_subtitle(&snapshot.service_details());
        match &snapshot.config {
            Ok(_) => {
                self.config
                    .set_subtitle("Valid (checked by the installed widget)");
                self.config.remove_css_class("error");
            }
            Err(error) => {
                self.config.set_subtitle(error);
                self.config.add_css_class("error");
            }
        }

        for old in self.log_rows.borrow_mut().drain(..) {
            self.log.remove(&old);
        }
        let mut rows = self.log_rows.borrow_mut();
        if snapshot.log.is_empty() {
            let line = row("No zDesk messages since boot", "");
            self.log.add_row(&line);
            rows.push(line);
        }
        for text in &snapshot.log {
            let line = adw::ActionRow::new();
            line.set_use_markup(false);
            line.set_title(text);
            line.set_title_lines(3);
            line.set_title_selectable(true);
            let lower = text.to_lowercase();
            if [
                "error",
                "fail",
                "cannot",
                "skipped",
                "unexpected",
                "invalid",
            ]
            .iter()
            .any(|word| lower.contains(word))
            {
                line.add_css_class("error");
            }
            self.log.add_row(&line);
            rows.push(line);
        }
        self.log
            .set_subtitle(&format!("{} line(s)", snapshot.log.len()));
        *self.report.borrow_mut() = snapshot.report();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemctl_properties_are_parsed() {
        let properties =
            Properties::parse("ActiveState=active\nMainPID=1234\nActiveEnterTimestamp=Sun a=b\n");
        assert_eq!(properties.get("ActiveState"), "active");
        assert_eq!(properties.get("MainPID"), "1234");
        assert_eq!(properties.get("ActiveEnterTimestamp"), "Sun a=b");
        assert_eq!(properties.get("Missing"), "");
    }

    fn snapshot(active: &str, result: &str, guard: Option<&str>) -> Snapshot {
        Snapshot {
            manager_error: None,
            widget_version: Ok(format!("zDesk {}", env!("CARGO_PKG_VERSION"))),
            config: Ok("ok".into()),
            service: Properties::parse(&format!(
                "LoadState=loaded\nActiveState={active}\nResult={result}\nMainPID=42\nExecMainStatus=1"
            )),
            timer: Properties::parse("LoadState=loaded\nUnitFileState=enabled"),
            guard: guard.map(str::to_owned),
            rss_kib: Some(4096),
            log: vec![],
        }
    }

    #[test]
    fn summaries_describe_the_service_state() {
        assert_eq!(
            snapshot("active", "success", None).service_summary(),
            "Running · PID 42 · 4.0 MiB RAM"
        );
        assert!(snapshot("failed", "exit-code", None)
            .service_summary()
            .contains("exit-code"));
        assert_eq!(
            snapshot("inactive", "success", None).service_summary(),
            "Stopped"
        );
        assert!(snapshot("inactive", "success", None).autostart());
    }

    #[test]
    fn reset_is_offered_only_for_a_stale_marker() {
        assert!(!snapshot("inactive", "success", None).guard_summary().1);
        assert!(
            !snapshot("active", "success", Some("boot"))
                .guard_summary()
                .1
        );
        assert!(
            snapshot("failed", "exit-code", Some("boot"))
                .guard_summary()
                .1
        );
    }

    #[test]
    fn matching_versions_are_reported_once() {
        let text = snapshot("active", "success", None).version_summary();
        assert!(!text.contains("differ"), "{text}");
    }

    #[test]
    fn guard_marker_detects_missing_empty_and_valid_files() {
        let dir = std::env::temp_dir().join(format!("zdesk-sys-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("startup-pending");
        assert_eq!(read_guard_marker(&marker), None);
        std::fs::write(&marker, "\n").unwrap();
        assert_eq!(read_guard_marker(&marker).as_deref(), Some("unknown"));
        std::fs::write(&marker, "boot-1234\n").unwrap();
        assert_eq!(read_guard_marker(&marker).as_deref(), Some("boot-1234"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
