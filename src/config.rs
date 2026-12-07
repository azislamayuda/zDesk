use crate::toml_lite::{self, Table, Value};
use crate::AppResult;
use std::path::{Path, PathBuf};

pub struct Settings {
    pub window: Window,
    pub clock: Clock,
    // Absent in an installed v0.1 config: preserve its clock-only behavior.
    pub weekday: Option<Weekday>,
    pub greeting: Option<Greeting>,
    pub rings_window: Option<Window>,
    pub rings: Option<Rings>,
    // Optional, so configuration files without [theme] stay valid.
    pub theme: Option<crate::theme::Theme>,
    pub font_path: PathBuf,
    pub config_path: PathBuf,
    pub rgba: [u8; 4],
}

pub struct Window {
    pub width: u16,
    pub height: u16,
    pub anchor: Anchor,
    pub offset_x: i16,
    pub offset_y: i16,
}

#[derive(Clone, Copy)]
pub enum Anchor {
    Center,
    TopLeft,
    BottomCenter,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TimeFormat {
    H24,
    H12,
}

pub struct Clock {
    pub font_path: String,
    pub format: TimeFormat,
    pub font_size: f32,
    pub color: String,
    pub center_x: i32,
    pub center_y: i32,
}

pub struct Weekday {
    // Monday through Sunday, matching the Conky design.
    pub labels: [String; 7],
    pub center_x: [i32; 7],
    pub label_center_y: i32,
    pub label_font_path: String,
    pub label_font_size: f32,
    pub label_color: String,
    pub dot_center_y: i32,
    pub dot_radius: f32,
    pub dot_stroke_width: f32,
    pub inactive_color: String,
    pub active_color_mon_wed: String,
    pub active_color_thu_sat: String,
    pub active_color_sun: String,
    pub label_font_file: PathBuf,
    pub label_rgba: [u8; 4],
    pub inactive_rgba: [u8; 4],
    pub active_mon_wed_rgba: [u8; 4],
    pub active_thu_sat_rgba: [u8; 4],
    pub active_sun_rgba: [u8; 4],
}

pub struct Greeting {
    pub font_path: String,
    pub font_size: f32,
    pub center_x: i32,
    pub center_y: i32,
    pub morning_start: u8,
    pub afternoon_start: u8,
    pub evening_start: u8,
    pub night_start: u8,
    pub morning_text: String,
    pub afternoon_text: String,
    pub evening_text: String,
    pub night_text: String,
    pub name: String,
    pub suffix: String,
    pub color: String,
    pub name_color: String,
    pub font_file: PathBuf,
    pub rgba: [u8; 4],
    pub name_rgba: [u8; 4],
}

pub struct Rings {
    pub enabled: bool,
    pub refresh_ms: u64,
    pub font_path: String,
    pub label_font_size: f32,
    pub value_font_size: f32,
    pub background_color: String,
    pub label_color: String,
    pub value_color: String,
    pub radius: f32,
    pub thickness: f32,
    pub start_angle_degrees: f32,
    pub label_offset_y: i32,
    pub value_offset_y: i32,
    pub temperature_zone_types: Vec<String>,
    pub cpu: Ring,
    pub temperature: Ring,
    pub ram: Ring,
    pub font_file: PathBuf,
    pub background_rgba: [u8; 4],
    pub label_rgba: [u8; 4],
    pub value_rgba: [u8; 4],
}

pub struct Ring {
    pub center_x: i32,
    pub center_y: i32,
    pub label: String,
    pub unit: String,
    pub max_value: f32,
    pub foreground_color: String,
    pub foreground_rgba: [u8; 4],
}

impl Settings {
    pub fn load() -> AppResult<Self> {
        let home = std::env::var_os("HOME").ok_or("HOME is unset")?;
        let home = PathBuf::from(home);
        let path = home.join(".config/zdesk/config.toml");
        Self::load_from_path(&path)
    }

    pub fn load_from_path(path: &Path) -> AppResult<Self> {
        let home = std::env::var_os("HOME").ok_or("HOME is unset")?;
        let home = PathBuf::from(home);
        let source = std::fs::read_to_string(path).map_err(|error| {
            format!(
                "cannot read {}: {error}; install config/default.toml first",
                path.display()
            )
        })?;
        let mut settings =
            Self::parse(&source).map_err(|error| format!("invalid {}: {error}", path.display()))?;
        settings.validate()?;
        // Hidden rings keep their settings in the file but load no sensor,
        // font or window.
        if settings.rings.as_ref().is_some_and(|rings| !rings.enabled) {
            settings.rings = None;
            settings.rings_window = None;
        }

        settings.font_path = expand_home(&home, &settings.clock.font_path, "clock font_path")?;
        settings.rgba = parse_color(&settings.clock.color, "clock color")?;
        if let Some(weekday) = &mut settings.weekday {
            weekday.label_font_file =
                expand_home(&home, &weekday.label_font_path, "weekday label_font_path")?;
            weekday.label_rgba = parse_color(&weekday.label_color, "weekday label_color")?;
            weekday.inactive_rgba = parse_color(&weekday.inactive_color, "weekday inactive_color")?;
            weekday.active_mon_wed_rgba = parse_color(
                &weekday.active_color_mon_wed,
                "weekday active_color_mon_wed",
            )?;
            weekday.active_thu_sat_rgba = parse_color(
                &weekday.active_color_thu_sat,
                "weekday active_color_thu_sat",
            )?;
            weekday.active_sun_rgba =
                parse_color(&weekday.active_color_sun, "weekday active_color_sun")?;
            check_file(&weekday.label_font_file, "weekday label_font_path")?;
        }
        if let Some(greeting) = &mut settings.greeting {
            greeting.font_file = expand_home(&home, &greeting.font_path, "greeting font_path")?;
            greeting.rgba = parse_color(&greeting.color, "greeting color")?;
            greeting.name_rgba = parse_color(&greeting.name_color, "greeting name_color")?;
            check_file(&greeting.font_file, "greeting font_path")?;
        }
        if let Some(rings) = &mut settings.rings {
            rings.font_file = expand_home(&home, &rings.font_path, "rings font_path")?;
            rings.background_rgba = parse_color(&rings.background_color, "rings background_color")?;
            rings.label_rgba = parse_color(&rings.label_color, "rings label_color")?;
            rings.value_rgba = parse_color(&rings.value_color, "rings value_color")?;
            for (name, ring) in [
                ("cpu", &mut rings.cpu),
                ("temperature", &mut rings.temperature),
                ("ram", &mut rings.ram),
            ] {
                ring.foreground_rgba = parse_color(
                    &ring.foreground_color,
                    &format!("rings.{name} foreground_color"),
                )?;
            }
            check_file(&rings.font_file, "rings font_path")?;
        }
        // Named presets only replace cached colors, never the user's TOML values.
        crate::theme::apply(&mut settings)?;
        settings.config_path = path.to_path_buf();
        Ok(settings)
    }

    /// Decode the TOML document. Unknown keys are rejected.
    fn parse(source: &str) -> Result<Self, String> {
        let mut root = Fields::new("top level", toml_lite::parse(source)?);
        let settings = Self {
            window: window(root.table("window")?)?,
            clock: clock(root.table("clock")?)?,
            weekday: root.optional_table("weekday")?.map(weekday).transpose()?,
            greeting: root.optional_table("greeting")?.map(greeting).transpose()?,
            rings_window: root
                .optional_table("rings_window")?
                .map(window)
                .transpose()?,
            rings: root.optional_table("rings")?.map(rings).transpose()?,
            theme: root
                .optional_table("theme")?
                .map(|mut fields| {
                    let preset = fields.get("preset")?;
                    fields.finish()?;
                    Ok::<_, String>(crate::theme::Theme { preset })
                })
                .transpose()?,
            font_path: PathBuf::new(),
            config_path: PathBuf::new(),
            rgba: [0; 4],
        };
        root.finish()?;
        Ok(settings)
    }

    fn validate(&self) -> AppResult<()> {
        validate_window(&self.window, "window")?;
        validate_size(self.clock.font_size, "clock font_size")?;
        validate_point(
            self.clock.center_x,
            self.clock.center_y,
            &self.window,
            "clock center_x/center_y",
        )?;
        if let Some(weekday) = &self.weekday {
            validate_size(weekday.label_font_size, "weekday label_font_size")?;
            for (index, x) in weekday.center_x.iter().enumerate() {
                validate_point(
                    *x,
                    weekday.label_center_y,
                    &self.window,
                    &format!("weekday label position {index}"),
                )?;
                validate_point(
                    *x,
                    weekday.dot_center_y,
                    &self.window,
                    &format!("weekday dot position {index}"),
                )?;
            }
            if weekday
                .labels
                .iter()
                .any(|label| label.is_empty() || label.chars().count() > 8)
            {
                return Err("weekday labels must each contain 1..=8 characters".into());
            }
            if !weekday.dot_radius.is_finite() || !(1.0..=32.0).contains(&weekday.dot_radius) {
                return Err("weekday dot_radius must be 1.0..=32.0".into());
            }
            if !weekday.dot_stroke_width.is_finite()
                || !(0.25..=8.0).contains(&weekday.dot_stroke_width)
            {
                return Err("weekday dot_stroke_width must be 0.25..=8.0".into());
            }
        }
        if let Some(greeting) = &self.greeting {
            validate_size(greeting.font_size, "greeting font_size")?;
            validate_point(
                greeting.center_x,
                greeting.center_y,
                &self.window,
                "greeting center",
            )?;
            if !(greeting.morning_start < greeting.afternoon_start
                && greeting.afternoon_start < greeting.evening_start
                && greeting.evening_start < greeting.night_start
                && greeting.night_start < 24)
            {
                return Err("greeting time starts must increase from 0 through 23".into());
            }
            if [
                &greeting.morning_text,
                &greeting.afternoon_text,
                &greeting.evening_text,
                &greeting.night_text,
                &greeting.name,
            ]
            .iter()
            .any(|text| text.is_empty())
            {
                return Err("greeting texts and name must be nonempty".into());
            }
        }
        match (&self.rings_window, &self.rings) {
            (None, None) => {}
            (Some(window), Some(rings)) => {
                validate_window(window, "rings_window")?;
                validate_size(rings.label_font_size, "rings label_font_size")?;
                validate_size(rings.value_font_size, "rings value_font_size")?;
                if !(250..=60_000).contains(&rings.refresh_ms) {
                    return Err("rings refresh_ms must be 250..=60000".into());
                }
                if !rings.radius.is_finite() || !(5.0..=200.0).contains(&rings.radius) {
                    return Err("rings radius must be 5.0..=200.0".into());
                }
                if !rings.thickness.is_finite() || !(1.0..=32.0).contains(&rings.thickness) {
                    return Err("rings thickness must be 1.0..=32.0".into());
                }
                if !rings.start_angle_degrees.is_finite()
                    || !(-360.0..=360.0).contains(&rings.start_angle_degrees)
                {
                    return Err("rings start_angle_degrees must be -360.0..=360.0".into());
                }
                if rings.temperature_zone_types.is_empty()
                    || rings.temperature_zone_types.iter().any(String::is_empty)
                {
                    return Err("rings temperature_zone_types must be nonempty".into());
                }
                for (name, ring) in [
                    ("cpu", &rings.cpu),
                    ("temperature", &rings.temperature),
                    ("ram", &rings.ram),
                ] {
                    validate_point(
                        ring.center_x,
                        ring.center_y,
                        window,
                        &format!("rings.{name} center"),
                    )?;
                    let reach = (rings.radius + rings.thickness / 2.0).ceil() as i32;
                    if ring.center_x - reach < 0
                        || ring.center_y - reach < 0
                        || ring.center_x + reach >= i32::from(window.width)
                        || ring.center_y + reach >= i32::from(window.height)
                    {
                        return Err(
                            format!("rings.{name} circle extends beyond rings_window").into()
                        );
                    }
                    if ring.label.is_empty() || ring.unit.is_empty() {
                        return Err(format!("rings.{name} label and unit must be nonempty").into());
                    }
                    if !ring.max_value.is_finite() || ring.max_value <= 0.0 {
                        return Err(format!("rings.{name} max_value must be positive").into());
                    }
                }
            }
            _ => return Err("rings_window and rings must be configured together".into()),
        }
        Ok(())
    }
}

fn window(mut f: Fields) -> Result<Window, String> {
    let anchor = match f.get::<String>("anchor")?.as_str() {
        "center" => Anchor::Center,
        "top_left" => Anchor::TopLeft,
        "bottom_center" => Anchor::BottomCenter,
        other => {
            return Err(format!(
                "[{}] anchor: unknown value '{other}' (center, top_left, bottom_center)",
                f.name
            ))
        }
    };
    let window = Window {
        width: f.get("width")?,
        height: f.get("height")?,
        anchor,
        offset_x: f.get("offset_x")?,
        offset_y: f.get("offset_y")?,
    };
    f.finish()?;
    Ok(window)
}

fn clock(mut f: Fields) -> Result<Clock, String> {
    let format = match f.optional::<String>("format")?.as_deref() {
        None | Some("24h") => TimeFormat::H24,
        Some("12h") => TimeFormat::H12,
        Some(_) => return Err("clock format must be 12h or 24h".into()),
    };
    let clock = Clock {
        font_path: f.get("font_path")?,
        format,
        font_size: f.get("font_size")?,
        color: f.get("color")?,
        center_x: f.get("center_x")?,
        center_y: f.get("center_y")?,
    };
    f.finish()?;
    Ok(clock)
}

fn weekday(mut f: Fields) -> Result<Weekday, String> {
    let weekday = Weekday {
        labels: f.get("labels")?,
        center_x: f.get("center_x")?,
        label_center_y: f.get("label_center_y")?,
        label_font_path: f.get("label_font_path")?,
        label_font_size: f.get("label_font_size")?,
        label_color: f.get("label_color")?,
        dot_center_y: f.get("dot_center_y")?,
        dot_radius: f.get("dot_radius")?,
        dot_stroke_width: f.get("dot_stroke_width")?,
        inactive_color: f.get("inactive_color")?,
        active_color_mon_wed: f.get("active_color_mon_wed")?,
        active_color_thu_sat: f.get("active_color_thu_sat")?,
        active_color_sun: f.get("active_color_sun")?,
        label_font_file: PathBuf::new(),
        label_rgba: [0; 4],
        inactive_rgba: [0; 4],
        active_mon_wed_rgba: [0; 4],
        active_thu_sat_rgba: [0; 4],
        active_sun_rgba: [0; 4],
    };
    f.finish()?;
    Ok(weekday)
}

fn greeting(mut f: Fields) -> Result<Greeting, String> {
    let greeting = Greeting {
        font_path: f.get("font_path")?,
        font_size: f.get("font_size")?,
        center_x: f.get("center_x")?,
        center_y: f.get("center_y")?,
        morning_start: f.get("morning_start")?,
        afternoon_start: f.get("afternoon_start")?,
        evening_start: f.get("evening_start")?,
        night_start: f.get("night_start")?,
        morning_text: f.get("morning_text")?,
        afternoon_text: f.get("afternoon_text")?,
        evening_text: f.get("evening_text")?,
        night_text: f.get("night_text")?,
        name: f.get("name")?,
        suffix: f.get("suffix")?,
        color: f.get("color")?,
        name_color: f.get("name_color")?,
        font_file: PathBuf::new(),
        rgba: [0; 4],
        name_rgba: [0; 4],
    };
    f.finish()?;
    Ok(greeting)
}

fn rings(mut f: Fields) -> Result<Rings, String> {
    let rings = Rings {
        // Absent in configs older than 0.1.6, which always showed the rings.
        enabled: f.optional("enabled")?.unwrap_or(true),
        refresh_ms: f.get("refresh_ms")?,
        font_path: f.get("font_path")?,
        label_font_size: f.get("label_font_size")?,
        value_font_size: f.get("value_font_size")?,
        background_color: f.get("background_color")?,
        label_color: f.get("label_color")?,
        value_color: f.get("value_color")?,
        radius: f.get("radius")?,
        thickness: f.get("thickness")?,
        start_angle_degrees: f.get("start_angle_degrees")?,
        label_offset_y: f.get("label_offset_y")?,
        value_offset_y: f.get("value_offset_y")?,
        temperature_zone_types: f.get("temperature_zone_types")?,
        cpu: ring(f.table("cpu")?)?,
        temperature: ring(f.table("temperature")?)?,
        ram: ring(f.table("ram")?)?,
        font_file: PathBuf::new(),
        background_rgba: [0; 4],
        label_rgba: [0; 4],
        value_rgba: [0; 4],
    };
    f.finish()?;
    Ok(rings)
}

fn ring(mut f: Fields) -> Result<Ring, String> {
    let ring = Ring {
        center_x: f.get("center_x")?,
        center_y: f.get("center_y")?,
        label: f.get("label")?,
        unit: f.get("unit")?,
        max_value: f.get("max_value")?,
        foreground_color: f.get("foreground_color")?,
        foreground_rgba: [0; 4],
    };
    f.finish()?;
    Ok(ring)
}

/// One TOML table being decoded. Each key is taken once; anything left over
/// when `finish` runs is an unknown (probably misspelled) setting.
struct Fields {
    name: String,
    entries: Vec<(String, Value)>,
}

impl Fields {
    fn new(name: &str, table: Table) -> Self {
        Self {
            name: name.to_owned(),
            entries: table.entries,
        }
    }

    fn take(&mut self, key: &str) -> Option<Value> {
        let index = self.entries.iter().position(|(name, _)| name == key)?;
        Some(self.entries.swap_remove(index).1)
    }

    fn optional<T: FromValue>(&mut self, key: &str) -> Result<Option<T>, String> {
        self.take(key)
            .map(|value| {
                T::from_value(value)
                    .map_err(|expected| format!("[{}] {key}: expected {expected}", self.name))
            })
            .transpose()
    }

    fn get<T: FromValue>(&mut self, key: &str) -> Result<T, String> {
        match self.optional(key)? {
            Some(value) => Ok(value),
            None => {
                let mut message = format!("[{}] is missing `{key}`", self.name);
                if let Some((typo, _)) = self
                    .entries
                    .iter()
                    .find(|(name, _)| edit_distance(name, key) <= 2)
                {
                    message.push_str(&format!(" (found `{typo}`; misspelled?)"));
                }
                Err(message)
            }
        }
    }

    fn optional_table(&mut self, key: &str) -> Result<Option<Fields>, String> {
        let name = if self.name == "top level" {
            key.to_owned()
        } else {
            format!("{}.{key}", self.name)
        };
        match self.take(key) {
            None => Ok(None),
            Some(Value::Table(table)) => Ok(Some(Fields::new(&name, table))),
            Some(other) => Err(format!("{name} must be a table, not {}", other.kind())),
        }
    }

    fn table(&mut self, key: &str) -> Result<Fields, String> {
        self.optional_table(key)?
            .ok_or_else(|| format!("missing [{}{key}] section", self.prefix()))
    }

    fn prefix(&self) -> String {
        if self.name == "top level" {
            String::new()
        } else {
            format!("{}.", self.name)
        }
    }

    fn finish(self) -> Result<(), String> {
        match self.entries.first() {
            None => Ok(()),
            Some((key, _)) => Err(format!("unknown setting `{key}` in {}", self.where_())),
        }
    }

    fn where_(&self) -> String {
        if self.name == "top level" {
            "the top level".to_owned()
        } else {
            format!("[{}]", self.name)
        }
    }
}

/// Levenshtein distance; settings names are short, so this is cheap.
fn edit_distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, &b) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(a != b);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[right.len()]
}

trait FromValue: Sized {
    fn from_value(value: Value) -> Result<Self, &'static str>;
}

impl FromValue for String {
    fn from_value(value: Value) -> Result<Self, &'static str> {
        match value {
            Value::Str(text) => Ok(text),
            _ => Err("text in quotes"),
        }
    }
}

impl FromValue for bool {
    fn from_value(value: Value) -> Result<Self, &'static str> {
        match value {
            Value::Bool(flag) => Ok(flag),
            _ => Err("true or false"),
        }
    }
}

impl FromValue for f32 {
    fn from_value(value: Value) -> Result<Self, &'static str> {
        // Like serde, a whole number is accepted where a decimal is expected.
        match value {
            Value::Float(number) => Ok(number as f32),
            Value::Int(number) => Ok(number as f32),
            _ => Err("a number"),
        }
    }
}

macro_rules! integer_from_value {
    ($($kind:ty),*) => {$(
        impl FromValue for $kind {
            fn from_value(value: Value) -> Result<Self, &'static str> {
                match value {
                    Value::Int(number) => {
                        <$kind>::try_from(number).map_err(|_| "an integer in range")
                    }
                    _ => Err("an integer"),
                }
            }
        }
    )*};
}
integer_from_value!(u8, u16, i16, i32, u64);

impl<T: FromValue> FromValue for Vec<T> {
    fn from_value(value: Value) -> Result<Self, &'static str> {
        match value {
            Value::Array(items) => items.into_iter().map(T::from_value).collect(),
            _ => Err("an array"),
        }
    }
}

impl<T: FromValue> FromValue for [T; 7] {
    fn from_value(value: Value) -> Result<Self, &'static str> {
        Vec::<T>::from_value(value)?
            .try_into()
            .map_err(|_| "an array of exactly 7 items")
    }
}

fn validate_window(window: &Window, name: &str) -> AppResult<()> {
    if !(64..=2048).contains(&window.width) || !(64..=2048).contains(&window.height) {
        return Err(format!("{name} width and height must be 64..=2048").into());
    }
    Ok(())
}

fn validate_size(size: f32, name: &str) -> AppResult<()> {
    if !size.is_finite() || !(4.0..=256.0).contains(&size) {
        return Err(format!("{name} must be 4.0..=256.0").into());
    }
    Ok(())
}

fn validate_point(x: i32, y: i32, window: &Window, name: &str) -> AppResult<()> {
    if !(0..i32::from(window.width)).contains(&x) || !(0..i32::from(window.height)).contains(&y) {
        return Err(format!("{name} must be inside its window").into());
    }
    Ok(())
}

fn expand_home(home: &Path, value: &str, field: &str) -> AppResult<PathBuf> {
    if let Some(rest) = value.strip_prefix("~/") {
        return Ok(home.join(rest));
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("{field} must be absolute or start with ~/").into())
    }
}

fn check_file(path: &Path, field: &str) -> AppResult<()> {
    if !path.is_file() {
        return Err(format!("{field} is not a font file: {}", path.display()).into());
    }
    Ok(())
}

pub(crate) fn parse_color(value: &str, field: &str) -> AppResult<[u8; 4]> {
    let hex = value
        .strip_prefix('#')
        .ok_or_else(|| format!("{field} must start with #"))?;
    if (hex.len() != 6 && hex.len() != 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("{field} must be #RRGGBB or #RRGGBBAA").into());
    }
    let component = |start| u8::from_str_radix(&hex[start..start + 2], 16);
    Ok([
        component(0)?,
        component(2)?,
        component(4)?,
        if hex.len() == 8 { component(6)? } else { 255 },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = include_str!("../config/default.toml");

    fn parse(source: &str) -> Result<Settings, String> {
        Settings::parse(source)
    }

    fn rejected(source: &str) -> String {
        match Settings::parse(source) {
            Ok(_) => panic!("configuration was accepted"),
            Err(error) => error,
        }
    }

    #[test]
    fn shipped_configurations_decode_and_validate() {
        for source in [DEFAULT, include_str!("../config/v0.1.toml")] {
            let settings = parse(source).unwrap();
            settings.validate().unwrap();
        }
        let settings = parse(DEFAULT).unwrap();
        assert!(settings.clock.format == TimeFormat::H24);
        assert_eq!(settings.weekday.as_ref().unwrap().center_x[6], 475);
        assert_eq!(settings.rings.as_ref().unwrap().temperature.unit, "°C");
        assert_eq!(settings.theme.as_ref().unwrap().preset, "default");
        assert!(matches!(settings.window.anchor, Anchor::Center));
        let legacy = parse(include_str!("../config/v0.1.toml")).unwrap();
        assert!(legacy.weekday.is_none() && legacy.rings.is_none() && legacy.theme.is_none());
    }

    #[test]
    fn unknown_or_misspelled_settings_are_rejected() {
        let typo = DEFAULT.replace("font_size = 135.0", "font_sise = 135.0");
        let message = rejected(&typo);
        assert!(
            message.contains("font_sise") && message.contains("[clock]"),
            "{message}"
        );
        assert!(parse(&format!("{DEFAULT}\n[extra]\nx = 1\n")).is_err());
        let nested = DEFAULT.replace(
            "max_value = 100.0\nforeground_color = \"#FF6464\"",
            "max_value = 100.0\nforeground_color = \"#FF6464\"\ncolour = \"#FFF\"",
        );
        assert!(rejected(&nested).contains("rings.cpu"));
    }

    #[test]
    fn missing_and_mistyped_values_name_the_setting() {
        let missing = DEFAULT.replace("center_y = 270\n", "");
        assert!(rejected(&missing).contains("missing `center_y`"));
        let text = DEFAULT.replace(
            "offset_x = 0\noffset_y = 0",
            "offset_x = \"0\"\noffset_y = 0",
        );
        assert!(rejected(&text).contains("[window] offset_x"));
        let range = DEFAULT.replace("width = 620", "width = 70000");
        assert!(rejected(&range).contains("in range"));
        let format = DEFAULT.replace("format = \"24h\"", "format = \"25h\"");
        assert!(parse(&format).is_err());
        let anchor = DEFAULT.replace("anchor = \"center\"", "anchor = \"middle\"");
        assert!(rejected(&anchor).contains("anchor"));
    }

    #[test]
    fn rings_enabled_is_optional_and_must_be_true_or_false() {
        assert!(parse(DEFAULT).unwrap().rings.unwrap().enabled);
        for (value, enabled) in [("true", true), ("false", false)] {
            let source = DEFAULT.replace("[rings]\n", &format!("[rings]\nenabled = {value}\n"));
            let settings = parse(&source).unwrap();
            settings.validate().unwrap();
            assert_eq!(settings.rings.unwrap().enabled, enabled);
        }
        let text = DEFAULT.replace("[rings]\n", "[rings]\nenabled = \"no\"\n");
        let message = rejected(&text);
        assert!(
            message.contains("[rings] enabled: expected true or false"),
            "{message}"
        );
    }

    #[test]
    fn whole_numbers_are_accepted_for_decimal_settings() {
        let source = DEFAULT.replace("font_size = 135.0", "font_size = 135");
        assert_eq!(parse(&source).unwrap().clock.font_size, 135.0);
        let no_format = DEFAULT.replace("format = \"24h\" # 24h or 12h (12h shows AM/PM)\n", "");
        assert!(parse(&no_format).unwrap().clock.format == TimeFormat::H24);
    }
}
