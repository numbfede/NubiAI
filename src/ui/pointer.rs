//! NUBI's own cursor and the ring around what it is about to touch.
use super::canvas::{sd_rrect, sd_segment, Canvas, Col, Rect};
use super::text::{Face, Text};

const TIP: (f32, f32) = (12.0, 12.0);
pub const ARROW: f32 = 48.0;

/// Size of the bitmap for a label (logical units), and where the tip is in it.
pub fn size(t: &mut Text, label: &str) -> (f32, f32) {
    if label.is_empty() {
        return (ARROW, ARROW);
    }
    let (w, n) = t.measure(label, 14.0, Face::Medium, 250.0);
    (ARROW.max(w + 76.0), 52.0 + n as f32 * 19.0 + 26.0)
}
pub fn tip(w: f32, flip: bool) -> (f32, f32) {
    (if flip { w - TIP.0 } else { TIP.0 }, TIP.1)
}

pub fn draw(c: &mut Canvas, t: &mut Text, w: f32, label: &str, flip: bool, press: f32, accent: Col, accent2: Col) {
    let s = 1.0 - 0.12 * press;
    let m = |x: f32, y: f32| { let x = TIP.0 + (x - TIP.0) * s; (if flip { w - x } else { x }, TIP.1 + (y - TIP.1) * s) };
    let p = [m(12.0, 12.0), m(18.6, 35.0), m(24.4, 26.6), m(34.4, 24.6)];
    if press > 0.0 {
        let q = m(12.0, 12.0);
        c.glow(q.0, q.1, 12.0, accent2.a(press));
    }
    let area = Rect::new(if flip { w - ARROW } else { 0.0 }, 0.0, ARROW, ARROW);
    // a rounded arrow: distance to the polygon, grown by its corner radius
    let dist = |x: f32, y: f32| {
        let (mut d, mut inside) = (f32::MAX, false);
        for i in 0..4 {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            d = d.min(sd_segment(x, y, a, b));
            if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
        }
        if inside { -d } else { d }
    };
    c.shape(area, |x, y| { let d = dist(x, y - 2.5) - 3.0; (-9.0, Col::BLACK.a(0.35 * (1.0 - (d / 9.0).max(0.0)).max(0.0).powi(2))) });
    c.shape(area, |x, y| (dist(x, y) - 3.6, Col::WHITE));
    c.shape(area, |x, y| (dist(x, y) - 1.4, accent.mix(accent2, ((y - 12.0) / 24.0).clamp(0.0, 1.0) * 0.8).mix(Col::WHITE, ((18.0 - y) / 30.0).max(0.0))));
    if !label.is_empty() {
        let (tw, n) = t.measure(label, 14.0, Face::Medium, 250.0);
        let r = Rect::new(if flip { w - 34.0 - tw - 32.0 } else { 34.0 }, 40.0, tw + 32.0, n as f32 * 19.0 + 18.0);
        let rad = 18.0f32;
        c.shape(r.grow(8.0), |x, y| { let d = sd_rrect(x, y - 3.0, &r, rad); (-9.0, Col::BLACK.a(0.28 * (1.0 - (d / 10.0).max(0.0)).max(0.0).powi(2))) });
        c.shape(r, |x, y| (sd_rrect(x, y, &r, rad), Col::hex("#17101f").mix(accent, 0.10).a(0.94)));
        c.outline(r, rad, 1.0, Col::WHITE.a(0.22));
        t.draw(c, label, r.x + 16.0, r.y + 18.5, 14.0, Face::Medium, Col::hex("#f7f3ff"), 250.0);
    }
}

pub fn ring(c: &mut Canvas, w: f32, h: f32, show: f32, accent: Col, accent2: Col) {
    let r = Rect::new(0.0, 0.0, w, h).grow(-9.0 + 4.0 * (1.0 - show));
    let rad = 10.0f32.min(r.h / 2.0);
    c.alpha = show;
    c.shape(Rect::new(0.0, 0.0, w, h), |x, y| { let d = sd_rrect(x, y, &r, rad).abs(); (-9.0, accent.a(0.42 * (1.0 - d / 8.0).max(0.0).powi(2))) });
    c.shape(r.grow(2.0), |x, y| (sd_rrect(x, y, &r, rad).abs() - 1.2, accent.mix(accent2, (x / w + y / h) / 2.0).mix(Col::WHITE, 0.25)));
    c.alpha = 1.0;
}
