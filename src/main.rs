mod clock;
mod config;
mod lite_font;
mod metrics;
mod monitor;
mod raster;
mod shapes;
mod startup_guard;
mod theme;
mod toml_lite;
mod widgets;
mod x11;

use std::error::Error;
use std::path::PathBuf;

type AppResult<T> = Result<T, Box<dyn Error>>;

fn main() {
    if let Err(error) = run() {
        eprintln!("zdesk: {error}");
        std::process::exit(1);
    }
}

fn run() -> AppResult<()> {
    let mut args = std::env::args().skip(1);
    let (check_only, check_path) = match args.next().as_deref() {
        None => (false, None),
        Some("--check-config") => (true, args.next().map(PathBuf::from)),
        Some("--version") => {
            if args.next().is_some() {
                return Err("usage: zdesk [--check-config [path]|--version]".into());
            }
            println!("zDesk {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => return Err("usage: zdesk [--check-config [path]|--version]".into()),
    };
    if args.next().is_some() {
        return Err("usage: zdesk [--check-config [path]|--version]".into());
    }

    let settings = match check_path {
        Some(path) => config::Settings::load_from_path(&path)?,
        None => config::Settings::load()?,
    };
    let font = lite_font::LiteFont::load(&settings.font_path)?;
    // Validates every clock glyph and fixes the clock size before X11 starts.
    let clock_size = widgets::clock_font_size(&font, &settings)?;
    let widget_fonts = widgets::Fonts::load(&settings)?;

    if check_only {
        println!(
            "configuration and font OK: {}",
            settings.config_path.display()
        );
        return Ok(());
    }

    x11::run(&settings, &font, clock_size, &widget_fonts)
}
