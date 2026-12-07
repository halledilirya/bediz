//! A frame's rows read for matching: each row hashed over the columns that scroll, in bands that
//! tell which parts show anything, and which rows are rare enough in the frame to place it.

use std::collections::HashMap;
use std::ops::Range;

use crate::image::Image;

const BANDS: usize = 8;
// A caret or a hover tint changes part of a row, so a row agrees with this many bands changed.
const MOST_DIFFERING: usize = 2;
// A row met this often in a frame, such as a card's body between its borders, fits many shifts.
pub(super) const MOST_REPEATS: usize = 6;
const SEED: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) whole: u64,
    bands: [u64; BANDS],
    shown: [bool; BANDS],
    pub(super) flat: bool,
}

pub(super) struct Frame {
    pub(super) image: Image,
    pub(super) rows: Vec<Row>,
    pub(super) telling: Vec<bool>,
}

impl Frame {
    pub(super) fn read(image: Image, (left, right): (usize, usize)) -> Option<Self> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(image.height() as usize).ok()?;
        for line in image.bgra().chunks_exact(row_bytes(image.width())) {
            rows.push(Row::read(line.get(left * 4..right * 4)?));
        }
        let telling = telling(&rows);
        Some(Self {
            image,
            rows,
            telling,
        })
    }
}

impl Row {
    fn read(bytes: &[u8]) -> Self {
        let (pixels, _) = bytes.as_chunks::<4>();
        let count = pixels.len();
        let mut bands = [SEED; BANDS];
        let mut shown = [false; BANDS];
        let mut firsts = [None; BANDS];
        let parts = bands.iter_mut().zip(&mut shown).zip(&mut firsts);
        for (band, ((hash, shows), first)) in parts.enumerate() {
            let part = pixels
                .get(band * count / BANDS..(band + 1) * count / BANDS)
                .unwrap_or_default();
            *first = part.first().copied();
            for pixel in part {
                *hash = (*hash ^ u64::from(u32::from_le_bytes(*pixel))).wrapping_mul(PRIME);
                *shows |= Some(*pixel) != *first;
            }
        }
        let colour = firsts.iter().flatten().next();
        let flat =
            !shown.contains(&true) && firsts.iter().flatten().all(|first| Some(first) == colour);
        let whole = bands
            .iter()
            .fold(SEED, |hash, band| (hash ^ band).wrapping_mul(PRIME));
        Self {
            whole,
            bands,
            shown,
            flat,
        }
    }

    pub(super) fn agrees(&self, other: &Self) -> bool {
        if self.whole == other.whole {
            return true;
        }
        let mut differing = 0;
        let mut alike = 0;
        for ((one, two), shows) in self.bands.iter().zip(&other.bands).zip(&self.shown) {
            if one != two {
                differing += 1;
            } else if *shows {
                alike += 1;
            }
        }
        // Plain bands agree between any two rows, so two short lines of text count as different.
        differing <= MOST_DIFFERING && alike > differing
    }
}

pub(super) fn row_bytes(width: u32) -> usize {
    (width as usize).saturating_mul(4)
}

// The area's edges stay out of matching, since a scroll bar's thumb moves while the rest scrolls.
pub(super) fn columns(width: u32) -> (usize, usize) {
    let width = width as usize;
    let margin = (width / 20).max((width / 4).min(32));
    (margin, width.saturating_sub(margin))
}

// Rows unchanged where they were at the top and the bottom are a header and a footer that stay.
pub(super) fn moving(before: &[Row], after: &[Row]) -> (usize, usize) {
    let top = before
        .iter()
        .zip(after)
        .take_while(|(one, two)| one.whole == two.whole)
        .count();
    let below = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(after.len().saturating_sub(top))
        .take_while(|(one, two)| one.whole == two.whole)
        .count();
    (top, after.len().saturating_sub(below))
}

fn telling(rows: &[Row]) -> Vec<bool> {
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for row in rows.iter().filter(|row| !row.flat) {
        *counts.entry(row.whole).or_default() += 1;
    }
    rows.iter()
        .map(|row| {
            !row.flat
                && counts
                    .get(&row.whole)
                    .is_some_and(|count| *count <= MOST_REPEATS)
        })
        .collect()
}

pub(super) fn content_outside(
    telling: &[bool],
    top: usize,
    bottom: usize,
    page: &Range<usize>,
) -> u32 {
    let outside = telling
        .iter()
        .enumerate()
        .filter(|(index, tells)| **tells && !(top..bottom).contains(index) && page.contains(index))
        .count();
    u32::try_from(outside).unwrap_or(u32::MAX)
}

// Blank rows count too, so a video's busy rows do not outweigh the page still around it.
pub(super) fn changed_rows(before: &[Row], after: &[Row], page: &Range<usize>) -> u32 {
    let changed = after
        .iter()
        .zip(before)
        .enumerate()
        .filter(|(index, (row, other))| page.contains(index) && row.whole != other.whole)
        .count();
    u32::try_from(changed).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scroll::tests::{PLAIN, WIDTH, noise, sparse};

    fn row(bgra: &[u8]) -> Row {
        Row::read(bgra)
    }

    #[test]
    fn two_short_lines_of_text_differ_though_their_blank_bands_agree() {
        assert!(!row(&sparse(1, 3)).agrees(&row(&sparse(1, 5))));
    }

    #[test]
    fn a_caret_in_a_long_line_leaves_it_agreeing() {
        let line = noise(1, 7);
        let mut caret = line.clone();
        caret[30 * 4..31 * 4].fill(0);
        assert!(row(&line).agrees(&row(&caret)));
    }

    #[test]
    fn a_caret_beside_a_short_line_leaves_it_agreeing() {
        let line = sparse(1, 11);
        let mut caret = line.clone();
        caret[50 * 4..51 * 4].fill(0);
        assert!(row(&line).agrees(&row(&caret)));
    }

    #[test]
    fn a_tint_across_most_of_a_line_is_another_row() {
        let line = noise(1, 13);
        let mut tinted = line.clone();
        tinted[8 * 4..56 * 4].fill(9);
        assert!(!row(&line).agrees(&row(&tinted)));
    }

    #[test]
    fn a_row_of_one_colour_is_flat_and_one_with_any_mark_is_not() {
        let plain = PLAIN.repeat(WIDTH as usize);
        assert!(row(&plain).flat);
        let mut marked = plain.clone();
        marked[40 * 4..41 * 4].fill(0);
        assert!(!row(&marked).flat);
        let mut halves = plain;
        halves[32 * 4..].fill(0);
        assert!(!row(&halves).flat);
    }

    #[test]
    fn the_edges_kept_out_of_matching_leave_room_in_the_middle() {
        assert_eq!(columns(1920), (96, 1824));
        assert_eq!(columns(400), (32, 368));
        assert_eq!(columns(100), (25, 75));
        assert_eq!(columns(3), (0, 3));
    }
}
