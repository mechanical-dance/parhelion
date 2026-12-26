//! How the terminals of one tab share the panel. A split halves the one it is made in, as in
//! Zellij.

use std::collections::BTreeMap;

use helix_view::graphics::Rect;

/// The least a terminal is given: columns and rows.
const LEAST: (u16, u16) = (10, 2);

#[derive(Debug, PartialEq)]
pub enum Layout {
    One(u32),
    Two {
        /// One above the other; otherwise side by side.
        down: bool,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

/// A line between two terminals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub area: Rect,
    /// It runs from left to right.
    pub level: bool,
}

/// Where everything is.
#[derive(Debug, Default, PartialEq)]
pub struct Places {
    pub terminals: Vec<(u32, Rect)>,
    pub lines: Vec<Line>,
}

/// Halve `area`, with a line between the halves. `None` when they would be too small.
fn halve(area: Rect, down: bool) -> Option<(Rect, Line, Rect)> {
    let Rect {
        x,
        y,
        width,
        height,
    } = area;
    let (room, least) = if down {
        (height, LEAST.1)
    } else {
        (width, LEAST.0)
    };
    if room < 2 * least + 1 {
        return None;
    }
    let half = room / 2;
    let rest = room - half - 1;
    let line = |area| Line { area, level: down };
    Some(if down {
        (
            Rect::new(x, y, width, half),
            line(Rect::new(x, y + half, width, 1)),
            Rect::new(x, y + half + 1, width, rest),
        )
    } else {
        (
            Rect::new(x, y, half, height),
            line(Rect::new(x + half, y, 1, height)),
            Rect::new(x + half + 1, y, rest, height),
        )
    })
}

pub fn has_room(area: Rect, down: bool) -> bool {
    halve(area, down).is_some()
}

impl Layout {
    /// All of them, from the top left to the bottom right.
    pub fn ids(&self) -> Vec<u32> {
        match self {
            Self::One(id) => vec![*id],
            Self::Two { first, second, .. } => [first.ids(), second.ids()].concat(),
        }
    }

    /// Put `new` to the right of `at`, or below it.
    pub fn split(&mut self, at: u32, down: bool, new: u32) {
        match self {
            Self::One(id) if *id == at => {
                *self = Self::Two {
                    down,
                    first: Box::new(Self::One(at)),
                    second: Box::new(Self::One(new)),
                }
            }
            Self::One(_) => {}
            Self::Two { first, second, .. } => {
                first.split(at, down, new);
                second.split(at, down, new);
            }
        }
    }

    /// Take one out. What it shared its room with gets all of it, and the first of those is
    /// returned. `None` when it is the only one, or not here.
    pub fn remove(&mut self, id: u32) -> Option<u32> {
        let Self::Two { first, second, .. } = self else {
            return None;
        };
        let rest = if **first == Self::One(id) {
            second
        } else if **second == Self::One(id) {
            first
        } else {
            return first.remove(id).or_else(|| second.remove(id));
        };
        let rest = std::mem::replace(&mut **rest, Self::One(id));
        *self = rest;
        self.ids().first().copied()
    }

    /// Share out `area`. Where there is no room for both halves, the one with `current` gets it.
    pub fn places(&self, area: Rect, current: u32) -> Places {
        let mut places = Places::default();
        self.place(area, current, &mut places);
        places
    }

    fn place(&self, area: Rect, current: u32, places: &mut Places) {
        match self {
            Self::One(id) => places.terminals.push((*id, area)),
            Self::Two {
                down,
                first,
                second,
            } => {
                if let Some((one, line, two)) = halve(area, *down) {
                    first.place(one, current, places);
                    places.lines.push(line);
                    second.place(two, current, places);
                } else if second.ids().contains(&current) {
                    second.place(area, current, places);
                } else {
                    first.place(area, current, places);
                }
            }
        }
    }
}

/// The lines cell by cell, joined where one ends at another.
pub fn cells(lines: &[Line]) -> Vec<(u16, u16, &'static str)> {
    const UP: u8 = 1;
    const DOWN: u8 = 2;
    const LEFT: u8 = 4;
    const RIGHT: u8 = 8;
    let mut cells = BTreeMap::new();
    for Line { area, level } in lines {
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                cells.insert((x, y), if *level { LEFT | RIGHT } else { UP | DOWN });
            }
        }
    }
    for Line { area, level } in lines {
        let (before, after) = if *level {
            (
                (area.x.checked_sub(1).map(|x| (x, area.y)), RIGHT),
                ((area.right(), area.y), LEFT),
            )
        } else {
            (
                (area.y.checked_sub(1).map(|y| (area.x, y)), DOWN),
                ((area.x, area.bottom()), UP),
            )
        };
        for (at, arm) in [before, (Some(after.0), after.1)] {
            if let Some(cell) = at.and_then(|at| cells.get_mut(&at)) {
                *cell |= arm;
            }
        }
    }
    cells
        .into_iter()
        .map(|((x, y), arms)| {
            let symbol = match arms {
                3 => "│",
                12 => "─",
                14 => "┬",
                13 => "┴",
                11 => "├",
                7 => "┤",
                _ => "┼",
            };
            (x, y, symbol)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 on the left, 2 over 3 on the right.
    fn three() -> Layout {
        let mut layout = Layout::One(1);
        layout.split(1, false, 2);
        layout.split(2, true, 3);
        layout
    }

    #[test]
    fn a_split_halves_the_one_it_is_made_in() {
        let places = three().places(Rect::new(5, 10, 81, 11), 1);
        assert_eq!(
            places.terminals,
            [
                (1, Rect::new(5, 10, 40, 11)),
                (2, Rect::new(46, 10, 40, 5)),
                (3, Rect::new(46, 16, 40, 5)),
            ]
        );
        let cells = cells(&places.lines);
        assert_eq!(cells.len(), 11 + 40);
        assert!(cells.contains(&(45, 14, "│")));
        assert!(cells.contains(&(45, 15, "├")));
        assert!(cells.contains(&(46, 15, "─")));
    }

    #[test]
    fn lines_join() {
        let mut layout = three();
        let at = |layout: &Layout| {
            let cells = cells(&layout.places(Rect::new(0, 0, 81, 11), 1).lines);
            cells.iter().find(|c| (c.0, c.1) == (40, 5)).unwrap().2
        };
        assert_eq!(at(&layout), "├");
        layout.split(1, true, 4);
        assert_eq!(at(&layout), "┼");
    }

    #[test]
    fn what_is_left_gets_the_room() {
        let mut layout = three();
        assert_eq!(layout.remove(1), Some(2));
        assert_eq!(layout.ids(), [2, 3]);
        assert_eq!(layout.remove(3), Some(2));
        assert_eq!(layout, Layout::One(2));
        assert_eq!(layout.remove(2), None);
        let mut layout = three();
        assert_eq!(layout.remove(2), Some(3));
        assert_eq!(layout.ids(), [1, 3]);
        assert_eq!(layout.remove(9), None);
    }

    #[test]
    fn without_room_the_current_one_shows() {
        for (w, h) in [(0, 0), (15, 3), (20, 11), (81, 4)] {
            let area = Rect::new(0, 0, w, h);
            for current in 1..4 {
                let places = three().places(area, current);
                assert!(places.terminals.iter().any(|t| t.0 == current));
                for (_, r) in places.terminals {
                    assert_eq!(r.intersection(area), r);
                }
            }
        }
    }
}
