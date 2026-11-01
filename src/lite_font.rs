//! Small glyph rasterizer for the labels and values outside the large clock.
//!
//! `ttf-parser` reads the font straight from a read-only memory map, so the
//! font file stays in the shared page cache instead of being copied into the
//! widget's private heap. Only glyphs actually used by a widget are outlined
//! and cached as small alpha masks.

use crate::raster::{blend, Canvas, Rasterizer};
use crate::AppResult;
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::rc::Rc;
use ttf_parser::{Face, GlyphId, OutlineBuilder};

struct GlyphMask {
    x: i32,
    y: i32,
    width: usize,
    height: usize,
    coverage: Vec<u8>,
    advance: f32,
}

struct PlacedGlyph {
    mask: Rc<GlyphMask>,
    x: i32,
    y: i32,
}

/// Read-only, private mapping of a font file.
struct FontMap {
    pointer: *mut libc::c_void,
    length: usize,
}

impl FontMap {
    fn open(path: &Path) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let length = usize::try_from(file.metadata()?.len())
            .map_err(|_| std::io::Error::other("font file is too large"))?;
        if length == 0 {
            return Err(std::io::Error::other("font file is empty"));
        }
        // SAFETY: a fresh read-only private mapping of an open file. The
        // descriptor may be closed afterwards; the mapping stays valid.
        let pointer = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if pointer == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { pointer, length })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is valid and read-only for the lifetime of self.
        unsafe { std::slice::from_raw_parts(self.pointer.cast::<u8>(), self.length) }
    }
}

impl Drop for FontMap {
    fn drop(&mut self) {
        // SAFETY: pointer/length come from a successful mmap call.
        unsafe {
            libc::munmap(self.pointer, self.length);
        }
    }
}

/// Owns one font file and lazily caches glyph masks for each requested size.
pub struct LiteFont {
    map: FontMap,
    cache: RefCell<HashMap<(char, u32), Rc<GlyphMask>>>,
}

/// Text positioned in desktop-window coordinates.
pub struct PreparedText {
    glyphs: Vec<PlacedGlyph>,
    shift_x: i32,
    shift_y: i32,
    color: [u8; 4],
    bounds: (i32, i32, i32, i32),
    advance_width: f32,
}

impl LiteFont {
    pub fn load(path: &Path) -> AppResult<Self> {
        let map = FontMap::open(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Face::parse(map.bytes(), 0)
            .map_err(|error| format!("cannot parse {}: {error:?}", path.display()))?;
        Ok(Self {
            map,
            cache: RefCell::new(HashMap::new()),
        })
    }

    fn face(&self) -> AppResult<Face<'_>> {
        Face::parse(self.map.bytes(), 0)
            .map_err(|error| format!("cannot parse widget font: {error:?}").into())
    }

    /// Forget cached glyph masks, e.g. after measuring at a size never drawn.
    pub fn clear_cache(&self) {
        let mut cache = self.cache.borrow_mut();
        cache.clear();
        cache.shrink_to_fit();
    }

    /// Check every configured character before the application starts rendering.
    pub fn validate_characters(&self, value: &str, context: &str) -> AppResult<()> {
        let face = self.face()?;
        for character in value.chars() {
            if face.glyph_index(character).is_none() {
                return Err(format!("{context} font lacks character {character:?}").into());
            }
        }
        Ok(())
    }

    /// Center a run by its visible pixels, matching the existing clock layout.
    pub fn prepare_text(
        &self,
        label: &str,
        size: f32,
        center_x: i32,
        center_y: i32,
        rgba: [u8; 4],
    ) -> AppResult<PreparedText> {
        let mut text = self.prepare_text_at(label, size, 0, 0, rgba)?;
        let (left, top, right, bottom) = text.bounds;
        text.shift_x = center_x - (left + right) / 2;
        text.shift_y = center_y - (top + bottom) / 2;
        Ok(text)
    }

    /// Position a run by its pen origin and baseline. Adjacent runs can use
    /// `advance_width()` to share one baseline while changing color.
    pub fn prepare_text_at(
        &self,
        label: &str,
        size: f32,
        origin_x: i32,
        baseline_y: i32,
        rgba: [u8; 4],
    ) -> AppResult<PreparedText> {
        if !size.is_finite() || size <= 0.0 {
            return Err("text font size must be a positive finite number".into());
        }

        let face = self.face()?;
        let scale = size / f32::from(face.units_per_em());
        let mut cache = self.cache.borrow_mut();
        let mut glyphs = Vec::with_capacity(label.chars().count());
        let mut pen_x = 0.0_f32;
        let mut bounds = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);

        for character in label.chars() {
            let mask = if let Some(mask) = cache.get(&(character, size.to_bits())) {
                Rc::clone(mask)
            } else {
                let id = face
                    .glyph_index(character)
                    .ok_or_else(|| format!("widget font lacks character {character:?}"))?;
                let mask = Rc::new(rasterize(&face, id, scale)?);
                cache.insert((character, size.to_bits()), Rc::clone(&mask));
                mask
            };

            let x = pen_x.round() as i32 + mask.x;
            let y = mask.y;
            if mask.width > 0 && mask.height > 0 {
                bounds.0 = bounds.0.min(x);
                bounds.1 = bounds.1.min(y);
                bounds.2 = bounds.2.max(x + mask.width as i32);
                bounds.3 = bounds.3.max(y + mask.height as i32);
            }
            pen_x += mask.advance;
            glyphs.push(PlacedGlyph { mask, x, y });
        }
        if bounds.0 == i32::MAX {
            return Err("widget font produced no visible glyphs".into());
        }
        Ok(PreparedText {
            glyphs,
            shift_x: origin_x,
            shift_y: baseline_y,
            color: rgba,
            bounds,
            advance_width: pen_x,
        })
    }
}

impl PreparedText {
    pub fn translate(&mut self, dx: i32, dy: i32) {
        self.shift_x += dx;
        self.shift_y += dy;
    }

    pub fn advance_width(&self) -> f32 {
        self.advance_width
    }

    pub fn visual_bounds(&self) -> (i32, i32, i32, i32) {
        let (left, top, right, bottom) = self.bounds;
        (
            left + self.shift_x,
            top + self.shift_y,
            right + self.shift_x,
            bottom + self.shift_y,
        )
    }

    /// Blend into a reusable strip whose first row is at `top` in the window.
    /// The caller clears the strip once before drawing all scene elements.
    pub fn draw_strip(&self, strip: &mut Canvas, top: u32) {
        let strip_width = i64::from(strip.width());
        let strip_height = i64::from(strip.height());
        let pixels = strip.data_mut();
        for placed in &self.glyphs {
            let mask = &placed.mask;
            let glyph_x = i64::from(placed.x) + i64::from(self.shift_x);
            let glyph_y = i64::from(placed.y) + i64::from(self.shift_y) - i64::from(top);
            let mask_width = mask.width as i64;
            let mask_height = mask.height as i64;
            let start_x = (-glyph_x).clamp(0, mask_width) as usize;
            let end_x = (strip_width - glyph_x).clamp(0, mask_width) as usize;
            let start_y = (-glyph_y).clamp(0, mask_height) as usize;
            let end_y = (strip_height - glyph_y).clamp(0, mask_height) as usize;
            if start_x >= end_x {
                continue; // The glyph lies entirely left or right of the strip.
            }
            for y in start_y..end_y {
                let row = &mask.coverage[y * mask.width..][start_x..end_x];
                // start_x skips any columns left of the strip, so this is >= 0.
                let first =
                    ((glyph_y + y as i64) * strip_width + glyph_x + start_x as i64) as usize;
                let targets = pixels[first * 4..].chunks_exact_mut(4);
                for (pixel, &coverage) in targets.zip(row) {
                    let alpha = (u32::from(coverage) * u32::from(self.color[3]) + 127) / 255;
                    blend(pixel, self.color, alpha);
                }
            }
        }
    }
}

fn rasterize(face: &Face<'_>, id: GlyphId, scale: f32) -> AppResult<GlyphMask> {
    let advance = f32::from(face.glyph_hor_advance(id).unwrap_or(0)) * scale;
    let empty = GlyphMask {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        coverage: Vec::new(),
        advance,
    };
    let Some(box_) = face.glyph_bounding_box(id) else {
        return Ok(empty);
    };
    let left = (f32::from(box_.x_min) * scale).floor();
    let top = (-f32::from(box_.y_max) * scale).floor();
    let right = (f32::from(box_.x_max) * scale).ceil();
    let bottom = (-f32::from(box_.y_min) * scale).ceil();
    let width = (right - left) as usize;
    let height = (bottom - top) as usize;
    if width == 0 || height == 0 {
        return Ok(empty);
    }
    if width > 4096 || height > 4096 {
        return Err("widget glyph bitmap is too large".into());
    }
    let mut outline = Outline {
        raster: Rasterizer::new(width, height),
        scale,
        left,
        top,
    };
    face.outline_glyph(id, &mut outline)
        .ok_or("widget font glyph has no vector outline")?;
    Ok(GlyphMask {
        x: left as i32,
        y: top as i32,
        width,
        height,
        coverage: outline.raster.coverage(),
        advance,
    })
}

struct Outline {
    raster: Rasterizer,
    scale: f32,
    left: f32,
    top: f32,
}

impl Outline {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale - self.left, -y * self.scale - self.top)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.raster.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x, y);
        self.raster.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x1, y1) = self.point(x1, y1);
        let (x, y) = self.point(x, y);
        self.raster.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.point(x1, y1);
        let (x2, y2) = self.point(x2, y2);
        let (x, y) = self.point(x, y);
        self.raster.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.raster.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_widget_fonts_load() {
        let home = std::env::var_os("HOME").unwrap();
        let home = Path::new(&home);
        for path in [
            Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf").to_path_buf(),
            home.join(".local/share/fonts/BebasNeue-Regular.ttf"),
            home.join(".local/share/fonts/Roboto/static/Roboto-Regular.ttf"),
        ] {
            if path.exists() {
                let font = LiteFont::load(&path).unwrap();
                assert!(
                    font.prepare_text("42°C", 15.0, 50, 20, [255; 4]).is_ok(),
                    "{}",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn strips_match_full_frame_for_utf8_text_and_alpha() {
        let path = Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf");
        if !path.exists() {
            return;
        }
        let font = LiteFont::load(path).unwrap();
        let text = font
            .prepare_text("42°C", 19.0, 38, 12, [255, 132, 72, 210])
            .unwrap();
        let mut full = Canvas::new(80, 24);
        text.draw_strip(&mut full, 0);
        let mut first = Canvas::new(80, 12);
        text.draw_strip(&mut first, 0);
        let mut second = Canvas::new(80, 12);
        text.draw_strip(&mut second, 12);
        let mut joined = first.data().to_vec();
        joined.extend_from_slice(second.data());
        assert_eq!(full.data(), joined);
        assert!(full.data().chunks_exact(4).any(|pixel| pixel[3] > 0));
    }

    #[test]
    fn text_crossing_the_left_and_top_edges_is_clipped_safely() {
        let path = Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf");
        if !path.exists() {
            return;
        }
        let font = LiteFont::load(path).unwrap();
        // Centered on the corner: half of the text lies outside the window.
        let text = font.prepare_text("WWW", 30.0, 0, 0, [255; 4]).unwrap();
        let mut strip = Canvas::new(40, 8);
        for top in [0, 8] {
            strip.clear();
            text.draw_strip(&mut strip, top);
        }
        let mut first = Canvas::new(40, 8);
        text.draw_strip(&mut first, 0);
        assert!(first.data().chunks_exact(4).any(|pixel| pixel[3] > 0));
    }

    #[test]
    fn repeated_text_reuses_glyph_bitmaps() {
        let path = Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf");
        if !path.exists() {
            return;
        }
        let font = LiteFont::load(path).unwrap();
        let _first = font.prepare_text("CPU 4%", 11.0, 40, 20, [255; 4]).unwrap();
        let cached = font.cache.borrow().len();
        let _second = font
            .prepare_text("CPU 44%", 11.0, 40, 20, [255; 4])
            .unwrap();
        assert_eq!(font.cache.borrow().len(), cached);
    }

    #[test]
    fn validation_rejects_missing_characters_before_rasterization() {
        let path = Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf");
        if !path.exists() {
            return;
        }
        let font = LiteFont::load(path).unwrap();
        font.validate_characters("CPU 42%", "test label").unwrap();
        let error = font
            .validate_characters("CPU\u{10ffff}", "test label")
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("test label font lacks character"));
    }

    /// The old renderer used tiny-skia; compare the new masks with it.
    fn reference_mask(face: &Face<'_>, id: GlyphId, scale: f32, mask: &GlyphMask) -> Vec<u8> {
        struct Builder(tiny_skia::PathBuilder, f32, f32, f32);
        impl OutlineBuilder for Builder {
            fn move_to(&mut self, x: f32, y: f32) {
                self.0.move_to(x * self.1 - self.2, -y * self.1 - self.3);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.0.line_to(x * self.1 - self.2, -y * self.1 - self.3);
            }
            fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
                let (s, l, t) = (self.1, self.2, self.3);
                self.0
                    .quad_to(x1 * s - l, -y1 * s - t, x * s - l, -y * s - t);
            }
            fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
                let (s, l, t) = (self.1, self.2, self.3);
                self.0.cubic_to(
                    x1 * s - l,
                    -y1 * s - t,
                    x2 * s - l,
                    -y2 * s - t,
                    x * s - l,
                    -y * s - t,
                );
            }
            fn close(&mut self) {
                self.0.close();
            }
        }
        let mut builder = Builder(
            tiny_skia::PathBuilder::new(),
            scale,
            mask.x as f32,
            mask.y as f32,
        );
        face.outline_glyph(id, &mut builder).unwrap();
        let path = builder.0.finish().unwrap();
        let mut pixmap = tiny_skia::Pixmap::new(mask.width as u32, mask.height as u32).unwrap();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
        pixmap
            .data()
            .chunks_exact(4)
            .map(|pixel| pixel[3])
            .collect()
    }

    #[test]
    fn glyphs_match_the_previous_tiny_skia_rendering() {
        let fonts = [
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            // CFF font: cubic outlines.
            "/usr/share/fonts/truetype/baskerville/GFSBaskerville.otf",
        ];
        let mut checked = 0;
        for path in fonts.iter().map(Path::new).filter(|path| path.exists()) {
            let bytes = std::fs::read(path).unwrap();
            let face = Face::parse(&bytes, 0).unwrap();
            for size in [10.0_f32, 15.0, 19.0, 64.0, 135.0] {
                let scale = size / f32::from(face.units_per_em());
                // tiny-skia quantizes coverage to 16 levels (4x4 supersampling);
                // the new rasterizer computes exact area. Require the same
                // amount of ink in the same place and small edge differences.
                let (mut ours_ink, mut reference_ink, mut worst) = (0_u64, 0_u64, 0_u8);
                let (mut pixels, mut large) = (0_u64, 0_u64);
                for character in "0123456789:AMPCTURW%°@&gQ".chars() {
                    let Some(id) = face.glyph_index(character) else {
                        continue;
                    };
                    let mask = rasterize(&face, id, scale).unwrap();
                    if mask.width == 0 {
                        continue;
                    }
                    let reference = reference_mask(&face, id, scale, &mask);
                    assert_eq!(mask.coverage.len(), reference.len());
                    for (ours, theirs) in mask.coverage.iter().zip(&reference) {
                        let difference = ours.abs_diff(*theirs);
                        worst = worst.max(difference);
                        pixels += 1;
                        large += u64::from(difference > 40);
                        ours_ink += u64::from(*ours);
                        reference_ink += u64::from(*theirs);
                    }
                    checked += 1;
                }
                let ink = ours_ink as f64 / reference_ink as f64;
                let large = large as f64 / pixels as f64;
                let name = path.display();
                eprintln!("{name} @ {size}: ink {ink:.4}, >40: {large:.5}, worst {worst}");
                assert!((ink - 1.0).abs() < 0.02, "{name} @ {size}: ink {ink}");
                assert!(large < 0.005, "{name} @ {size}: {large} of pixels differ");
                assert!(worst <= 128, "{name} @ {size}: worst {worst}");
            }
        }
        if checked == 0 {
            eprintln!("no reference fonts installed; comparison skipped");
        }
    }
}
