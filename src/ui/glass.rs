//! Liquid glass on the CPU: shapes that melt into each other, bend what is behind them,
//! split colours a little at the rim and catch the light.
use super::canvas::{sd_rrect, Canvas, Col, Rect};

/// What is behind the glass, in the canvas's own pixels.
#[derive(Clone, Default)]
pub struct Backdrop {
    pub w: usize,
    pub h: usize,
    pub x: i32, // position of the picture inside the canvas
    pub y: i32,
    pub sharp: Vec<[u8; 4]>,
    soft: Vec<[f32; 3]>, // quarter size, blurred
    sw: usize,
    sh: usize,
    pub luma: f32,
    /// changes with every new picture
    pub id: u64,
}

const SHRINK: usize = 4;
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Backdrop {
    pub fn new(w: usize, h: usize, x: i32, y: i32, sharp: Vec<[u8; 4]>, blur: f32) -> Self {
        let (sw, sh) = (w.div_ceil(SHRINK).max(1), h.div_ceil(SHRINK).max(1));
        let mut soft = vec![[0f32; 3]; sw * sh];
        for sy in 0..sh {
            for sx in 0..sw {
                let (mut acc, mut n) = ([0f32; 3], 0f32);
                for y in (sy * SHRINK..((sy + 1) * SHRINK).min(h)).step_by(1) {
                    for x in sx * SHRINK..((sx + 1) * SHRINK).min(w) {
                        let p = sharp[y * w + x];
                        for c in 0..3 {
                            acc[c] += p[c] as f32;
                        }
                        n += 1.0;
                    }
                }
                soft[sy * sw + sx] = acc.map(|v| v / n.max(1.0) / 255.0);
            }
        }
        let r = ((blur / SHRINK as f32).round() as usize).max(1);
        for _ in 0..3 {
            soft = box_blur(&soft, sw, sh, r, true);
            soft = box_blur(&soft, sw, sh, r, false);
        }
        let luma = soft.iter().map(|c| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).sum::<f32>() / soft.len() as f32;
        Backdrop { w, h, x, y, sharp, soft, sw, sh, luma, id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
    }
    pub fn empty(&self) -> bool {
        self.sharp.is_empty()
    }
    fn soft_at(&self, x: f32, y: f32, c: usize) -> f32 {
        let (x, y) = ((x / SHRINK as f32 - 0.5).clamp(0.0, self.sw as f32 - 1.001).max(0.0), (y / SHRINK as f32 - 0.5).clamp(0.0, self.sh as f32 - 1.001).max(0.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.sw - 1), (y0 + 1).min(self.sh - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let g = |x: usize, y: usize| self.soft[y * self.sw + x][c];
        (g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx) * (1.0 - fy) + (g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx) * fy
    }
    fn sharp_at(&self, x: f32, y: f32, c: usize) -> f32 {
        let (x, y) = ((x - 0.5).clamp(0.0, self.w as f32 - 1.0), (y - 0.5).clamp(0.0, self.h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let g = |x: usize, y: usize| self.sharp[y * self.w + x][c] as f32 / 255.0;
        (g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx) * (1.0 - fy) + (g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx) * fy
    }
    fn soft3(&self, x: f32, y: f32) -> [f32; 3] {
        let (x, y) = ((x / SHRINK as f32 - 0.5).clamp(0.0, self.sw as f32 - 1.0), (y / SHRINK as f32 - 0.5).clamp(0.0, self.sh as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.sw - 1), (y0 + 1).min(self.sh - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (a, b, c, d) = (self.soft[y0 * self.sw + x0], self.soft[y0 * self.sw + x1], self.soft[y1 * self.sw + x0], self.soft[y1 * self.sw + x1]);
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
    fn sharp3(&self, x: f32, y: f32) -> [f32; 3] {
        let (x, y) = ((x.max(0.0) as usize).min(self.w - 1), (y.max(0.0) as usize).min(self.h - 1));
        let p = self.sharp[y * self.w + x];
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]
    }
    /// Brightness behind a canvas rect, to choose light or dark glass.
    pub fn luma_in(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        if self.empty() {
            return 0.0;
        }
        let (mut s, mut n) = (0.0, 0.0);
        for i in 0..8 {
            for j in 0..4 {
                let x = x0 + (x1 - x0) * (i as f32 + 0.5) / 8.0 - self.x as f32;
                let y = y0 + (y1 - y0) * (j as f32 + 0.5) / 4.0 - self.y as f32;
                s += 0.2126 * self.soft_at(x, y, 0) + 0.7152 * self.soft_at(x, y, 1) + 0.0722 * self.soft_at(x, y, 2);
                n += 1.0;
            }
        }
        s / n
    }
}

fn box_blur(src: &[[f32; 3]], w: usize, h: usize, r: usize, horizontal: bool) -> Vec<[f32; 3]> {
    let mut out = vec![[0f32; 3]; w * h];
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |l: usize, i: usize| if horizontal { l * w + i } else { i * w + l };
    let n = (2 * r + 1) as f32;
    for l in 0..lines {
        let mut acc = [0f32; 3];
        for i in 0..=2 * r {
            let p = src[at(l, i.saturating_sub(r).min(len - 1))];
            for c in 0..3 {
                acc[c] += p[c];
            }
        }
        for i in 0..len {
            out[at(l, i)] = acc.map(|v| v / n);
            let (add, sub) = (src[at(l, (i + r + 1).min(len - 1))], src[at(l, i.saturating_sub(r))]);
            for c in 0..3 {
                acc[c] += add[c] - sub[c];
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blob {
    pub r: Rect,
    pub rad: f32,
}

#[derive(Clone, Copy)]
pub struct Material {
    /// 0 = dark glass, 1 = light glass
    pub light: f32,
    /// 0 = clear, 1 = milky
    pub frost: f32,
    pub accent: Col,
    pub accent2: Col,
    /// 0..1: a coloured light running along the rim
    pub glow: f32,
    pub time: f32,
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * h * k / 6.0
}

fn field(blobs: &[Blob], x: f32, y: f32) -> f32 {
    let mut d = f32::MAX;
    for b in blobs {
        let e = sd_rrect(x, y, &b.r, b.rad);
        d = if d == f32::MAX { e } else { smin(d, e, 13.0) };
    }
    d
}

/// Distance to the joined shape, for hit tests.
pub fn inside(blobs: &[Blob], x: f32, y: f32) -> bool {
    !blobs.is_empty() && field(blobs, x, y) < 0.0
}

const SHADOW: f32 = 26.0;

pub fn draw(c: &mut Canvas, blobs: &[Blob], back: &Backdrop, m: &Material) {
    let Some(first) = blobs.first() else { return };
    let area = blobs.iter().fold(first.r, |a, b| a.union(&b.r));
    let (x0, y0, x1, y1) = c.bounds(&area.grow(SHADOW));
    let (w, k) = (c.w, c.k);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let area_px = (x1 - x0) * (y1 - y0);
    let threads = if area_px > 60_000 { std::thread::available_parallelism().map_or(1, |n| n.get()).min(6) } else { 1 };
    let rows = &mut c.px[y0 * w..y1 * w];
    let chunk = (y1 - y0).div_ceil(threads);
    std::thread::scope(|s| {
        for (n, part) in rows.chunks_mut(chunk * w).enumerate() {
            let mut work = move || {
                // 8x8 tiles: most are either empty or flat glass, and both are cheap
                const T: usize = 8;
                let top = y0 + n * chunk;
                let count = part.len() / w;
                let reach = 0.75 * T as f32 / k + 0.5;
                for ty in (0..count).step_by(T) {
                    for tx in (x0..x1).step_by(T) {
                        let mid = field(blobs, (tx as f32 + T as f32 / 2.0) / k, ((top + ty) as f32 + T as f32 / 2.0) / k);
                        if mid > SHADOW + 5.0 + reach {
                            continue;
                        }
                        let flat = mid < -20.0 - reach;
                        if flat && !back.empty() {
                            for dy in ty..(ty + T).min(count) {
                                flat_run(&mut part[dy * w + tx..dy * w + (tx + T).min(x1)], back, m, k, &area, tx, top + dy);
                            }
                            continue;
                        }
                        for dy in ty..(ty + T).min(count) {
                            for x in tx..(tx + T).min(x1) {
                                if let Some(p) = pixel(blobs, back, m, k, &area, x as f32 + 0.5, (top + dy) as f32 + 0.5, flat) {
                                    part[dy * w + x] = p;
                                }
                            }
                        }
                    }
                }
            };
            if threads == 1 { work() } else { s.spawn(work); }
        }
    });
}

fn tint(m: &Material) -> [f32; 3] {
    let dark = [0.055 + m.accent.0[0] * 0.035, 0.045 + m.accent.0[1] * 0.03, 0.075 + m.accent.0[2] * 0.045];
    let lite = [0.97, 0.965, 0.985];
    std::array::from_fn(|i| dark[i] + (lite[i] - dark[i]) * m.light)
}

fn noise(x: usize, y: usize) -> f32 {
    let hash = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    (hash.wrapping_mul(0xC2B2_AE3D) >> 24) as f32 / 255.0 - 0.5
}

/// The middle of the glass, where nothing bends: the same result as `pixel`, several times faster.
fn flat_run(out: &mut [[u8; 4]], b: &Backdrop, m: &Material, k: f32, area: &Rect, x0: usize, y: usize) {
    let (tint, strength, blur) = (tint(m), 0.44 + 0.28 * m.frost, 0.45 + 0.55 * m.frost);
    let top = (1.0 - (((y as f32 + 0.5) / k - area.y) / area.h.max(1.0))).clamp(0.0, 1.0) * 0.035;
    let line = |v: f32, n: usize| {
        let v = (v / SHRINK as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
        (v as usize, (v as usize + 1).min(n - 1), v.fract())
    };
    let by = y as f32 + 0.5 - b.y as f32;
    let (r0, r1, fy) = line(by, b.sh);
    let sharp = &b.sharp[(by.max(0.0) as usize).min(b.h - 1) * b.w..][..b.w];
    let (r0, r1) = (&b.soft[r0 * b.sw..][..b.sw], &b.soft[r1 * b.sw..][..b.sw]);
    for (i, o) in out.iter_mut().enumerate() {
        let bx = (x0 + i) as f32 + 0.5 - b.x as f32;
        let (c0, c1, fx) = line(bx, b.sw);
        let (p, q, r, s, h) = (r0[c0], r0[c1], r1[c0], r1[c1], sharp[(bx.max(0.0) as usize).min(b.w - 1)]);
        let mut rgb = [0f32; 3];
        for n in 0..3 {
            let soft = (p[n] * (1.0 - fx) + q[n] * fx) * (1.0 - fy) + (r[n] * (1.0 - fx) + s[n] * fx) * fy;
            rgb[n] = soft * blur + h[n] as f32 * (1.0 / 255.0) * (1.0 - blur);
        }
        let g = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let grain = noise(x0 + i, y) * 0.9 + 0.5;
        for n in 0..3 {
            let v = (g + (rgb[n] - g) * 1.35).clamp(0.0, 1.0);
            o[n] = ((v + (tint[n] - v) * strength + top) * 255.0 + grain) as u8; // `as` clamps
        }
        o[3] = 255;
    }
}

#[inline]
fn pixel(blobs: &[Blob], back: &Backdrop, m: &Material, k: f32, area: &Rect, px: f32, py: f32, flat: bool) -> Option<[u8; 4]> {
    let (x, y) = (px / k, py / k);
    let d = if flat { -999.0 } else { field(blobs, x, y) };
    // a little noise hides the steps of an 8-bit gradient
    let noise = noise(px as usize, py as usize);

    let cover = (0.5 - d * k).clamp(0.0, 1.0);
    let mut shadow = 0.0;
    if cover < 1.0 {
        let ds = field(blobs, x, y - 5.0).max(0.0);
        if ds > SHADOW { return None; }
        let near = (1.0 - ds / SHADOW).max(0.0);
        shadow = near * near * near * (0.30 - 0.12 * m.light) + (1.0 - (d.max(0.0) / 2.5)).max(0.0) * 0.10;
    }
    if cover <= 0.0 {
        let a = (shadow * 255.0 + noise).clamp(0.0, 255.0);
        return (a >= 0.5).then_some([0, 0, 0, a as u8]);
    }

    let smallest = blobs.iter().fold(f32::MAX, |s, b| s.min(b.r.w.min(b.r.h))).max(30.0);
    let band = (smallest * 0.42).clamp(12.0, 20.0);
    let depth = (-d / band).clamp(0.0, 1.0); // 0 at the rim, 1 where the glass is flat
    let (mut nx, mut ny) = (0.0, 0.0);
    if depth < 1.0 {
        let e = 0.6;
        nx = field(blobs, x + e, y) - field(blobs, x - e, y);
        ny = field(blobs, x, y + e) - field(blobs, x, y - e);
        let l = (nx * nx + ny * ny).sqrt().max(1e-4);
        nx /= l;
        ny /= l;
    }
    let slope = (1.0 - depth).powi(3);

    let mut rgb = [0f32; 3];
    let fallback = 0.16 + 0.72 * m.light;
    if back.empty() {
        rgb = [fallback, fallback, fallback + 0.02];
    } else {
        // The rim is a lens: it shows what lies further in, squeezed; the middle magnifies slightly.
        let pull = slope * band * 1.55 * k;
        let (bx, by) = (px - back.x as f32, py - back.y as f32);
        let blur = (0.45 + 0.55 * m.frost) * (1.0 - 0.55 * slope);
        if slope < 0.004 {
            let (a, b) = (back.soft3(bx, by), back.sharp3(bx, by));
            for i in 0..3 {
                rgb[i] = a[i] * blur + b[i] * (1.0 - blur);
            }
        } else { for (i, out) in rgb.iter_mut().enumerate() {
            let split = 1.0 + (i as f32 - 1.0) * 0.10;
            let (sx, sy) = (bx - nx * pull * split, by - ny * pull * split);
            *out = back.soft_at(sx, sy, i) * blur + back.sharp_at(sx, sy, i) * (1.0 - blur);
        } }
        // more vivid, as light through real glass
        let g = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        for v in &mut rgb {
            *v = (g + (*v - g) * 1.35).clamp(0.0, 1.0);
        }
    }

    // Tint: enough to read text on anything, never flat paint.
    let tint = tint(m);
    let strength = if back.empty() { 0.55 } else { (0.44 + 0.28 * m.frost) * (0.55 + 0.45 * depth) };
    for i in 0..3 {
        rgb[i] += (tint[i] - rgb[i]) * strength;
    }

    // Light from the top left, and its echo at the bottom right.
    let toward = -(nx * 0.55 + ny * 0.835);
    let line = (1.0 - ((-d) * k / (1.35 * k).max(1.2)).min(1.0)).max(0.0);
    let spec = line * (0.16 + 0.95 * toward.max(0.0).powi(2) + 0.55 * (-toward).max(0.0).powi(3));
    let sheen = slope * (0.10 + 0.16 * toward.max(0.0)) * (1.0 - 0.4 * m.light);
    let shade = slope * (-toward).max(0.0) * 0.10;
    let top = (1.0 - ((y - area.y) / area.h.max(1.0))).clamp(0.0, 1.0) * 0.035;
    for v in &mut rgb {
        *v = *v * (1.0 - shade) + spec * (1.0 - *v * 0.35) + sheen * 0.8 + top;
    }

    if m.glow > 0.003 && depth < 1.0 {
        let turn = (y - area.cy()).atan2((x - area.cx()) * area.h / area.w.max(1.0)) / std::f32::consts::TAU;
        let run = |phase: f32| {
            let t = (turn - m.time * 0.32 + phase).rem_euclid(1.0);
            (1.0 - (t - 0.5).abs() * 2.6).max(0.0).powi(2)
        };
        let edge = (1.0 - depth).powi(4) * 0.85 + line * 0.7;
        for (col, p) in [(m.accent, 0.0), (m.accent2, 0.5)] {
            let a = (run(p) * edge * m.glow).min(1.0);
            for i in 0..3 {
                rgb[i] += (col.0[i] - rgb[i]) * a;
            }
        }
    }

    let a = cover + shadow * (1.0 - cover);
    let mut out = [0u8; 4];
    for i in 0..3 {
        out[i] = (rgb[i].clamp(0.0, 1.0) * cover * 255.0 + 0.5 + noise * 0.9).clamp(0.0, 255.0) as u8;
    }
    out[3] = (a * 255.0 + 0.5) as u8;
    for i in 0..3 {
        out[i] = out[i].min(out[3]);
    }
    Some(out)
}
