//! On-demand preferences window. The desktop widget never links GTK or Adwaita.

mod changelog;
mod store;
mod system;

use adw::gtk;
use adw::prelude::*;
use gtk::{Orientation, PolicyType};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use store::{Store, THEME_PRESETS, TIME_FORMATS};
use system::System;

enum Editor {
    Float(adw::SpinRow),
    Integer(adw::SpinRow),
    Text(adw::EntryRow),
    /// A drop-down whose position maps to one of these stored values.
    Choice(adw::ComboRow, &'static [&'static str]),
    Switch(adw::SwitchRow),
}

#[derive(PartialEq)]
enum FieldValue {
    Float(f64),
    Integer(i64),
    Text(String),
    Bool(bool),
}

struct Field {
    section: &'static str,
    key: &'static str,
    editor: Editor,
    initial: FieldValue,
}

impl Field {
    fn current_value(&self) -> FieldValue {
        match &self.editor {
            Editor::Float(row) => FieldValue::Float(row.value()),
            Editor::Integer(row) => FieldValue::Integer(row.value().round() as i64),
            Editor::Text(row) => FieldValue::Text(row.text().to_string()),
            Editor::Switch(row) => FieldValue::Bool(row.is_active()),
            Editor::Choice(row, values) => {
                // GTK reports u32::MAX when nothing is selected.
                let value = values.get(row.selected() as usize).unwrap_or(&values[0]);
                FieldValue::Text((*value).to_owned())
            }
        }
    }

    fn save(&self, store: &mut Store, value: FieldValue) -> Result<(), String> {
        match (value, &self.editor) {
            (FieldValue::Float(value), _) => store.set_f64(self.section, self.key, value),
            (FieldValue::Integer(value), _) => store.set_i64(self.section, self.key, value),
            // These three keys may be absent from older files and are added on save.
            (FieldValue::Text(value), Editor::Choice(..)) if self.section == "theme" => {
                store.set_theme_preset(&value)
            }
            (FieldValue::Text(value), Editor::Choice(..)) => store.set_clock_format(&value),
            (FieldValue::Text(value), _) => store.set_text(self.section, self.key, &value),
            (FieldValue::Bool(value), _) => store.set_rings_enabled(value),
        }
    }
}

/// Builds rows bound to configuration keys and remembers their initial values.
struct Form<'a> {
    store: &'a Store,
    fields: Vec<Field>,
}

impl Form<'_> {
    fn push(&mut self, section: &'static str, key: &'static str, editor: Editor) {
        let field = Field {
            section,
            key,
            initial: FieldValue::Integer(0),
            editor,
        };
        let initial = field.current_value();
        self.fields.push(Field { initial, ..field });
    }

    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        group: &adw::PreferencesGroup,
        section: &'static str,
        key: &'static str,
        title: &str,
        (minimum, maximum, step): (f64, f64, f64),
    ) -> Result<(), String> {
        let value = self.store.get_f64(section, key)?;
        let row = spin_row(title, minimum.min(value), maximum.max(value), step, value);
        row.set_digits(2);
        group.add(&row);
        self.push(section, key, Editor::Float(row));
        Ok(())
    }

    fn integer(
        &mut self,
        group: &adw::PreferencesGroup,
        section: &'static str,
        key: &'static str,
        title: &str,
        (minimum, maximum, step): (f64, f64, f64),
    ) -> Result<(), String> {
        let value = self.store.get_i64(section, key)? as f64;
        let row = spin_row(title, minimum.min(value), maximum.max(value), step, value);
        group.add(&row);
        self.push(section, key, Editor::Integer(row));
        Ok(())
    }

    fn text(
        &mut self,
        group: &adw::PreferencesGroup,
        section: &'static str,
        key: &'static str,
        title: &str,
    ) -> Result<(), String> {
        let row = adw::EntryRow::new();
        row.set_title(title);
        row.set_text(&self.store.get_text(section, key)?);
        group.add(&row);
        self.push(section, key, Editor::Text(row));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn choice(
        &mut self,
        group: &adw::PreferencesGroup,
        section: &'static str,
        key: &'static str,
        title: &str,
        labels: &[&str],
        values: &'static [&'static str],
        current: &str,
    ) -> Result<adw::ComboRow, String> {
        let selected = values
            .iter()
            .position(|value| *value == current)
            .ok_or_else(|| format!("Unknown {section}.{key}: {current}"))?;
        let row = adw::ComboRow::new();
        row.set_title(title);
        row.set_model(Some(&gtk::StringList::new(labels)));
        row.set_selected(selected as u32);
        group.add(&row);
        self.push(section, key, Editor::Choice(row.clone(), values));
        Ok(row)
    }
}

fn spin_row(title: &str, minimum: f64, maximum: f64, step: f64, value: f64) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(minimum, maximum, step);
    row.set_title(title);
    row.set_numeric(true);
    row.set_value(value);
    row
}

fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.set_title(title);
    group.set_description(Some(description));
    group
}

fn main() {
    // The on-demand editor needs no GPU renderer; Cairo uses less memory here.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let application = adw::Application::builder()
        .application_id("id.lamayuda.zDesk.Settings")
        .build();
    let about_action = adw::gio::SimpleAction::new("about", None);
    let about_app = application.clone();
    about_action.connect_activate(move |_, _| {
        if let Some(window) = about_app.active_window() {
            let dialog = adw::AboutDialog::builder()
                .application_name("zDesk")
                .application_icon("id.lamayuda.zDesk.Settings")
                .developer_name("Azis Lamayuda")
                .version(env!("CARGO_PKG_VERSION"))
                .comments("Created by Azis Lamayuda")
                .build();
            dialog.present(Some(&window));
        }
    });
    application.add_action(&about_action);
    let changelog_action = adw::gio::SimpleAction::new("changelog", None);
    let changelog_app = application.clone();
    changelog_action.connect_activate(move |_, _| {
        if let Some(window) = changelog_app.active_window() {
            changelog::show(&window);
        }
    });
    application.add_action(&changelog_action);
    application.connect_activate(build_window);
    application.run();
}

fn build_window(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    let store = match Store::open() {
        Ok(store) => store,
        Err(error) => {
            show_open_error(app, &error);
            return;
        }
    };
    let (groups, fields) = match build_fields(&store) {
        Ok(controls) => controls,
        Err(error) => {
            show_open_error(app, &error);
            return;
        }
    };

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("zDesk", "Display Settings")));
    let menu = adw::gio::Menu::new();
    menu.append(Some("About zDesk"), Some("app.about"));
    menu.append(Some("Changelog"), Some("app.changelog"));
    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("open-menu-symbolic");
    menu_button.set_tooltip_text(Some("Application menu"));
    menu_button.set_menu_model(Some(&menu));
    header.pack_end(&menu_button);

    let overlay = adw::ToastOverlay::new();
    let system = System::new({
        let overlay = overlay.clone();
        move |message| overlay.add_toast(adw::Toast::new(message))
    });

    let column = gtk::Box::new(Orientation::Vertical, 24);
    column.set_margin_top(24);
    column.set_margin_bottom(24);
    column.set_margin_start(24);
    column.set_margin_end(24);
    column.append(&system.startup);
    for group in groups {
        column.append(&group);
    }
    column.append(&system.diagnostics);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&column));

    let save_button = gtk::Button::with_label("Save & Apply");
    save_button.add_css_class("suggested-action");
    let status = gtk::Label::new(Some(
        "Settings apply to every monitor. Save to apply your changes.",
    ));
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.add_css_class("dim-label");
    let footer = gtk::Box::new(Orientation::Horizontal, 16);
    footer.set_margin_start(24);
    footer.set_margin_end(24);
    footer.set_margin_top(12);
    footer.set_margin_bottom(18);
    footer.append(&status);
    footer.append(&save_button);

    let shell = gtk::Box::new(Orientation::Vertical, 0);
    shell.append(&header);
    shell.append(&scroll);
    shell.append(&footer);
    overlay.set_child(Some(&shell));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .default_width(640)
        .default_height(740)
        .content(&overlay)
        .build();

    let store = Rc::new(RefCell::new(store));
    let fields = Rc::new(RefCell::new(fields));
    save_button.connect_clicked({
        let save_button = save_button.clone();
        move |_| {
            save_button.set_sensitive(false);
            let result = (|| -> Result<bool, String> {
                let mut store = store.borrow_mut();
                store.reset_draft()?;
                let mut changed = false;
                for field in fields.borrow().iter() {
                    let value = field.current_value();
                    if value != field.initial {
                        changed = true;
                        field.save(&mut store, value)?;
                    }
                }
                if changed {
                    store.save()?;
                }
                Ok(changed)
            })();

            match result {
                Ok(changed) => {
                    if changed {
                        for field in fields.borrow_mut().iter_mut() {
                            field.initial = field.current_value();
                        }
                        status.set_text("Configuration saved. Checking whether zDesk is running…");
                    } else {
                        status.set_text("No new edits. Checking whether zDesk needs to reload…");
                    }
                    apply_when_running(
                        save_button.clone(),
                        status.clone(),
                        overlay.clone(),
                        Rc::clone(&system),
                    );
                }
                Err(error) => {
                    status.set_text(&format!("Not saved: {error}"));
                    overlay.add_toast(adw::Toast::new("Check the setting values"));
                    save_button.set_sensitive(true);
                }
            }
        }
    });

    window.present();
}

fn build_fields(store: &Store) -> Result<(Vec<adw::PreferencesGroup>, Vec<Field>), String> {
    let mut groups = Vec::new();
    let mut form = Form {
        store,
        fields: Vec::new(),
    };

    let appearance = group("Appearance", "Presets recolor every zDesk widget. Default and Custom use your saved per-widget colors; changing a preset never overwrites them.");
    let theme = form.choice(
        &appearance,
        "theme",
        "preset",
        "Theme preset",
        &["Default", "Minimal Dark", "Nord", "Cyberpunk", "Custom"],
        &THEME_PRESETS,
        &store.theme_preset()?,
    )?;
    let has_rings = store.get_i64("rings_window", "width").is_ok();
    let show_rings = if has_rings {
        let row = adw::SwitchRow::new();
        row.set_title("Show rings");
        row.set_subtitle("Off: no ring windows and no sensor reads. Ring settings stay saved.");
        row.set_active(store.rings_enabled()?);
        Some(row)
    } else {
        None
    };
    add_theme_preview(&appearance, &theme, show_rings.as_ref(), store)?;
    groups.push(appearance);

    let main_width = store.get_i64("window", "width")?;
    let main_height = store.get_i64("window", "height")?;
    let offsets = (-2000.0, 2000.0, 1.0);
    let main_x = (0.0, (main_width - 1) as f64, 1.0);
    let main_y = (0.0, (main_height - 1) as f64, 1.0);
    let font_size = (4.0, 256.0, 0.5);

    let position = group(
        "Main position",
        "Pixel offset from the center of each monitor.",
    );
    form.integer(
        &position,
        "window",
        "offset_x",
        "Move right / left",
        offsets,
    )?;
    form.integer(&position, "window", "offset_y", "Move down / up", offsets)?;
    groups.push(position);

    let clock = group("Clock", "The center stays fixed when the font size changes. Large text may extend beyond the widget area.");
    form.choice(
        &clock,
        "clock",
        "format",
        "Time format",
        &["24-hour", "12-hour (AM / PM)"],
        &TIME_FORMATS,
        &store.clock_format()?,
    )?;
    form.text(&clock, "clock", "font_path", "Clock font path")?;
    form.number(&clock, "clock", "font_size", "Clock font size", font_size)?;
    form.integer(&clock, "clock", "center_x", "Horizontal position", main_x)?;
    form.integer(&clock, "clock", "center_y", "Vertical position", main_y)?;
    form.text(
        &clock,
        "clock",
        "color",
        "Clock color (#RRGGBB or #RRGGBBAA)",
    )?;
    groups.push(clock);

    if store.get_f64("weekday", "label_font_size").is_ok() {
        let weekday = group("Weekday", "Day labels above the clock.");
        form.text(&weekday, "weekday", "label_font_path", "Weekday font path")?;
        form.number(
            &weekday,
            "weekday",
            "label_font_size",
            "Day label font size",
            font_size,
        )?;
        for (key, title) in [
            ("label_color", "Label color"),
            ("inactive_color", "Inactive dot color"),
            ("active_color_mon_wed", "Monday–Wednesday dot color"),
            ("active_color_thu_sat", "Thursday–Saturday dot color"),
            ("active_color_sun", "Sunday dot color"),
        ] {
            form.text(&weekday, "weekday", key, title)?;
        }
        groups.push(weekday);
    }

    if store.get_f64("greeting", "font_size").is_ok() {
        let greeting = group(
            "Greeting",
            "Text below the clock, positioned within the main widget area.",
        );
        form.text(&greeting, "greeting", "font_path", "Greeting font path")?;
        form.number(
            &greeting,
            "greeting",
            "font_size",
            "Greeting font size",
            font_size,
        )?;
        form.integer(
            &greeting,
            "greeting",
            "center_x",
            "Horizontal position",
            main_x,
        )?;
        form.integer(
            &greeting,
            "greeting",
            "center_y",
            "Vertical position",
            main_y,
        )?;
        for (key, title) in [
            ("morning_text", "Morning greeting"),
            ("afternoon_text", "Afternoon greeting"),
            ("evening_text", "Evening greeting"),
            ("night_text", "Night greeting"),
            ("name", "Name in greeting"),
            ("suffix", "Greeting suffix (can be blank)"),
        ] {
            form.text(&greeting, "greeting", key, title)?;
        }
        for (key, title) in [
            ("morning_start", "Morning starts (hour)"),
            ("afternoon_start", "Afternoon starts (hour)"),
            ("evening_start", "Evening starts (hour)"),
            ("night_start", "Night starts (hour)"),
        ] {
            form.integer(&greeting, "greeting", key, title, (0.0, 23.0, 1.0))?;
        }
        add_greeting_preview(&greeting, &form.fields);
        form.text(
            &greeting,
            "greeting",
            "color",
            "Text color (#RRGGBB or #RRGGBBAA)",
        )?;
        form.text(
            &greeting,
            "greeting",
            "name_color",
            "Name color (#RRGGBB or #RRGGBBAA)",
        )?;
        groups.push(greeting);
    }

    if let Ok(ring_width) = store.get_i64("rings_window", "width") {
        let position = group(
            "Ring position",
            "Offset from the bottom edge and center of each monitor.",
        );
        form.integer(
            &position,
            "rings_window",
            "offset_x",
            "Move right / left",
            offsets,
        )?;
        form.integer(
            &position,
            "rings_window",
            "offset_y",
            "Move down / up",
            offsets,
        )?;
        groups.push(position);

        let rings = group(
            "Rings and sensors",
            "CPU, temperature, RAM, and refresh interval. The rings are only redrawn when a value visibly changes.",
        );
        if let Some(row) = show_rings {
            rings.add(&row);
            form.push("rings", "enabled", Editor::Switch(row));
        }
        form.text(&rings, "rings", "font_path", "Ring font path")?;
        form.number(
            &rings,
            "rings",
            "label_font_size",
            "Label font size",
            font_size,
        )?;
        form.number(
            &rings,
            "rings",
            "value_font_size",
            "Value font size",
            font_size,
        )?;
        form.integer(
            &rings,
            "rings",
            "refresh_ms",
            "Sensor refresh (ms)",
            (250.0, 60_000.0, 250.0),
        )?;
        for (key, title) in [
            ("label_color", "Label color (#RRGGBB or #RRGGBBAA)"),
            ("value_color", "Value color (#RRGGBB or #RRGGBBAA)"),
            (
                "background_color",
                "Ring background (#RRGGBBAA for opacity)",
            ),
        ] {
            form.text(&rings, "rings", key, title)?;
        }
        for (section, title) in [
            ("rings.cpu", "CPU ring color"),
            ("rings.temperature", "Temperature ring color"),
            ("rings.ram", "RAM ring color"),
        ] {
            form.text(&rings, section, "foreground_color", title)?;
        }
        groups.push(rings);

        let radius = store.get_f64("rings", "radius")?;
        let thickness = store.get_f64("rings", "thickness")?;
        let margin = (radius + thickness / 2.0).ceil();
        let spacing = group(
            "Ring spacing",
            "Horizontal center of each ring within the ring widget area.",
        );
        for (section, label) in [
            ("rings.cpu", "CPU"),
            ("rings.temperature", "Temperature"),
            ("rings.ram", "RAM"),
        ] {
            form.integer(
                &spacing,
                section,
                "center_x",
                label,
                (margin, ring_width as f64 - margin - 1.0, 1.0),
            )?;
        }
        groups.push(spacing);
    }

    Ok((groups, form.fields))
}

/// Sample text in the colors of the selected preset.
fn add_theme_preview(
    group: &adw::PreferencesGroup,
    theme: &adw::ComboRow,
    show_rings: Option<&adw::SwitchRow>,
    store: &Store,
) -> Result<(), String> {
    let preview = adw::ActionRow::new();
    preview.set_title("Theme preview");
    preview.set_subtitle("Colors apply to Clock, Weekday, Greeting, and CPU / TEMP / RAM rings.");
    let preview_text = gtk::Label::new(None);
    preview.add_suffix(&preview_text);
    // Pango color markup takes six-digit RGB; drop any alpha and reject
    // anything that is not a plain hex color.
    let rgb = |value: String, fallback: &'static str| -> String {
        match value.get(..7) {
            Some(color)
                if color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                color.to_owned()
            }
            _ => fallback.to_owned(),
        }
    };
    let base_text = rgb(store.get_text("clock", "color")?, "#FFF1E6");
    let base_accent = rgb(
        store
            .get_text("rings.cpu", "foreground_color")
            .unwrap_or_default(),
        "#FF6464",
    );
    let update = {
        let theme = theme.clone();
        let show_rings = show_rings.cloned();
        move || {
            let (text, accent) = match theme.selected() {
                1 => ("#E5E7EB", "#A3A3A3"),
                2 => ("#ECEFF4", "#88C0D0"),
                3 => ("#F2EBFF", "#DB56EF"),
                _ => (base_text.as_str(), base_accent.as_str()),
            };
            let rings = if show_rings.as_ref().is_some_and(|row| row.is_active()) {
                format!("  <span foreground='{accent}'>CPU  TEMP  RAM</span>")
            } else {
                String::new()
            };
            preview_text.set_markup(&format!(
                "<span foreground='{text}' size='large'>09:41</span>{rings}"
            ));
        }
    };
    update();
    theme.connect_selected_notify({
        let update = update.clone();
        move |_| update()
    });
    if let Some(row) = show_rings {
        row.connect_active_notify(move |_| update());
    }
    group.add(&preview);
    Ok(())
}

/// Live preview of all four custom greetings as the user types.
fn add_greeting_preview(group: &adw::PreferencesGroup, fields: &[Field]) {
    let entries: Vec<(&'static str, adw::EntryRow)> = fields
        .iter()
        .filter(|field| field.section == "greeting")
        .filter_map(|field| match &field.editor {
            Editor::Text(row) => Some((field.key, row.clone())),
            _ => None,
        })
        .collect();
    let preview = adw::ActionRow::new();
    // The user's own text is shown literally, never parsed as markup.
    preview.set_use_markup(false);
    preview.set_title("Live greeting preview");
    let update = {
        let preview = preview.clone();
        let entries = entries.clone();
        move || {
            let get = |key: &str| {
                entries
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, row)| row.text().to_string())
                    .unwrap_or_default()
            };
            let (name, suffix) = (get("name"), get("suffix"));
            let lines: Vec<String> = [
                "morning_text",
                "afternoon_text",
                "evening_text",
                "night_text",
            ]
            .iter()
            .map(|key| format!("{}{name}{suffix}", get(key)))
            .collect();
            preview.set_subtitle(&lines.join("\n"));
        }
    };
    update();
    for (_, row) in entries {
        let update = update.clone();
        row.connect_changed(move |_| update());
    }
    group.add(&preview);
}

fn show_open_error(app: &adw::Application, error: &str) {
    let text = gtk::Label::new(Some(&format!("Settings could not be opened:\n{error}")));
    text.set_wrap(true);
    text.set_selectable(true);
    text.set_margin_top(32);
    text.set_margin_bottom(32);
    text.set_margin_start(32);
    text.set_margin_end(32);
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("zDesk Settings")
        .default_width(480)
        .default_height(220)
        .content(&text)
        .build();
    window.present();
}

/// Restart a running widget so it reads the saved file; never start one.
fn apply_when_running(
    button: gtk::Button,
    status: gtk::Label,
    overlay: adw::ToastOverlay,
    system: Rc<System>,
) {
    adw::glib::spawn_future_local(async move {
        let toast = |message: &str| overlay.add_toast(adw::Toast::new(message));
        let state = system::systemctl(&["is-active", "zdesk.service"]).await;
        match state.as_ref().map(|output| output.stdout.as_str()) {
            Ok("activating") => {
                status.set_text("Saved. The widget is starting. Wait until it is active, then press Save & Apply again.");
                toast("Settings saved");
            }
            Ok("inactive" | "failed" | "deactivating" | "unknown") => {
                status.set_text(
                    "Saved. zDesk is not running; the settings will apply on its next start.",
                );
                toast("Settings saved");
            }
            Ok("active") => {
                status.set_text("Restarting zDesk…");
                match system::systemctl(&["try-restart", "zdesk.service"]).await {
                    Ok(output) if output.success => {
                        adw::glib::timeout_future_seconds(2).await;
                        match system::systemctl(&["is-active", "zdesk.service"]).await {
                            Ok(output) if output.stdout == "active" => {
                                status.set_text("Saved. zDesk is running with the new settings.");
                                toast("Changes applied");
                            }
                            Ok(output) => {
                                status.set_text(&format!(
                                    "Configuration saved, but zDesk is not active: {}",
                                    output.message()
                                ));
                                toast("Check zDesk status below");
                            }
                            Err(error) => {
                                status.set_text(&format!(
                                    "Configuration saved, but zDesk is not active: {error}"
                                ));
                                toast("Check zDesk status below");
                            }
                        }
                    }
                    Ok(output) => {
                        status.set_text(&format!(
                            "Configuration saved, but the widget did not reload: {}",
                            output.message()
                        ));
                        toast("Try applying again");
                    }
                    Err(error) => {
                        status.set_text(&format!(
                            "Configuration saved, but the widget did not reload: {error}"
                        ));
                        toast("Try applying again");
                    }
                }
            }
            Ok(other) => {
                status.set_text(&format!(
                    "Configuration saved. Could not check the service status: {other}"
                ));
                toast("Settings saved");
            }
            Err(error) => {
                status.set_text(&format!(
                    "Configuration saved. Could not check the service status: {error}"
                ));
                toast("Settings saved");
            }
        }
        button.set_sensitive(true);
        system.refresh();
    });
}
