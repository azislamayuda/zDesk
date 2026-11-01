//! Pixel buffers and the glyph rasterizer.
//!
//! zDesk draws premultiplied RGBA into one reusable strip and outlines glyphs
//! once per size into small alpha masks. These two jobs are all the widget
//! needs, so a compact implementation replaces the general `tiny-skia` engine
//! and keeps the executable small.

/// Premultiplied RGBA rows. The allocation is reused when the shape changes,
/// so a single strip serves every window on every monitor.
pub struct Canvas {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let mut canvas = Self {
            data: Vec::new(),
            width: 0,
            height: 0,
        };
        canvas.reshape(width, height);
        canvas
    }

    /// Change the visible size without giving back the allocation.
    pub fn reshape(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.data.resize(width as usize * height as usize * 4, 0);
    }

    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    #[cfg(test)]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

/// Source-over blend of a straight-alpha color scaled by `alpha` (0..=255)
/// into a premultiplied pixel. Shared by text, rings and dots.
#[inline]
pub fn blend(pixel: &mut [u8], rgba: [u8; 4], alpha: u32) {
    if alpha == 0 {
        return;
    }
    let remaining = 255 - alpha;
    for channel in 0..3 {
        let source = (u32::from(rgba[channel]) * alpha + 127) / 255;
        pixel[channel] = (source + (u32::from(pixel[channel]) * remaining + 127) / 255) as u8;
    }
    pixel[3] = (alpha + (u32::from(pixel[3]) * remaining + 127) / 255) as u8;
}

/// Accumulates exact signed area for straight edges (the technique used by
/// font-rs). Curves are flattened first. The fill follows the non-zero rule.
pub struct Rasterizer {
    width: usize,
    height: usize,
    // Two spare cells per row catch edges on the right border.
    stride: usize,
    area: Vec<f32>,
    start: (f32, f32),
    pen: (f32, f32),
}

impl Rasterizer {
    pub fn new(width: usize, height: usize) -> Self {
        let stride = width + 2;
        Self {
            width,
            height,
            stride,
            area: vec![0.0; stride * height],
            start: (0.0, 0.0),
            pen: (0.0, 0.0),
        }
    }

    fn clamp(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (
            x.clamp(0.0, self.width as f32),
            y.clamp(0.0, self.height as f32),
        )
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.clamp((x, y));
        self.pen = self.start;
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let to = self.clamp((x, y));
        self.edge(self.pen, to);
        self.pen = to;
    }

    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x0, y0) = self.pen;
        // A quadratic strays at most |p0 - 2p1 + p2| / (4n²) from n chords.
        let deviation = (x0 - 2.0 * x1 + x).hypot(y0 - 2.0 * y1 + y) / 4.0;
        let steps = segments(deviation);
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let u = 1.0 - t;
            self.line_to(
                u * u * x0 + 2.0 * u * t * x1 + t * t * x,
                u * u * y0 + 2.0 * u * t * y1 + t * t * y,
            );
        }
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.pen;
        // A cubic strays at most 3/4 · max|second difference| / n².
        let deviation = (x0 - 2.0 * x1 + x2)
            .hypot(y0 - 2.0 * y1 + y2)
            .max((x1 - 2.0 * x2 + x).hypot(y1 - 2.0 * y2 + y))
            * 0.75;
        let steps = segments(deviation);
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let u = 1.0 - t;
            self.line_to(
                u * u * u * x0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x,
                u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y,
            );
        }
    }

    pub fn close(&mut self) {
        if self.pen != self.start {
            self.edge(self.pen, self.start);
            self.pen = self.start;
        }
    }

    fn edge(&mut self, from: (f32, f32), to: (f32, f32)) {
        if (from.1 - to.1).abs() <= f32::EPSILON {
            return;
        }
        let (direction, top, bottom) = if from.1 < to.1 {
            (1.0, from, to)
        } else {
            (-1.0, to, from)
        };
        let dxdy = (bottom.0 - top.0) / (bottom.1 - top.1);
        let mut x = top.0;
        let first_row = top.1 as usize;
        let last_row = self.height.min(bottom.1.ceil() as usize);
        for row in first_row..last_row {
            let line = row * self.stride;
            let dy = ((row + 1) as f32).min(bottom.1) - (row as f32).max(top.1);
            let next_x = x + dxdy * dy;
            let d = dy * direction;
            let (x0, x1) = if x < next_x { (x, next_x) } else { (next_x, x) };
            let x0_floor = x0.floor();
            let x0i = x0_floor as usize;
            let x1_ceil = x1.ceil();
            let x1i = x1_ceil as usize;
            if x1i <= x0i + 1 {
                // The edge stays inside one pixel column on this row.
                let mid = 0.5 * (x + next_x) - x0_floor;
                self.area[line + x0i] += d - d * mid;
                self.area[line + x0i + 1] += d * mid;
            } else {
                let s = (x1 - x0).recip();
                let x0f = x0 - x0_floor;
                let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
                let x1f = x1 - x1_ceil + 1.0;
                let am = 0.5 * s * x1f * x1f;
                self.area[line + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.area[line + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.area[line + x0i + 1] += d * (a1 - a0);
                    for column in x0i + 2..x1i - 1 {
                        self.area[line + column] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.area[line + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.area[line + x1i] += d * am;
            }
            x = next_x;
        }
    }

    /// Finish the outline and return one coverage byte per pixel.
    pub fn coverage(mut self) -> Vec<u8> {
        self.close();
        let mut coverage = Vec::with_capacity(self.width * self.height);
        for row in self.area.chunks_exact(self.stride) {
            let mut sum = 0.0_f32;
            for &delta in &row[..self.width] {
                sum += delta;
                coverage.push((sum.abs().min(1.0) * 255.0 + 0.5) as u8);
            }
        }
        coverage
    }
}

/// Chords needed so that a curve whose one-chord error is `deviation`
/// pixels is flattened to within 1/20 of a pixel.
fn segments(deviation: f32) -> usize {
    const TOLERANCE: f32 = 0.05;
    (deviation / TOLERANCE).sqrt().ceil().clamp(1.0, 128.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_covers_whole_and_half_pixels() {
        let mut raster = Rasterizer::new(4, 2);
        raster.move_to(0.0, 0.0);
        raster.line_to(2.5, 0.0);
        raster.line_to(2.5, 2.0);
        raster.line_to(0.0, 2.0);
        let coverage = raster.coverage();
        assert_eq!(coverage, vec![255, 255, 128, 0, 255, 255, 128, 0]);
    }

    #[test]
    fn opposite_winding_still_fills() {
        let mut raster = Rasterizer::new(2, 2);
        raster.move_to(0.0, 0.0);
        raster.line_to(0.0, 2.0);
        raster.line_to(2.0, 2.0);
        raster.line_to(2.0, 0.0);
        assert!(raster.coverage().iter().all(|&value| value == 255));
    }

    #[test]
    fn blend_matches_premultiplied_source_over() {
        let mut pixel = [0, 0, 0, 0];
        blend(&mut pixel, [255, 128, 0, 255], 255);
        assert_eq!(pixel, [255, 128, 0, 255]);
        let mut pixel = [100, 100, 100, 255];
        blend(&mut pixel, [255, 255, 255, 255], 0);
        assert_eq!(pixel, [100, 100, 100, 255]);
        let mut pixel = [0, 0, 0, 0];
        blend(&mut pixel, [255, 255, 255, 128], 128);
        assert_eq!(pixel, [128, 128, 128, 128]);
    }
}
