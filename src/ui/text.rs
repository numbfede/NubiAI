use super::canvas::{Canvas, Col};
use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight, Wrap};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Medium,
    Bold,
}

pub struct Text {
    fonts: FontSystem,
    cache: SwashCache,
    laid: HashMap<(String, u32, Face, u32), (Buffer, u64)>,
    tick: u64,
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl Text {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../../assets/Inter-Medium.otf").to_vec());
        db.load_font_data(include_bytes!("../../assets/Inter-SemiBold.otf").to_vec());
        Self::with(db)
    }
    /// System fonts too, for emoji, Chinese, Arabic... Slow to load, so it happens off the interface's thread.
    pub fn with_system() -> Self {
        let mut t = Self::new();
        t.fonts.db_mut().load_system_fonts();
        t
    }
    fn with(db: fontdb::Database) -> Self {
        Text { fonts: FontSystem::new_with_locale_and_db("en-US".into(), db), cache: SwashCache::new(), laid: HashMap::new(), tick: 0 }
    }

    fn lay(&mut self, s: &str, size: f32, face: Face, wrap: f32) -> &Buffer {
        self.tick += 1;
        if self.laid.len() > 160 {
            let old = self.tick - 80;
            self.laid.retain(|_, v| v.1 > old);
        }
        let key = (s.to_string(), (size * 8.0) as u32, face, if wrap.is_finite() { (wrap * 4.0) as u32 } else { 0 });
        let (fonts, tick) = (&mut self.fonts, self.tick);
        let e = self.laid.entry(key).or_insert_with(|| {
            let mut b = Buffer::new(fonts, Metrics::new(size, size * 1.36));
            b.set_wrap(fonts, if wrap.is_finite() { Wrap::WordOrGlyph } else { Wrap::None });
            b.set_size(fonts, wrap.is_finite().then_some(wrap), None);
            let weight = if face == Face::Bold { Weight::SEMIBOLD } else { Weight::MEDIUM };
            b.set_text(fonts, s, &Attrs::new().family(Family::Name("Inter")).weight(weight), Shaping::Advanced);
            b.shape_until_scroll(fonts, false);
            (b, tick)
        });
        e.1 = tick;
        &e.0
    }

    /// (width, number of lines)
    pub fn measure(&mut self, s: &str, size: f32, face: Face, wrap: f32) -> (f32, usize) {
        let b = self.lay(s, size, face, wrap);
        b.layout_runs().fold((0.0, 0), |(w, n), r| (f32::max(w, r.line_w), n + 1))
    }
    pub fn width(&mut self, s: &str, size: f32, face: Face) -> f32 {
        self.measure(s, size, face, f32::INFINITY).0
    }
    /// x offset of every byte boundary that starts a glyph cluster, plus the end.
    pub fn stops(&mut self, s: &str, size: f32, face: Face) -> Vec<(usize, f32)> {
        let b = self.lay(s, size, face, f32::INFINITY);
        let mut v: Vec<(usize, f32)> = vec![(0, 0.0)];
        for r in b.layout_runs() {
            for g in r.glyphs {
                v.push((g.end, g.x + g.w));
            }
        }
        v.sort_by_key(|a| a.0);
        v.dedup_by_key(|a| a.0);
        v
    }
    pub fn fit(&mut self, s: &str, size: f32, face: Face, max: f32) -> String {
        if self.width(s, size, face) <= max {
            return s.to_string();
        }
        let dots = self.width("…", size, face);
        let end = self.stops(s, size, face).iter().rev().find(|p| p.1 + dots <= max).map_or(0, |p| p.0);
        format!("{}…", s[..end].trim_end())
    }

    /// Draw at (x, y) = left edge, vertical middle of the first line. `shade(x)` can change the alpha along the line.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, c: &mut Canvas, s: &str, x: f32, y: f32, size: f32, face: Face, col: Col, wrap: f32) {
        self.draw_with(c, s, x, y, size, face, wrap, usize::MAX, |_| col)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw_with(&mut self, c: &mut Canvas, s: &str, x: f32, y: f32, size: f32, face: Face, wrap: f32, max_lines: usize, col: impl Fn(f32) -> Col) {
        let k = c.k;
        self.lay(s, size, face, wrap);
        let key = (s.to_string(), (size * 8.0) as u32, face, if wrap.is_finite() { (wrap * 4.0) as u32 } else { 0 });
        let Some((buf, _)) = self.laid.get(&key) else { return };
        let top = y - size * 1.36 / 2.0;
        let (cx0, cy0, cx1, cy1) = c.clip.map_or((0, 0, c.w, c.h), |r| c.bounds(&r));
        for run in buf.layout_runs().take(max_lines) {
            for g in run.glyphs {
                let p = g.physical((x * k, (top + run.line_y) * k), k);
                let Some(img) = self.cache.get_image(&mut self.fonts, p.cache_key) else { continue };
                let (left, up) = (p.x + img.placement.left, p.y - img.placement.top);
                let (w, h) = (img.placement.width as i32, img.placement.height as i32);
                for iy in 0..h {
                    let py = up + iy;
                    if py < cy0 as i32 || py >= cy1 as i32 {
                        continue;
                    }
                    for ix in 0..w {
                        let px = left + ix;
                        if px < cx0 as i32 || px >= cx1 as i32 {
                            continue;
                        }
                        let (i, n) = (py as usize * c.w + px as usize, (iy * w + ix) as usize);
                        match img.content {
                            SwashContent::Mask => c.blend(i, col(px as f32 / k), img.data[n] as f32 / 255.0),
                            SwashContent::Color => {
                                let d = &img.data[n * 4..n * 4 + 4];
                                c.blend(i, Col([d[0] as f32 / 255.0, d[1] as f32 / 255.0, d[2] as f32 / 255.0, d[3] as f32 / 255.0]), 1.0)
                            }
                            SwashContent::SubpixelMask => {}
                        }
                    }
                }
            }
        }
    }
}
