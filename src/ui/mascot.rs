//! NUBI: a purple cloud with black eyes, short legs, arms and a top hat. Modelled as soft clay, lit per pixel.
use super::canvas::{sd_rrect, sd_segment, smooth, Canvas, Col, Rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Idle,
    Sleeping,
    Listening,
    Thinking,
    Acting,
    Asking,
    Happy,
    Sad,
}

pub struct Pose {
    pub mood: Mood,
    pub time: f32,
    /// seconds since the mood started
    pub since: f32,
    pub look: (f32, f32),
    pub level: f32,
    pub motion: f32,
    /// horizontal sway while the island is dragged or stretches, -1..1
    pub sway: f32,
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn cloud(x: f32, y: f32) -> f32 {
    let c = |cx: f32, cy: f32, r: f32| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r;
    let d = smin(c(50.0, 53.0, 17.5), c(33.0, 62.0, 13.0), 7.0);
    let d = smin(d, c(67.5, 61.0, 13.5), 7.0);
    smin(d, sd_rrect(x, y, &Rect::new(24.0, 58.0, 52.0, 21.0), 10.5), 6.0)
}

/// Shade a rounded thing from its distance field.
fn clay(base: Col, d: f32, n: (f32, f32), round: f32, rim: Col) -> Col {
    let t = (1.0 + d / round).clamp(0.0, 1.0); // 1 at the edge
    let (nx, ny) = (n.0 * t * t, n.1 * t * t);
    let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
    let lit = (nx * -0.42 + ny * -0.62 + nz * 0.66).max(0.0);
    let mut c = base.mix(Col([0.16, 0.04, 0.36, 1.0]), (0.62 - lit).max(0.0) * 0.95);
    c = c.mix(Col::WHITE, smooth(0.62, 1.05, lit) * 0.40);
    let gloss = (nx * -0.46 + ny * -0.70 + nz * 0.545).max(0.0).powi(26) * 0.55;
    c = c.mix(Col::WHITE, gloss);
    let back = (nx * 0.55 + ny * 0.62).max(0.0) * t.powi(3);
    c.mix(rim, back * 0.55)
}

fn normal(f: impl Fn(f32, f32) -> f32, x: f32, y: f32) -> (f32, f32) {
    let e = 0.7;
    let (gx, gy) = (f(x + e, y) - f(x - e, y), f(x, y + e) - f(x, y - e));
    let l = (gx * gx + gy * gy).sqrt().max(1e-4);
    (gx / l, gy / l)
}

pub fn draw(c: &mut Canvas, r: Rect, p: &Pose, cloud_col: Col, hat_col: Col, accent2: Col) {
    use Mood::*;
    let (s, m, t) = (r.w / 100.0, p.motion, p.time);
    let speed = match p.mood { Acting => 10.0, Happy => 9.0, Thinking => 3.0, Listening => 3.4, Sleeping => 1.3, _ => 2.0 };
    let wave = (t * speed).sin();
    let bob = wave * match p.mood { Acting => 2.2, Happy => 2.6 * (1.0 - smooth(0.6, 1.6, p.since)) + 0.8, _ => 1.1 } * m;
    let puff = 1.0 + (0.018 * wave + 0.13 * (p.level * 8.0).min(1.0)) * m;
    let limb = cloud_col.mix(Col([0.20, 0.06, 0.45, 1.0]), 0.30);
    // local coordinates -> canvas, with a lean that follows the movement
    let lean = p.sway * 0.16 * m;
    let to = |x: f32, y: f32| ((x - r.x) / s, (y - r.y) / s);

    c.glow(r.x + 50.0 * s, r.y + 92.0 * s, 27.0 * s, Col::BLACK.a(0.30));

    let capsule = |c: &mut Canvas, a: (f32, f32), b: (f32, f32), w: f32| {
        let f = move |x: f32, y: f32| sd_segment(x, y, a, b) - w / 2.0;
        let area = Rect::new(r.x + a.0.min(b.0) * s, r.y + a.1.min(b.1) * s, (a.0 - b.0).abs() * s, (a.1 - b.1).abs() * s).grow(w * s);
        c.shape(area, |x, y| {
            let (x, y) = to(x, y);
            let d = f(x, y);
            (d * s, clay(limb, d, normal(f, x, y), w / 2.0, accent2))
        });
    };

    // legs
    let step = if p.mood == Acting { wave * 3.6 * m } else { 0.0 };
    for (x, st) in [(41.5, step), (58.5, -step)] {
        capsule(c, (x, 75.0 + bob), (x + st, 90.0 - st.max(0.0)), 8.0);
    }
    // arms
    for side in [-1.0f32, 1.0] {
        let swing = wave * m;
        let hand = match (p.mood, side > 0.0) {
            (Happy, _) => (50.0 + side * 40.0, 38.0 - swing * 3.0),
            (Listening, true) => (83.0, 47.0 + swing),
            (Thinking, true) => (71.0, 74.0 + swing * 0.6),
            (Asking, _) => (50.0 + side * 43.0, 58.0 + swing),
            (Acting, _) => (50.0 + side * 39.0, 68.0 - swing * 6.0 * side),
            (Sad, _) => (50.0 + side * 31.0, 82.0),
            _ => (50.0 + side * 37.0, 76.0 + swing * side),
        };
        capsule(c, (50.0 + side * 25.0, 65.0 + bob), (hand.0, hand.1 + bob * 0.5), 7.4);
    }

    // body
    let body = move |x: f32, y: f32| {
        let x = x - (80.0 - y) * lean;
        let (x, y) = ((x - 50.0) * puff.sqrt() + 50.0, (y - bob - 80.0) / puff + 80.0);
        cloud(x, y)
    };
    let full = Rect::new(r.x + 8.0 * s, r.y + 24.0 * s, 84.0 * s, 62.0 * s);
    c.shape(full, |x, y| {
        let (x, y) = to(x, y);
        let d = body(x, y);
        let n = if d < 1.0 { normal(body, x, y) } else { (0.0, 0.0) };
        (d * s, clay(cloud_col, d, n, 13.0, accent2))
    });

    // face
    let blink = {
        let ph = t % 4.6;
        let b = if ph < 0.18 { ((ph - 0.09).abs() / 0.09).max(0.07) } else { 1.0 };
        if m > 0.0 && !matches!(p.mood, Listening) { b } else { 1.0 }
    };
    let (mut lx, mut ly) = (p.look.0.clamp(-1.0, 1.0) * 3.0, p.look.1.clamp(-1.0, 1.0) * 2.2);
    if p.mood == Thinking {
        (lx, ly) = (2.4 * (t * 1.3).sin(), -2.8);
    }
    let ink = Col([0.045, 0.02, 0.075, 1.0]);
    let big = if matches!(p.mood, Listening | Asking) { 1.16 } else { 1.0 };
    for side in [-1.0f32, 1.0] {
        let (ex, ey) = (50.0 + side * 8.2 + lx + 20.0 * lean, 60.5 + ly + bob);
        let at = |x: f32, y: f32| (r.x + x * s, r.y + y * s);
        match p.mood {
            Happy | Sleeping => {
                let up = if p.mood == Happy { -1.0 } else { 1.0 };
                let pts: Vec<_> = (0..=10).map(|i| {
                    let a = (i as f32 / 10.0 - 0.5) * 2.4;
                    at(ex + 4.3 * a.sin(), ey + up * (4.0 * a.cos() - 2.6))
                }).collect();
                c.stroke(&pts, 2.5 * s, ink);
            }
            _ => {
                let (rx, ry) = (4.0 * big, 5.6 * big * blink);
                let (px, py) = at(ex, ey);
                let area = Rect::centered(px, py, rx * 2.0 * s, ry * 2.0 * s);
                c.shape(area, |x, y| {
                    let (u, v) = ((x - px) / (rx * s), (y - py) / (ry * s));
                    let l = (u * u + v * v).sqrt();
                    let col = ink.mix(Col([0.42, 0.22, 0.75, 1.0]), smooth(0.1, 1.0, v) * 0.5);
                    ((l - 1.0) * rx.min(ry) * s, col)
                });
                if blink > 0.6 {
                    let (hx, hy) = at(ex + 1.3, ey - 2.1);
                    c.circle(hx, hy, 1.45 * s, Col::WHITE.a(0.96));
                    let (hx, hy) = at(ex - 1.3, ey + 2.2);
                    c.circle(hx, hy, 0.75 * s, Col::WHITE.a(0.45));
                }
            }
        }
        if matches!(p.mood, Happy | Listening) {
            let (bx, by) = at(50.0 + side * 16.5, 67.5 + bob);
            c.glow(bx, by, 5.5 * s, Col([1.0, 0.45, 0.72, 0.75]));
        }
    }
    if p.mood == Sad {
        let at = |x: f32, y: f32| (r.x + x * s, r.y + (y + bob) * s);
        let pts: Vec<_> = (0..=8).map(|i| { let a = (i as f32 / 8.0 - 0.5) * 2.0; at(50.0 + 3.6 * a.sin(), 73.0 - 2.6 * a.cos()) }).collect();
        c.stroke(&pts, 1.8 * s, ink);
    }

    // top hat: tips when thinking, jumps for joy
    let jump = if p.mood == Happy && p.since < 0.75 { (p.since / 0.75 * std::f32::consts::PI).sin() * 15.0 * m } else { 0.0 };
    let spin = if jump > 0.0 { (p.since / 0.75) * std::f32::consts::TAU } else { 0.0 };
    let tilt = -0.11 + spin + lean * 1.5 + match p.mood { Thinking => wave * 0.09, Sleeping => 0.30, Sad => 0.14, _ => wave * 0.02 } * if p.mood == Sleeping { 1.0 } else { m };
    let (hx, hy) = (50.0 + 44.0 * lean + if p.mood == Sleeping { 3.0 } else { 0.0 }, 38.5 + bob - (puff - 1.0) * 40.0 - jump);
    let (sn, cs) = tilt.sin_cos();
    let local = move |x: f32, y: f32| { let (dx, dy) = (x - hx, y - hy); (dx * cs + dy * sn, -dx * sn + dy * cs) };
    let crown = |u: f32, v: f32| {
        let flare = 1.0 + (-v - 11.0) * 0.010;
        sd_rrect(u / flare, v, &Rect::new(-10.0, -24.0, 20.0, 26.0), 2.6)
    };
    let brim = |u: f32, v: f32| sd_rrect(u, v + u * u * 0.004, &Rect::new(-19.0, -2.4, 38.0, 5.4), 2.7);
    let area = Rect::new(r.x + (hx - 28.0) * s, r.y + (hy - 28.0) * s, 56.0 * s, 56.0 * s);
    let sheen = |u: f32, half: f32| {
        let q = (u / half).clamp(-1.0, 1.0);
        (-(q + 0.42).powi(2) * 14.0).exp() * 0.34 + (q - 0.55).max(0.0) * 0.10
    };
    c.shape(area, |x, y| {
        let (x, y) = to(x, y);
        let (u, v) = local(x, y);
        let band = v > -8.2 && v < -2.0;
        let base = if band { accent2 } else { hat_col };
        let mut col = base.mix(Col::WHITE, sheen(u, 10.0)).mix(Col::BLACK, (u / 10.0).max(0.0) * 0.35);
        if v < -21.6 { col = col.mix(Col::WHITE, 0.14); }
        (crown(u, v) * s, col)
    });
    c.shape(area, |x, y| {
        let (x, y) = to(x, y);
        let (u, v) = local(x, y);
        let d = brim(u, v);
        let col = hat_col.mix(Col::WHITE, sheen(u, 19.0) + smooth(0.5, -2.4, v) * 0.16).mix(Col::BLACK, smooth(0.0, 3.0, v) * 0.35);
        (d * s, col)
    });

    if p.mood == Sleeping && m > 0.0 {
        for i in 0..2 {
            let ph = (t * 0.35 + i as f32 * 0.5) % 1.0;
            let (zx, zy, zs) = (r.x + (77.0 + ph * 9.0) * s, r.y + (38.0 - ph * 24.0) * s, (2.0 + 2.4 * ph) * s);
            let a = (ph * std::f32::consts::PI).sin() * 0.8;
            c.stroke(&[(zx - zs, zy - zs), (zx + zs, zy - zs), (zx - zs, zy + zs), (zx + zs, zy + zs)], 1.3 * s, Col::WHITE.a(a));
        }
    }
}
