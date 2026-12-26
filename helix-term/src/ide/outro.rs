//! The last thing on the screen: a parhelion in the theme's colours. Two sundogs circle the sun
//! clockwise and spiral outward, one around the top right corner and one around the bottom left.

use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    time::Duration,
};

use helix_view::graphics::Rect;

use super::{look::Look, paint::*};

pub const LENGTH: Duration = Duration::from_millis(300);
/// How long one picture stays.
pub const FRAME: Duration = Duration::from_millis(8);

/// The time between two points of a path.
const STEP: f32 = 0.01;

/// A sundog and its arc. Lengths are in halves of the screen's height, and angles go clockwise
/// from the right.
struct Dog {
    radius: f32,
    angle: f32,
    /// How far the arc reaches behind it, and ahead of it at the start.
    back: f32,
    ahead: f32,
    /// How hard it pushes forward at the start, where the sun's pull at a distance of 1 is 1. This
    /// decides where it leaves: a little less and it leaves later, farther around.
    push: f32,
}

const DOGS: [Dog; 2] = [
    Dog {
        radius: 0.5,
        angle: PI,
        back: 1.15,
        ahead: 1.15,
        push: 0.058,
    },
    Dog {
        radius: 0.66,
        angle: 0.42,
        back: 1.2,
        ahead: 0.0,
        push: 0.04,
    },
];
const SUN: f32 = 0.125;
const SUN_RAYS: f32 = 0.27;
const DOG: f32 = 0.2;

/// Where a sundog is at one moment, and the line it flies along.
struct Flight {
    /// Angle and distance from the sun, `STEP` apart in time. The angle only grows.
    line: Vec<(f32, f32)>,
    /// Where on the line the sundog is.
    at: usize,
}

impl Dog {
    /// The whole way, and how many steps of it the arc is long. It ends when all of
    /// it is off the screen, which reaches `edge` to the side and down from the sun.
    fn path(&self, edge: (f32, f32)) -> (Vec<(f32, f32)>, usize) {
        // Until it starts pushing, it is on a circular orbit.
        // The sun's pull fades with the distance, not its square as in the sky: there, the way out
        // would soon be a straight line. This makes the speed of every circular orbit 1.
        let turn = STEP / self.radius;
        let tail = (self.back / turn) as usize;
        let mut path: Vec<(f32, f32)> = (0..=tail)
            .map(|i| (self.angle - (tail - i) as f32 * turn, self.radius))
            .collect();
        let (mut out, mut around) = (0.0, 1.0);
        let (mut angle, mut r) = (self.angle, self.radius);
        let on_screen = |(angle, r): (f32, f32), more: f32| {
            (r * angle.cos()).abs() < edge.0 + more && (r * angle.sin()).abs() < edge.1 + more
        };
        while on_screen(path[path.len() - 1], DOG)
            || path[path.len() - 1 - tail..]
                .iter()
                .any(|&p| on_screen(p, 0.03))
        {
            // It pushes harder the farther out it is.
            let push = self.push * (r / self.radius).powi(3) / f32::hypot(out, around);
            let pull = around * around / r - 1.0 / r;
            let drag = -out * around / r;
            out += (pull + push * out) * STEP;
            around += (drag + push * around) * STEP;
            angle += around / r * STEP;
            r += out * STEP;
            // The spiral is round at first. It grows into the shape of the window, with round
            // corners, so it fills the corners and still bends when it leaves.
            let grown = ((r - self.radius) / (1.0 - self.radius)).min(1.0);
            let grown = grown * grown * (3.0 - 2.0 * grown);
            let (sin, cos) = angle.sin_cos();
            let corner = (sin.abs().powi(3) + cos.abs().powi(3)).cbrt().recip();
            let r = r * (1.0 + (corner - 1.0) * grown);
            let x = r * cos * (1.0 + (edge.0 - 1.0) * grown);
            let y = r * sin * (1.0 + (edge.1 - 1.0) * grown);
            let moved = (y.atan2(x) - angle + PI).rem_euclid(TAU) - PI;
            path.push((angle + moved, x.hypot(y)));
        }
        (path, tail)
    }

    /// `t` of the way through (0 to 1).
    fn fly(&self, t: f32, edge: (f32, f32)) -> Flight {
        let (path, tail) = self.path(edge);
        let at = tail + (t * (path.len() - 1 - tail) as f32).round() as usize;
        // The part of the arc that is ahead at the start stays, and the sundog flies along it.
        let ahead = path.partition_point(|p| p.0 < self.angle + self.ahead);
        let end = ahead.clamp(at + 1, path.len().max(at + 1));
        Flight {
            line: path[at - tail..end].to_vec(),
            at: tail,
        }
    }
}

impl Flight {
    /// How far a point is from the line, and how far along it is: -1 at the back, 0 at the
    /// sundog, 1 at the front.
    fn near(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let (first, dog) = (self.line[0].0, self.line[self.at].0);
        let last = self.line[self.line.len() - 1].0;
        let angle = first + (y.atan2(x) - first).rem_euclid(TAU);
        let i = self.line.partition_point(|p| p.0 < angle);
        if i == 0 || i == self.line.len() {
            return None;
        }
        let ((a, r), (b, s)) = (self.line[i - 1], self.line[i]);
        let steep = (s - r) / (b - a);
        let r = r + (angle - a) * steep;
        // The line is not a circle, so straight up is not the shortest way to it.
        let off = (x.hypot(y) - r).abs() / (steep / r).hypot(1.0);
        let reach = if angle < dog { dog - first } else { last - dog };
        Some((off, (angle - dog) / reach))
    }
}

/// A star with four/// A star with four points and hollow sides: under 1 inside.
fn star(u: f32, v: f32, reach: f32) -> f32 {
    ((u.abs() / reach).sqrt() + (v.abs() / reach).sqrt()).powi(2)
}

/// The light at a point `x`, `y` from the sun, `t` of the way through (0 to 1). `fine` is the width
/// of a column.
fn light_at(x: f32, y: f32, t: f32, flights: &[Flight], fine: f32, look: &Look) -> Option<C> {
    let d = x.hypot(y);

    // The sun goes out while the sundogs leave.
    let sun = 1.0 - ((t - 0.45) / 0.5).clamp(0.0, 1.0).powi(2);
    if sun > 0.0 && (d < SUN * sun || star(x, y, SUN_RAYS * sun) < 1.0) {
        return Some(mix(look.text, look.cursor, d / SUN_RAYS));
    }

    for flight in flights {
        let (angle, radius) = flight.line[flight.at];
        let (sin, cos) = angle.sin_cos();
        let (u, v) = (x * cos + y * sin - radius, y * cos - x * sin);
        if star(u, v, DOG) < 1.0 {
            return Some(look.accent);
        }
        if let Some((off, along)) = flight.near(x, y) {
            // The line gets thinner toward its ends.
            if off < 0.012 * (along * FRAC_PI_2).cos() + 0.4 * fine {
                return Some(look.accent);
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
    if screen.area() == 0 {
        return;
    }
    // One column more, for the width of the arcs in a small window.
    let edge = ((w + 1.0) / unit, (h + 1.0) / unit);
    let flights = DOGS.map(|dog| dog.fly(t, edge));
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
                    if let Some(c) = light_at(x, y, t, &flights, 1.0 / unit, &look) {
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
    fn the_sundogs_go_around_opposite_corners_after_a_turn() {
        for edge in [(1.0, 1.0), (1.7, 1.0), (2.5, 1.0), (1.0, 1.3)] {
            for (dog, side) in DOGS.iter().zip([1.0, -1.0]) {
                let (path, tail) = dog.path(edge);
                assert!(path.windows(2).all(|p| p[1].0 > p[0].0), "{edge:?}");
                // Its way on the screen, as parts of the way to the edges.
                let seen: Vec<_> = path[tail..]
                    .iter()
                    .map(|&(angle, r)| {
                        let (x, y) = (r * angle.cos() / edge.0, r * angle.sin() / edge.1);
                        (angle - dog.angle, x * side, y * side)
                    })
                    .filter(|&(_, x, y)| x.abs() < 1.0 && y.abs() < 1.0)
                    .collect();
                assert!(seen.iter().any(|&(_, x, y)| x > 0.75 && y < -0.75));
                // It leaves by the side, past the corner.
                let (turned, x, y) = seen[seen.len() - 1];
                assert!(turned > TAU && x > 0.95 && y > -0.7, "{edge:?} {x} {y}");
            }
        }
    }
}
