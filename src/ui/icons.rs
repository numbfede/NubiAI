//! Line icons, drawn on a 24-unit grid.
use super::canvas::{sd_segment, Canvas, Col, Rect};
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Mic,
    Sliders,
    Close,
    Send,
    Check,
    Stop,
    Alert,
}

type Line = Vec<(f32, f32)>;

fn arc(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Line {
    (0..=14).map(|i| { let a = (from + (to - from) * i as f32 / 14.0) * PI / 180.0; (cx + r * a.cos(), cy + r * a.sin()) }).collect()
}

fn lines(i: Icon) -> Vec<Line> {
    match i {
        Icon::Mic => {
            let mut body = arc(12.0, 6.0, 3.0, 180.0, 360.0);
            body.extend(arc(12.0, 11.5, 3.0, 0.0, 180.0));
            body.push((9.0, 6.0));
            vec![body, arc(12.0, 11.5, 6.5, 0.0, 180.0), vec![(12.0, 18.0), (12.0, 21.0)]]
        }
        Icon::Sliders => vec![
            vec![(4.0, 8.0), (11.4, 8.0)], vec![(16.6, 8.0), (20.0, 8.0)], arc(14.0, 8.0, 2.4, 0.0, 360.0),
            vec![(4.0, 16.0), (7.4, 16.0)], vec![(12.6, 16.0), (20.0, 16.0)], arc(10.0, 16.0, 2.4, 0.0, 360.0),
        ],
        Icon::Close => vec![vec![(6.5, 6.5), (17.5, 17.5)], vec![(17.5, 6.5), (6.5, 17.5)]],
        Icon::Send => vec![vec![(12.0, 19.0), (12.0, 5.5)], vec![(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)]],
        Icon::Check => vec![vec![(5.5, 12.5), (10.0, 17.0), (18.5, 7.5)]],
        Icon::Alert => vec![vec![(12.0, 5.5), (12.0, 13.5)], vec![(12.0, 18.2), (12.0, 18.3)]],
        Icon::Stop => vec![],
    }
}

pub fn draw(c: &mut Canvas, icon: Icon, cx: f32, cy: f32, size: f32, col: Col) {
    if icon == Icon::Stop {
        return c.rrect(Rect::centered(cx, cy, size * 0.5, size * 0.5), size * 0.13, col);
    }
    let s = size / 24.0;
    let ls = lines(icon);
    let w = 1.9 * s;
    c.shape(Rect::centered(cx, cy, size, size), |x, y| {
        let (x, y) = ((x - cx) / s + 12.0, (y - cy) / s + 12.0);
        let d = ls.iter().flat_map(|l| l.windows(2)).fold(f32::MAX, |m, p| m.min(sd_segment(x, y, p[0], p[1])));
        (d * s - w / 2.0, col)
    });
}
