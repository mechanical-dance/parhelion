//! The last thing on the screen: a parhelion in the theme's colours. Two arcs of a ring, each with
//! a sundog, spin clockwise around the sun and outward until they are off the screen.

use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    time::Duration,
};

use helix_view::graphics::Rect;

use super::{look::Look, paint::*};

pub const LENGTH: Duration = Duration::from_millis(300);
/// How long one picture stays.
pub const FRAME: Duration = Duration::from_millis(8);

/// How far everything turns. More than once around happens before the sundogs reach the edge.
const TURN: f32 = 4.0 * PI;

/// Part of a ring with its sundog. Lengths are in halves of the screen's height, and angles go
/// clockwise from the right.
struct Arc {
    radius: f32,
    dog: f32,
    /// How far the arc reaches from the sundog, against the clock and with it.
    back: f32,
    ahead: f32,
}

const ARCS: [Arc; 2] = [
    Arc {
        radius: 0.5,
        dog: PI,
        back: 1.15,
        ahead: 1.15,
    },
    Arc {
        radius: 0.66,
        dog: 0.42,
        back: 1.2,
        ahead: 0.0,
    },
];
const SUN: f32 = 0.125;
const SUN_RAYS: f32 = 0.27;
const DOG: f32 = 0.2;

impl Arc {
    /// The radius and the sundog's angle, `t` of the way through. It spins evenly, stays close at
    /// first and then shoots out.
    fn at(&self, t: f32, far: f32) -> (f32, f32) {
        let end = far + DOG * 1.5;
        (
            self.radius + (end - self.radius) * t.powi(3),
            self.dog + TURN * t,
        )
    }
}

/// A star with four points and hollow sides: under 1 inside.
fn star(u: f32, v: f32, reach: f32) -> f32 {
    ((u.abs() / reach).sqrt() + (v.abs() / reach).sqrt()).powi(2)
}

/// The light at a point `x`, `y` from the sun, `t` of the way through (0 to 1). `far` is the
/// distance to the corners, and `fine` the width of a column.
fn light_at(x: f32, y: f32, t: f32, far: f32, fine: f32, look: &Look) -> Option<C> {
    let d = x.hypot(y);
    let glare = |c: C, t: f32| mix(look.text, c, t);

    // The sun goes out while the rings leave.
    let sun = 1.0 - ((t - 0.45) / 0.5).clamp(0.0, 1.0).powi(2);
    if sun > 0.0 && (d < SUN * sun || star(x, y, SUN_RAYS * sun) < 1.0) {
        return Some(glare(look.cursor, d / SUN_RAYS));
    }

    for arc in &ARCS {
        let (radius, dog) = arc.at(t, far);
        if (d - radius).abs() > DOG {
            continue;
        }
        // The sundog turns with its ring. Its light is split from the sun's side outward.
        let (sin, cos) = dog.sin_cos();
        let (u, v) = (x * cos + y * sin - radius, y * cos - x * sin);
        if star(u, v, DOG) < 1.0 {
            let split = around(&look.ring, 0.42 - 0.4 * u / DOG);
            return Some(glare(split, 0.25 + 2.5 * u.hypot(v) / DOG));
        }
        let from = (y.atan2(x) - dog + PI).rem_euclid(TAU) - PI;
        let reach = if from < 0.0 { arc.back } else { arc.ahead };
        if from.abs() < reach {
            let along = from / reach;
            // The line gets thinner toward its ends.
            let wide = 0.012 * (along * FRAC_PI_2).cos() + 0.4 * fine;
            if (d - radius).abs() < wide {
                return Some(around(&look.ring, 0.42 + 0.4 * along));
            }
        }
    }
    None
}

/// A cell's quarters: top left 1, top right 2, bottom left 4, bottom right 8. Terminals draw these
/// themselves, without gaps, where finer blocks would come from a font.
const QUARTERS: [&str; 16] = [
    " ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█",
];

/// Draw the whole screen, `t` of the way through (0 to 1).
pub fn draw(p: &mut Paint, t: f32) {
    let (screen, look) = (p.surface.area, p.look);
    p.fill(screen, look.base);
    // A cell is twice as tall as it is wide.
    let (w, h) = (screen.width as f32 / 2.0, screen.height as f32);
    let unit = w.min(h);
    let far = w.hypot(h) / unit;
    for row in 0..screen.height {
        for col in 0..screen.width {
            // Four samples in each quarter soften the edges.
            let quarters = [0, 1, 2, 3].map(|q| {
                let (mut hits, mut sum) = (0.0, [0.0; 3]);
                for i in 0..4 {
                    let right = (q % 2) as f32 * 0.5 + (i % 2) as f32 * 0.25 + 0.125;
                    let down = (q / 2) as f32 + (i / 2) as f32 * 0.5 + 0.25;
                    let x = (col as f32 + right - w) / unit;
                    let y = (row as f32 * 2.0 + down - h) / unit;
                    if let Some(c) = light_at(x, y, t, far, 1.0 / unit, &look) {
                        hits += 1.0;
                        sum = [0, 1, 2].map(|k| sum[k] + c[k]);
                    }
                }
                (hits, sum)
            });
            // A cell has two colours: one for its lit quarters and one for the others.
            let blend = |lit: bool| {
                let (mut n, mut hits, mut sum) = (0.0, 0.0, [0.0; 3]);
                for (h, s) in quarters.iter().filter(|q| (q.0 >= 2.0) == lit) {
                    n += 4.0;
                    hits += h;
                    sum = [0, 1, 2].map(|k| sum[k] + s[k]);
                }
                (hits > 0.0).then(|| mix(look.base, sum.map(|v| v / hits), hits / n))
            };
            let (x, y) = (screen.x + col, screen.y + row);
            if let Some(c) = blend(false) {
                p.fill(Rect::new(x, y, 1, 1), c);
            }
            if let Some(c) = blend(true) {
                let on = (0..4).filter(|&q| quarters[q].0 >= 2.0).map(|q| 1 << q);
                p.set(x, y, QUARTERS[on.sum::<usize>()], c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tui::buffer::Buffer as Surface;

    /// The cells that differ from the top left corner.
    fn lit(w: u16, h: u16, t: f32) -> Vec<(u16, u16)> {
        let mut surface = Surface::empty(Rect::new(0, 0, w, h));
        let look = Look::of(&Default::default());
        draw(&mut Paint::new(&mut surface, look), t);
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&at| surface[at] != surface[(0, 0)])
            .collect()
    }

    #[test]
    fn it_starts_whole_and_leaves_nothing() {
        for (w, h) in [(200, 60), (80, 24), (60, 80), (3, 2), (0, 0)] {
            assert!(lit(w, h, 1.0).is_empty(), "{w}x{h}");
        }
        let start = lit(200, 60, 0.0);
        assert!(start.contains(&(100, 30)));
        assert!(start.iter().all(|&(_, y)| y > 0 && y < 59));
    }

    #[test]
    fn the_sundogs_go_around_once_before_they_leave() {
        // The distance to the corners in a square window, a usual one and a wide one.
        for far in [1.42, 2.0, 2.7] {
            for arc in &ARCS {
                let turned = (0..=1000)
                    .map(|i| arc.at(i as f32 / 1000.0, far))
                    .take_while(|at| at.0 < 1.0)
                    .last()
                    .map_or(0.0, |at| at.1 - arc.dog);
                assert!(turned >= TAU, "{far} {turned}");
            }
        }
    }
}
