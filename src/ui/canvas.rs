//! A small antialiased canvas built on signed distance functions.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn centered(cx: f32, cy: f32, w: f32, h: f32) -> Self {
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn grow(&self, d: f32) -> Self {
        Rect::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
    pub fn has(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn union(&self, o: &Rect) -> Self {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
}

/// Straight-alpha colour, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Col(pub [f32; 4]);

impl Col {
    pub const WHITE: Col = Col([1.0, 1.0, 1.0, 1.0]);
    pub const BLACK: Col = Col([0.0, 0.0, 0.0, 1.0]);
    pub fn hex(s: &str) -> Col {
        let n = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x9b5cff);
        Col([(n >> 16 & 255) as f32 / 255.0, (n >> 8 & 255) as f32 / 255.0, (n & 255) as f32 / 255.0, 1.0])
    }
    pub fn to_hex(self) -> String {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", b(self.0[0]), b(self.0[1]), b(self.0[2]))
    }
    pub fn a(self, a: f32) -> Col {
        Col([self.0[0], self.0[1], self.0[2], self.0[3] * a])
    }
    pub fn mix(self, o: Col, t: f32) -> Col {
        let mut c = [0.0; 4];
        for i in 0..4 {
            c[i] = self.0[i] + (o.0[i] - self.0[i]) * t;
        }
        Col(c)
    }
    pub fn luma(self) -> f32 {
        0.2126 * self.0[0] + 0.7152 * self.0[1] + 0.0722 * self.0[2]
    }
    pub fn hsl(h: f32, s: f32, l: f32) -> Col {
        let f = |n: f32| {
            let k = (n + h * 12.0) % 12.0;
            l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
        };
        Col([f(0.0), f(8.0), f(4.0), 1.0])
    }
    pub fn to_hsl(self) -> (f32, f32, f32) {
        let [r, g, b, _] = self.0;
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let (l, d) = ((mx + mn) / 2.0, mx - mn);
        if d < 1e-5 {
            return (0.0, 0.0, l);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
        let h = if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        (h / 6.0, s.min(1.0), l)
    }
}

pub fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Distance to a rounded rectangle; `power` 2 is a circle corner, more is Apple's softer "squircle".
pub fn sd_rrect(px: f32, py: f32, r: &Rect, rad: f32) -> f32 {
    let rad = rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    let (qx, qy) = ((px - r.cx()).abs() - r.w / 2.0 + rad, (py - r.cy()).abs() - r.h / 2.0 + rad);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

pub fn sd_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (ex, ey) = (px - a.0, py - a.1);
    let t = ((ex * dx + ey * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    ((ex - dx * t).powi(2) + (ey - dy * t).powi(2)).sqrt()
}

/// Premultiplied RGBA pixels plus a logical coordinate system (`k` pixels per unit).
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
    pub k: f32,
    pub alpha: f32,
    pub clip: Option<Rect>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, k: f32) -> Self {
        Canvas { w, h, px: vec![[0; 4]; w * h], k, alpha: 1.0, clip: None }
    }
    pub fn clear(&mut self) {
        self.px.fill([0; 4]);
    }

    #[inline]
    pub fn blend(&mut self, i: usize, c: Col, cover: f32) {
        let a = (c.0[3] * cover * self.alpha).clamp(0.0, 1.0);
        if a <= 0.002 {
            return;
        }
        let d = &mut self.px[i];
        for n in 0..3 {
            d[n] = (c.0[n] * 255.0 * a + d[n] as f32 * (1.0 - a) + 0.5) as u8;
        }
        d[3] = (255.0 * a + d[3] as f32 * (1.0 - a) + 0.5) as u8;
    }

    /// Pixel bounds of a logical rect, clipped.
    pub fn bounds(&self, r: &Rect) -> (usize, usize, usize, usize) {
        let mut r = *r;
        if let Some(c) = self.clip {
            let (x, y) = (r.x.max(c.x), r.y.max(c.y));
            r = Rect::new(x, y, (r.right().min(c.right()) - x).max(0.0), (r.bottom().min(c.bottom()) - y).max(0.0));
        }
        let f = |v: f32, m: usize| (v.max(0.0) as usize).min(m);
        (f((r.x * self.k).floor(), self.w), f((r.y * self.k).floor(), self.h), f((r.right() * self.k).ceil(), self.w), f((r.bottom() * self.k).ceil(), self.h))
    }

    /// Paint any shape: `f(x, y)` gives (distance in logical units, colour).
    pub fn shape(&mut self, area: Rect, mut f: impl FnMut(f32, f32) -> (f32, Col)) {
        let (x0, y0, x1, y1) = self.bounds(&area.grow(1.5));
        let k = self.k;
        for y in y0..y1 {
            for x in x0..x1 {
                let (d, c) = f((x as f32 + 0.5) / k, (y as f32 + 0.5) / k);
                let cover = (0.5 - d * k).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.blend(y * self.w + x, c, cover);
                }
            }
        }
    }
    pub fn rrect(&mut self, r: Rect, rad: f32, c: Col) {
        self.shape(r, |x, y| (sd_rrect(x, y, &r, rad), c));
    }
    pub fn outline(&mut self, r: Rect, rad: f32, width: f32, c: Col) {
        self.shape(r, |x, y| ((sd_rrect(x, y, &r, rad) + width / 2.0).abs() - width / 2.0, c));
    }
    pub fn circle(&mut self, x: f32, y: f32, rad: f32, c: Col) {
        self.rrect(Rect::centered(x, y, rad * 2.0, rad * 2.0), rad, c);
    }
    /// Soft round glow or shadow.
    pub fn glow(&mut self, x: f32, y: f32, rad: f32, c: Col) {
        let area = Rect::centered(x, y, rad * 2.0, rad * 2.0);
        self.shape(area, |px, py| {
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt() / rad;
            (-9.0, c.a((1.0 - d).max(0.0).powi(2)))
        });
    }
    pub fn stroke(&mut self, pts: &[(f32, f32)], width: f32, c: Col) {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in pts {
            (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
        }
        let area = Rect::new(x0, y0, x1 - x0, y1 - y0).grow(width);
        self.shape(area, |x, y| {
            let d = pts.windows(2).fold(f32::MAX, |m, s| m.min(sd_segment(x, y, s[0], s[1])));
            (d - width / 2.0, c)
        });
    }
}
