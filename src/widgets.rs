use crate::clock::{self, LocalClock};
use crate::config::{Greeting, Ring, Rings, Settings, TimeFormat};
use crate::lite_font::{LiteFont, PreparedText};
use crate::metrics::Metrics;
use crate::raster::Canvas;
use crate::shapes;
use crate::AppResult;
use std::fmt::Write;

/// Fixed clock font size, decided once at startup. The 24-hour clock keeps
/// its configured size. The 12-hour text is wider, so the
/// widest possible time is measured and the size shrunk to fit the window;
/// recomputing it every minute would cache a new set of large glyphs.
pub fn clock_font_size(font: &LiteFont, settings: &Settings) -> AppResult<f32> {
    let base = settings.clock.font_size;
    let format = settings.clock.format;
    // Validate every character the clock can show before any window exists.
    let glyphs = match format {
        TimeFormat::H24 => "0123456789:",
        TimeFormat::H12 => "0123456789: AMP",
    };
    font.validate_characters(glyphs, "clock")?;
    if format == TimeFormat::H24 {
        return Ok(base);
    }
    let available = i32::from(settings.window.width).saturating_sub(24);
    let mut widest = 0;
    for hour in 0..24 {
        for minute in 0..60 {
            let display = clock::format_time(hour, minute, format);
            let text = font.prepare_text(&display, base, 0, 0, settings.rgba)?;
            let (left, _, right, _) = text.visual_bounds();
            widest = widest.max(right - left);
        }
    }
    if widest <= available || available <= 0 {
        return Ok(base);
    }
    // Drop the full-size glyphs that were only needed for measuring.
    font.clear_cache();
    Ok((base * available as f32 / widest as f32).clamp(4.0, base))
}

pub fn prepare_clock(
    font: &LiteFont,
    size: f32,
    settings: &Settings,
    local: LocalClock,
) -> AppResult<PreparedText> {
    let display = clock::format_time(local.hour, local.minute, settings.clock.format);
    font.prepare_text(
        &display,
        size,
        settings.clock.center_x,
        settings.clock.center_y,
        settings.rgba,
    )
}

/// The weekday dots and greeting depend only on the weekday and the greeting
/// period, so the main scene is rebuilt a few times per day, not every minute.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SceneKey {
    weekday: usize,
    greeting: Option<usize>,
}

pub fn scene_key(settings: &Settings, local: LocalClock) -> SceneKey {
    SceneKey {
        weekday: local.weekday,
        greeting: settings
            .greeting
            .as_ref()
            .map(|style| greeting_period(style, local.hour)),
    }
}

/// 0 = morning, 1 = afternoon, 2 = evening, 3 = night.
fn greeting_period(style: &Greeting, hour: i32) -> usize {
    let hour = hour.clamp(0, 23) as u8;
    if hour >= style.night_start || hour < style.morning_start {
        3
    } else if hour >= style.evening_start {
        2
    } else if hour >= style.afternoon_start {
        1
    } else {
        0
    }
}

/// Greeting text, name and suffix on one baseline, centered as one run.
fn prepare_greeting(
    style: &Greeting,
    font: &LiteFont,
    prefix: &str,
) -> AppResult<Vec<PreparedText>> {
    let mut parts = Vec::with_capacity(3);
    let mut pen_x = 0.0_f32;
    for (value, color) in [
        (prefix, style.rgba),
        (style.name.as_str(), style.name_rgba),
        (style.suffix.as_str(), style.rgba),
    ] {
        if value.is_empty() {
            continue;
        }
        let text = font.prepare_text_at(value, style.font_size, pen_x.round() as i32, 0, color)?;
        pen_x += text.advance_width();
        parts.push(text);
    }
    let mut bounds = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for part in &parts {
        let (left, top, right, bottom) = part.visual_bounds();
        bounds.0 = bounds.0.min(left);
        bounds.1 = bounds.1.min(top);
        bounds.2 = bounds.2.max(right);
        bounds.3 = bounds.3.max(bottom);
    }
    let dx = style.center_x - (bounds.0 + bounds.2) / 2;
    let dy = style.center_y - (bounds.1 + bounds.3) / 2;
    for part in &mut parts {
        part.translate(dx, dy);
    }
    Ok(parts)
}

/// Weekday labels and the four greetings are fixed text, so they are laid out
/// once at startup and their font files are not kept in memory.
pub struct Fonts {
    weekday: Vec<PreparedText>,
    greetings: Vec<Vec<PreparedText>>,
    rings: Option<LiteFont>,
}

impl Fonts {
    pub fn load(settings: &Settings) -> AppResult<Self> {
        let weekday_font = settings
            .weekday
            .as_ref()
            .map(|w| LiteFont::load(&w.label_font_file))
            .transpose()?;
        let greeting_font = settings
            .greeting
            .as_ref()
            .map(|g| LiteFont::load(&g.font_file))
            .transpose()?;
        let rings = settings
            .rings
            .as_ref()
            .map(|r| LiteFont::load(&r.font_file))
            .transpose()?;

        let mut weekday = Vec::new();
        if let (Some(style), Some(font)) = (&settings.weekday, &weekday_font) {
            for (index, label) in style.labels.iter().enumerate() {
                font.validate_characters(label, &format!("weekday label {}", index + 1))?;
            }
            for (index, label) in style.labels.iter().enumerate() {
                weekday.push(font.prepare_text(
                    label,
                    style.label_font_size,
                    style.center_x[index],
                    style.label_center_y,
                    style.label_rgba,
                )?);
            }
        }
        let mut greetings = Vec::new();
        if let (Some(style), Some(font)) = (&settings.greeting, &greeting_font) {
            for (name, value) in [
                ("greeting morning_text", &style.morning_text),
                ("greeting afternoon_text", &style.afternoon_text),
                ("greeting evening_text", &style.evening_text),
                ("greeting night_text", &style.night_text),
                ("greeting name", &style.name),
                ("greeting suffix", &style.suffix),
            ] {
                font.validate_characters(value, name)?;
            }
            for prefix in [
                &style.morning_text,
                &style.afternoon_text,
                &style.evening_text,
                &style.night_text,
            ] {
                greetings.push(prepare_greeting(style, font, prefix)?);
            }
        }
        if let (Some(style), Some(font)) = (&settings.rings, &rings) {
            for (name, ring) in [
                ("rings.cpu", &style.cpu),
                ("rings.temperature", &style.temperature),
                ("rings.ram", &style.ram),
            ] {
                font.validate_characters(&ring.label, &format!("{name} label"))?;
                font.validate_characters(&ring.unit, &format!("{name} unit"))?;
            }
            font.validate_characters("0123456789-", "rings dynamic values")?;
        }

        Ok(Self {
            weekday,
            greetings,
            rings,
        })
    }

    pub fn prepare_main(&self, settings: &Settings, local: LocalClock) -> MainScene {
        let mut scene = MainScene {
            texts: self.weekday.clone(),
            dots: Vec::new(),
        };
        if let Some(style) = &settings.weekday {
            let active_index = (local.weekday + 6) % 7;
            for index in 0..style.labels.len() {
                let active = index == active_index;
                let color = if !active {
                    style.inactive_rgba
                } else if index <= 2 {
                    style.active_mon_wed_rgba
                } else if index <= 5 {
                    style.active_thu_sat_rgba
                } else {
                    style.active_sun_rgba
                };
                scene.dots.push(Dot {
                    x: style.center_x[index] as f32,
                    y: style.dot_center_y as f32,
                    radius: style.dot_radius,
                    stroke_width: style.dot_stroke_width,
                    color,
                    active,
                });
            }
        }
        if let Some(style) = &settings.greeting {
            if let Some(parts) = self.greetings.get(greeting_period(style, local.hour)) {
                scene.texts.extend(parts.iter().cloned());
            }
        }
        scene
    }

    /// Refresh numeric values while retaining the prepared labels. Returns
    /// false when neither the text nor any visible arc length changed, so the
    /// caller can skip repainting and uploading the ring windows.
    pub fn update_rings(
        &self,
        settings: &Settings,
        scene: &mut RingScene,
        metrics: &Metrics,
    ) -> AppResult<bool> {
        match (&settings.rings, &self.rings) {
            (Some(style), Some(font)) => scene.update(style, font, metrics),
            _ => Ok(false),
        }
    }

    pub fn prepare_rings(
        &self,
        settings: &Settings,
        metrics: &Metrics,
    ) -> AppResult<Option<RingScene>> {
        let (Some(style), Some(font)) = (&settings.rings, &self.rings) else {
            return Ok(None);
        };
        let visuals = [
            RingVisual::new(&style.cpu, style, font, Some(metrics.cpu_percent))?,
            RingVisual::new(&style.temperature, style, font, metrics.temp_celsius)?,
            RingVisual::new(&style.ram, style, font, Some(metrics.ram_percent))?,
        ];
        Ok(Some(RingScene {
            visuals,
            background: style.background_rgba,
            radius: style.radius,
            thickness: style.thickness,
            start_degrees: style.start_angle_degrees,
        }))
    }
}

struct Dot {
    x: f32,
    y: f32,
    radius: f32,
    stroke_width: f32,
    color: [u8; 4],
    active: bool,
}

pub struct MainScene {
    texts: Vec<PreparedText>,
    dots: Vec<Dot>,
}

impl MainScene {
    pub fn draw_strip(&self, strip: &mut Canvas, strip_y: u32) {
        for dot in &self.dots {
            shapes::dot(
                strip,
                strip_y as i32,
                dot.x,
                dot.y,
                dot.radius,
                dot.stroke_width,
                dot.color,
                dot.active,
            );
        }
        for text in &self.texts {
            text.draw_strip(strip, strip_y);
        }
    }
}

struct RingVisual {
    x: f32,
    y: f32,
    fraction: f32,
    foreground: [u8; 4],
    label: PreparedText,
    value: PreparedText,
    display: String,
    // Reused for the next reading, so sampling does not allocate.
    scratch: String,
}

impl RingVisual {
    fn new(ring: &Ring, style: &Rings, font: &LiteFont, value: Option<f32>) -> AppResult<Self> {
        let mut display = String::with_capacity(8);
        write_display(&mut display, value, &ring.unit);
        Ok(Self {
            x: ring.center_x as f32,
            y: ring.center_y as f32,
            fraction: ring_fraction(value, ring.max_value),
            foreground: ring.foreground_rgba,
            label: font.prepare_text(
                &ring.label,
                style.label_font_size,
                ring.center_x,
                ring.center_y + style.label_offset_y,
                style.label_rgba,
            )?,
            value: font.prepare_text(
                &display,
                style.value_font_size,
                ring.center_x,
                ring.center_y + style.value_offset_y,
                style.value_rgba,
            )?,
            display,
            scratch: String::with_capacity(8),
        })
    }

    fn update(
        &mut self,
        ring: &Ring,
        style: &Rings,
        font: &LiteFont,
        reading: Option<f32>,
    ) -> AppResult<bool> {
        let fraction = ring_fraction(reading, ring.max_value);
        let mut changed = fraction != self.fraction;
        self.fraction = fraction;
        write_display(&mut self.scratch, reading, &ring.unit);
        if self.scratch != self.display {
            self.value = font.prepare_text(
                &self.scratch,
                style.value_font_size,
                ring.center_x,
                ring.center_y + style.value_offset_y,
                style.value_rgba,
            )?;
            std::mem::swap(&mut self.display, &mut self.scratch);
            changed = true;
        }
        Ok(changed)
    }
}

fn write_display(out: &mut String, value: Option<f32>, unit: &str) {
    out.clear();
    let _ = match value {
        Some(value) => write!(out, "{value:.0}{unit}"),
        None => write!(out, "--{unit}"),
    };
}

#[cfg(test)]
fn ring_display(value: Option<f32>, unit: &str) -> String {
    let mut out = String::new();
    write_display(&mut out, value, unit);
    out
}

/// Arc length as a fraction, rounded to 1/1000 of a turn (a quarter of a
/// pixel on the default ring). Smaller sensor jitter is not visible, so it
/// does not force a repaint and upload.
fn ring_fraction(value: Option<f32>, max_value: f32) -> f32 {
    value.map_or(0.0, |value| {
        ((value / max_value).clamp(0.0, 1.0) * 1000.0).round() / 1000.0
    })
}

pub struct RingScene {
    visuals: [RingVisual; 3],
    background: [u8; 4],
    radius: f32,
    thickness: f32,
    start_degrees: f32,
}

impl RingScene {
    fn update(&mut self, style: &Rings, font: &LiteFont, metrics: &Metrics) -> AppResult<bool> {
        let mut changed = false;
        for (visual, (ring, reading)) in self.visuals.iter_mut().zip([
            (&style.cpu, Some(metrics.cpu_percent)),
            (&style.temperature, metrics.temp_celsius),
            (&style.ram, Some(metrics.ram_percent)),
        ]) {
            changed |= visual.update(ring, style, font, reading)?;
        }
        Ok(changed)
    }

    pub fn draw_strip(&self, strip: &mut Canvas, strip_y: u32) {
        for ring in &self.visuals {
            shapes::ring(
                strip,
                strip_y as i32,
                ring.x,
                ring.y,
                self.radius,
                self.thickness,
                self.start_degrees,
                ring.fraction,
                self.background,
                ring.foreground,
            );
        }
        for ring in &self.visuals {
            ring.label.draw_strip(strip, strip_y);
            ring.value.draw_strip(strip, strip_y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The v0.1.5 scene builder, which laid out text from the font every time.
    fn reference_main_scene(settings: &Settings, local: LocalClock) -> MainScene {
        let mut scene = MainScene {
            texts: Vec::new(),
            dots: Vec::new(),
        };
        if let Some(style) = &settings.weekday {
            let font = LiteFont::load(&style.label_font_file).unwrap();
            let active_index = (local.weekday + 6) % 7;
            for (index, label) in style.labels.iter().enumerate() {
                scene.texts.push(
                    font.prepare_text(
                        label,
                        style.label_font_size,
                        style.center_x[index],
                        style.label_center_y,
                        style.label_rgba,
                    )
                    .unwrap(),
                );
                let active = index == active_index;
                let color = if !active {
                    style.inactive_rgba
                } else if index <= 2 {
                    style.active_mon_wed_rgba
                } else if index <= 5 {
                    style.active_thu_sat_rgba
                } else {
                    style.active_sun_rgba
                };
                scene.dots.push(Dot {
                    x: style.center_x[index] as f32,
                    y: style.dot_center_y as f32,
                    radius: style.dot_radius,
                    stroke_width: style.dot_stroke_width,
                    color,
                    active,
                });
            }
        }
        if let Some(style) = &settings.greeting {
            let font = LiteFont::load(&style.font_file).unwrap();
            let prefix = match greeting_period(style, local.hour) {
                0 => &style.morning_text,
                1 => &style.afternoon_text,
                2 => &style.evening_text,
                _ => &style.night_text,
            };
            let mut parts = Vec::with_capacity(3);
            let mut pen_x = 0.0_f32;
            for (value, color) in [
                (prefix.as_str(), style.rgba),
                (style.name.as_str(), style.name_rgba),
                (style.suffix.as_str(), style.rgba),
            ] {
                if value.is_empty() {
                    continue;
                }
                let text = font
                    .prepare_text_at(value, style.font_size, pen_x.round() as i32, 0, color)
                    .unwrap();
                pen_x += text.advance_width();
                parts.push(text);
            }
            let mut bounds = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for part in &parts {
                let (left, top, right, bottom) = part.visual_bounds();
                bounds.0 = bounds.0.min(left);
                bounds.1 = bounds.1.min(top);
                bounds.2 = bounds.2.max(right);
                bounds.3 = bounds.3.max(bottom);
            }
            let dx = style.center_x - (bounds.0 + bounds.2) / 2;
            let dy = style.center_y - (bounds.1 + bounds.3) / 2;
            for mut part in parts {
                part.translate(dx, dy);
                scene.texts.push(part);
            }
        }
        scene
    }

    fn render(scene: &MainScene, settings: &Settings) -> Vec<u8> {
        let mut canvas = Canvas::new(
            u32::from(settings.window.width),
            u32::from(settings.window.height),
        );
        scene.draw_strip(&mut canvas, 0);
        canvas.data().to_vec()
    }

    #[test]
    fn hidden_rings_load_no_ring_font_sensor_or_window() {
        let default = include_str!("../config/default.toml");
        let dir = std::env::temp_dir().join(format!("zdesk-rings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shown_path = dir.join("shown.toml");
        std::fs::write(&shown_path, default).unwrap();
        let shown = match Settings::load_from_path(&shown_path) {
            Ok(settings) => settings,
            Err(error) => {
                eprintln!("skipped: default fonts are not installed ({error})");
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
        };
        // Without the key the rings load as before.
        assert!(shown.rings.is_some() && shown.rings_window.is_some());
        assert!(Fonts::load(&shown).unwrap().rings.is_some());

        // A missing ring font proves the hidden rings never touch it.
        let hidden_path = dir.join("hidden.toml");
        let hidden_source = default
            .replace("[rings]\n", "[rings]\nenabled = false\n")
            .replace("Roboto/static/Roboto-Regular.ttf", "missing-ring-font.ttf");
        std::fs::write(&hidden_path, hidden_source).unwrap();
        let hidden = Settings::load_from_path(&hidden_path).unwrap();
        // x11::run builds the sensor sampler from `rings` and the ring
        // windows from `rings_window`; both are gone.
        assert!(hidden.rings.is_none() && hidden.rings_window.is_none());
        assert!(Fonts::load(&hidden).unwrap().rings.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepared_weekdays_and_greetings_match_the_previous_rendering() {
        let default = include_str!("../config/default.toml");
        let dir = std::env::temp_dir().join(format!("zdesk-scene-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for preset in ["default", "minimal_dark", "nord", "cyberpunk"] {
            let path = dir.join(format!("{preset}.toml"));
            let source = default.replace("preset = \"default\"", &format!("preset = \"{preset}\""));
            std::fs::write(&path, source).unwrap();
            let settings = match Settings::load_from_path(&path) {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("skipped: default fonts are not installed ({error})");
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                }
            };
            let fonts = Fonts::load(&settings).unwrap();
            let greeting = settings.greeting.as_ref().unwrap();
            let hours = [
                greeting.morning_start,
                greeting.afternoon_start,
                greeting.evening_start,
                greeting.night_start,
            ];
            for weekday in 0..7 {
                for hour in hours {
                    let local = LocalClock {
                        hour: i32::from(hour),
                        minute: 0,
                        weekday,
                    };
                    let expected = render(&reference_main_scene(&settings, local), &settings);
                    assert!(expected.iter().any(|&byte| byte != 0));
                    let actual = render(&fonts.prepare_main(&settings, local), &settings);
                    assert!(
                        expected == actual,
                        "{preset}: weekday {weekday}, hour {hour} differs"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_ring_text_keeps_the_original_display_rounding() {
        assert_eq!(ring_display(Some(49.2), "%"), "49%");
        assert_eq!(ring_display(Some(49.4), "%"), "49%");
        assert_eq!(ring_display(Some(50.6), "°C"), "51°C");
        assert_eq!(ring_display(None, "°C"), "--°C");
    }

    #[test]
    fn ring_arc_fraction_remains_independent_of_text_rounding() {
        assert!((ring_fraction(Some(49.2), 100.0) - 0.492).abs() < 0.00001);
        assert!((ring_fraction(Some(49.4), 100.0) - 0.494).abs() < 0.00001);
        // Sub-pixel jitter rounds to the same arc and does not force a repaint.
        assert_eq!(
            ring_fraction(Some(49.20001), 100.0),
            ring_fraction(Some(49.2), 100.0)
        );
        assert_eq!(ring_fraction(None, 100.0), 0.0);
        assert_eq!(ring_fraction(Some(140.0), 100.0), 1.0);
    }
}
