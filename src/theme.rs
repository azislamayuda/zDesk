//! Lightweight theme overlay: no GTK dependency or runtime allocations per frame.
//! The base TOML colors remain untouched; choosing Custom restores those colors.
use crate::config::{parse_color, Settings};
use crate::AppResult;

pub struct Theme {
    pub preset: String,
}

// Order is shared with the Settings combo box.
const NAMES: [&str; 5] = ["default", "minimal_dark", "nord", "cyberpunk", "custom"];

#[derive(Clone, Copy)]
struct Palette {
    text: &'static str,
    muted: &'static str,
    accent: &'static str,
    accent_alt: &'static str,
    accent_third: &'static str,
    background: &'static str,
}

fn palette(name: &str) -> AppResult<Option<Palette>> {
    let result = match name {
        "default" | "custom" => None,
        "minimal_dark" => Some(Palette {
            text: "#E5E7EB",
            muted: "#6B7280",
            accent: "#A3A3A3",
            accent_alt: "#D4D4D4",
            accent_third: "#F5F5F5",
            background: "#282828C8",
        }),
        "nord" => Some(Palette {
            text: "#ECEFF4",
            muted: "#4C566A",
            accent: "#88C0D0",
            accent_alt: "#81A1C1",
            accent_third: "#A3BE8C",
            background: "#2E3440D1",
        }),
        "cyberpunk" => Some(Palette {
            text: "#F2EBFF",
            muted: "#5F537A",
            accent: "#DB56EF",
            accent_alt: "#00E5FF",
            accent_third: "#FFD166",
            background: "#101122D8",
        }),
        _ => {
            return Err(format!(
                "Unknown theme preset '{name}'. Options: {}",
                NAMES.join(", ")
            )
            .into())
        }
    };
    Ok(result)
}

pub fn apply(settings: &mut Settings) -> AppResult<()> {
    let Some(theme) = &settings.theme else {
        return Ok(());
    };
    let Some(colors) = palette(&theme.preset)? else {
        return Ok(());
    };

    settings.rgba = parse_color(colors.text, "theme clock")?;
    if let Some(weekday) = settings.weekday.as_mut() {
        weekday.label_rgba = parse_color(colors.text, "theme weekday")?;
        weekday.inactive_rgba = parse_color(colors.muted, "theme weekday inactive")?;
        weekday.active_mon_wed_rgba = parse_color(colors.accent, "theme weekday mon-wed")?;
        weekday.active_thu_sat_rgba = parse_color(colors.accent_alt, "theme weekday thu-sat")?;
        weekday.active_sun_rgba = parse_color(colors.accent_third, "theme weekday sun")?;
    }
    if let Some(greeting) = settings.greeting.as_mut() {
        greeting.rgba = parse_color(colors.text, "theme greeting")?;
        greeting.name_rgba = parse_color(colors.accent, "theme greeting name")?;
    }
    if let Some(rings) = settings.rings.as_mut() {
        rings.background_rgba = parse_color(colors.background, "theme rings background")?;
        rings.label_rgba = parse_color(colors.text, "theme rings label")?;
        rings.value_rgba = parse_color(colors.text, "theme rings value")?;
        rings.cpu.foreground_rgba = parse_color(colors.accent, "theme ring cpu")?;
        rings.temperature.foreground_rgba =
            parse_color(colors.accent_alt, "theme ring temperature")?;
        rings.ram.foreground_rgba = parse_color(colors.accent_third, "theme ring ram")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_presets_are_known_and_valid() {
        for name in NAMES {
            let colors = palette(name).unwrap();
            if let Some(colors) = colors {
                for value in [
                    colors.text,
                    colors.muted,
                    colors.accent,
                    colors.accent_alt,
                    colors.accent_third,
                    colors.background,
                ] {
                    assert!(parse_color(value, "test color").is_ok());
                }
            }
        }
    }
    #[test]
    fn unknown_theme_is_rejected() {
        assert!(palette("typo").is_err());
    }
}
