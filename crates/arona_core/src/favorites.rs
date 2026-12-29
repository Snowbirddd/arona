//! Row layout of the sidebar's favorites grid, shared by the sidebar and its editor in Settings.
//! A row is `(slots, tiles)`: how many places it has and how many of them hold a favorite.

use crate::appearance::UiStyle;

/// Most favorites one row can hold.
pub const MAX_PER_ROW: usize = 8;

/// Rows for `count` favorites. A user `pattern` repeats until every favorite has a place; an empty
/// one is the style's own layout for a sidebar with `inner_w` of room.
pub fn rows(pattern: &[u8], count: usize, style: UiStyle, inner_w: f32) -> Vec<(usize, usize)> {
    let zendia = style == UiStyle::Zendia;
    let cols = if zendia {
        // As many as fit 48px tiles, 2 to 4.
        (((inner_w + 4.0) / 52.0) as usize).clamp(2, 4).min(count.max(1))
    } else {
        3
    };
    let mut rows = Vec::new();
    let mut left = count;
    while left > 0 {
        let slots = pattern
            .get(rows.len() % pattern.len().max(1))
            .map_or(cols, |&n| usize::from(n).clamp(1, MAX_PER_ROW));
        let tiles = slots.min(left);
        // Zendia's own layout widens a short last row instead of leaving it open.
        rows.push((if pattern.is_empty() && zendia { tiles } else { slots }, tiles));
        left -= tiles;
    }
    rows
}

/// [`rows`] plus the rows of `pattern` that no favorite has reached yet.
pub fn editor_rows(pattern: &[u8], count: usize, style: UiStyle, inner_w: f32) -> Vec<(usize, usize)> {
    let mut rows = rows(pattern, count, style, inner_w);
    let rest = pattern.iter().skip(rows.len()).map(|&n| (usize::from(n).clamp(1, MAX_PER_ROW), 0));
    rows.extend(rest);
    rows
}

/// The pattern that gives `rows`.
pub fn pattern(rows: &[(usize, usize)]) -> Vec<u8> {
    rows.iter().map(|r| r.0 as u8).collect()
}

/// Pattern after row `row` (`rows.len()` adds one) gets `slots` places.
pub fn resize_row(rows: &[(usize, usize)], row: usize, slots: usize) -> Vec<u8> {
    let mut out = pattern(rows);
    let slots = slots.clamp(1, MAX_PER_ROW) as u8;
    match out.get_mut(row) {
        Some(n) => *n = slots,
        None => out.push(slots),
    }
    // Rows that lost all their favorites to a wider one go; rows that were already empty stay.
    let mut left: usize = rows.iter().map(|r| r.1).sum();
    let mut filled = 0;
    while left > 0 && filled < out.len() {
        left = left.saturating_sub(usize::from(out[filled]));
        filled += 1;
    }
    let was_filled = rows.iter().filter(|r| r.1 > 0).count();
    let from = filled.max(row + 1);
    if from < was_filled {
        out.drain(from..was_filled);
    }
    out
}

/// Takes the favorite at `from` out of its row and puts it at the end of row `to` (`rows.len()`
/// is a new row). Returns its new position in the list and the new pattern; None when row `to` is
/// full or `from` doesn't exist.
pub fn move_to_row(rows: &[(usize, usize)], from: usize, to: usize) -> Option<(usize, Vec<u8>)> {
    let mut rows = rows.to_vec();
    if to >= rows.len() {
        rows.push((0, 0));
    }
    let to = to.min(rows.len() - 1);
    let mut end = 0;
    let src = rows.iter().position(|r| {
        end += r.1;
        from < end
    })?;
    if src != to {
        let (slots, tiles) = rows[src];
        let tiles = tiles - 1;
        // An open place stays open, but an empty row goes.
        rows[src] = (if tiles == 0 { 0 } else if tiles + 1 == slots { tiles } else { slots }, tiles);
        rows[to].1 += 1;
        rows[to].0 = rows[to].0.max(rows[to].1);
        if rows[to].0 > MAX_PER_ROW {
            return None;
        }
        // Favorites fill places in order, so an open place above would take this one.
        for r in &mut rows[..to] {
            r.0 = r.1;
        }
    }
    let index = rows[..=to].iter().map(|r| r.1).sum::<usize>() - 1;
    rows.retain(|r| r.0 > 0);
    Some((index, pattern(&rows)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pattern: &[u8], count: usize) -> Vec<(usize, usize)> {
        editor_rows(pattern, count, UiStyle::Default, 232.0)
    }

    #[test]
    fn rows_follow_the_pattern_and_repeat_it() {
        assert_eq!(at(&[], 5), [(3, 3), (3, 2)]);
        assert_eq!(at(&[2, 1], 5), [(2, 2), (1, 1), (2, 2)]);
        assert_eq!(at(&[2, 1, 4], 2), [(2, 2), (1, 0), (4, 0)]);
        assert_eq!(rows(&[], 5, UiStyle::Zendia, 240.0), [(4, 4), (1, 1)]);
        assert!(at(&[], 0).is_empty());
    }

    #[test]
    fn resizing_a_row_drops_only_rows_it_emptied() {
        assert_eq!(resize_row(&at(&[], 5), 0, 2), [2, 3]);
        assert_eq!(resize_row(&at(&[], 5), 0, 5), [5]);
        assert_eq!(resize_row(&at(&[], 5), 2, 4), [3, 3, 4]);
        // The empty third row was set up by hand.
        assert_eq!(resize_row(&at(&[1, 1, 4], 2), 0, 2), [2, 4]);
        assert_eq!(resize_row(&[], 0, 4), [4]);
    }

    #[test]
    fn a_moved_favorite_lands_in_the_row_it_was_dropped_on() {
        for (pat, count) in [(&[][..], 5), (&[2, 1, 2], 5), (&[4, 3], 5), (&[2, 1, 4], 2), (&[1], 1)] {
            let before = at(pat, count);
            for from in 0..count {
                for to in 0..=before.len() {
                    let (index, new) = move_to_row(&before, from, to).unwrap();
                    let after = at(&new, count);
                    assert_eq!(after.iter().map(|r| r.1).sum::<usize>(), count);
                    // The row holding `index` is `to`, one up if the move emptied a row above it.
                    let mut end = 0;
                    let row = after.iter().position(|r| { end += r.1; index < end }).unwrap();
                    assert_eq!(index + 1, end, "last in its row: {pat:?} {from}->{to}");
                    let gone = before.iter().enumerate().take(to).filter(|&(i, r)| {
                        let start: usize = before[..i].iter().map(|r| r.1).sum();
                        r.1 == 0 || (r.1 == 1 && start == from)
                    }).count();
                    assert_eq!(row, to - gone, "{pat:?} {from}->{to}");
                }
            }
        }
        assert_eq!(move_to_row(&at(&[8, 1], 9), 8, 0), None);
        assert_eq!(move_to_row(&at(&[], 2), 5, 0), None);
    }
}
