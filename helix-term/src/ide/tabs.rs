//! Which of a panel's tabs its title row has room for.

/// A name is cut no shorter than this to fit more in.
const SHORTEST: u16 = 6;
/// The most a name gets when not all tabs fit.
const CROWDED: u16 = 10;
/// The columns of a count of those left out, such as ` 12›`.
const COUNT: u32 = 4;

#[derive(PartialEq, Debug)]
pub struct Fit {
    /// The tabs shown: `from..to`.
    pub from: usize,
    pub to: usize,
    /// Names are cut to this many columns.
    pub longest: u16,
}

/// Fit names of these widths, each with a column of air on both sides, into `room` columns. All
/// of them if they can be, if need be shortened; otherwise those around the current one. `None`
/// when not even that one fits.
pub fn fit(widths: &[u16], current: usize, room: u16) -> Option<Fit> {
    let room = u32::from(room);
    let tab = |w: u16, longest: u16| u32::from(w.min(longest)) + 2;
    let all = |longest| widths.iter().map(|&w| tab(w, longest)).sum::<u32>();
    let widest = widths.iter().copied().max()?.max(SHORTEST);
    if let Some(longest) = (SHORTEST..=widest).rev().find(|&l| all(l) <= room) {
        return Some(Fit {
            from: 0,
            to: widths.len(),
            longest,
        });
    }
    // Room for the counts at both ends stays free.
    let room = room.checked_sub(2 * COUNT)?;
    let longest = (SHORTEST..=CROWDED)
        .rev()
        .find(|&l| tab(widths[current], l) <= room)?;
    let (mut from, mut to) = (current, current + 1);
    let mut used = tab(widths[current], longest);
    loop {
        let before = used;
        if to < widths.len() && used + tab(widths[to], longest) <= room {
            used += tab(widths[to], longest);
            to += 1;
        }
        if from > 0 && used + tab(widths[from - 1], longest) <= room {
            from -= 1;
            used += tab(widths[from], longest);
        }
        if used == before {
            break;
        }
    }
    Some(Fit { from, to, longest })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(from: usize, to: usize, longest: u16) -> Option<Fit> {
        Some(Fit { from, to, longest })
    }

    #[test]
    fn all_are_shown_if_they_can_be() {
        assert_eq!(fit(&[2, 12], 0, 40), shown(0, 2, 12));
        assert_eq!(fit(&[12, 12, 12], 0, 30), shown(0, 3, 8));
    }

    #[test]
    fn many_are_shown_around_the_current_one() {
        let many = [8; 20];
        for current in 0..20 {
            let fit = fit(&many, current, 40).unwrap();
            assert!((fit.from..fit.to).contains(&current));
            let used = (fit.to - fit.from) as u16 * (fit.longest.min(8) + 2);
            assert!(used <= 40 - 8 && fit.to - fit.from >= 3, "{fit:?}");
        }
    }

    #[test]
    fn a_narrow_row_has_no_room_for_names() {
        assert_eq!(fit(&[8, 8], 0, 12), None);
        assert_eq!(fit(&[8, 8], 0, 0), None);
        for room in 0..80 {
            for n in 2..9 {
                let widths = vec![14; n];
                if let Some(fit) = fit(&widths, n - 1, room) {
                    let used = (fit.to - fit.from) as u16 * (fit.longest + 2);
                    assert!(used <= room, "{room} {n} {fit:?}");
                }
            }
        }
    }
}
