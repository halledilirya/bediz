//! The tall image a scrolling capture builds: each frame's new rows added at a seam whose rows
//! agree on both sides, with the rows under the last frame's edge held back as its footer.

use std::ops::RangeInclusive;

use super::rows::{Frame, Row, row_bytes};
use crate::image::Image;

// Rows that agree on both sides of a seam make a line of text cut off or doubled there unlikely.
const SEAM: u32 = 2;

pub(super) struct Joined {
    bgra: Vec<u8>,
    rows: u32,
    edge: u32,
    tail: u32,
    unchanged: u32,
}

#[derive(Debug)]
pub(super) enum Added {
    Grew(u32),
    Full,
    Gap,
    NoSeam,
    NoMemory,
}

impl Joined {
    pub(super) fn start(anchor: &Frame, bottom: u32) -> Option<Self> {
        let row = row_bytes(anchor.image.width());
        let kept = anchor
            .image
            .bgra()
            .get(..(bottom as usize).checked_mul(row)?)?;
        let footer = (anchor.image.height().saturating_sub(bottom) as usize).saturating_mul(row);
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(kept.len().saturating_add(footer))
            .ok()?;
        bgra.extend_from_slice(kept);
        Some(Self {
            bgra,
            rows: bottom,
            edge: bottom,
            tail: 0,
            unchanged: 0,
        })
    }

    pub(super) fn height(&self, frame: u32) -> u32 {
        self.rows.saturating_add(frame.saturating_sub(self.edge))
    }

    pub(super) fn rows(&self) -> u32 {
        self.rows
    }

    pub(super) fn take_rows_unchanged_since(&mut self) -> u32 {
        std::mem::replace(&mut self.unchanged, self.rows)
    }

    pub(super) fn row<'a>(&'a self, index: u32, last: &'a Image) -> Option<&'a [u8]> {
        let row = row_bytes(last.width());
        let (bgra, index) = match index.checked_sub(self.rows) {
            None => (self.bgra.as_slice(), index),
            Some(below) => (last.bgra(), self.edge.checked_add(below)?),
        };
        let start = (index as usize).checked_mul(row)?;
        bgra.get(start..start.checked_add(row)?)
    }

    pub(super) fn add(
        &mut self,
        (anchor, frame): (&Frame, &Frame),
        shift: u32,
        (top, found): (u32, u32),
        most_rows: u32,
    ) -> Added {
        // Rows held back under the last edge that moved past the new frame's top would leave a gap.
        let Some(edge) = self.edge.checked_sub(shift).filter(|edge| *edge >= top) else {
            return Added::Gap;
        };
        let height = anchor.image.height();
        let bottom = kept((anchor, frame), self.edge, found, shift);
        if bottom <= edge {
            self.edge = edge;
            self.tail = self.tail.saturating_sub(shift).max(top);
            return Added::Grew(0);
        }
        // Only the image's last rows, which the anchor also shows, may be taken back for the seam.
        let lowest = self
            .tail
            .max(top.saturating_add(shift))
            .saturating_add(SEAM);
        let highest = self.edge.min(height.saturating_sub(SEAM));
        let Some(seam) = seam((&anchor.rows, &frame.rows), shift, lowest..=highest) else {
            return Added::NoSeam;
        };
        let from = seam.saturating_sub(shift);
        let rows = self.rows.saturating_sub(self.edge.saturating_sub(seam));
        let footer = height.saturating_sub(bottom);
        let wanted = bottom.saturating_sub(from);
        let room = most_rows.saturating_sub(rows).saturating_sub(footer);
        let taken = wanted.min(room);
        let row = row_bytes(anchor.image.width());
        let copied = (from as usize)
            .checked_mul(row)
            .zip((from.saturating_add(taken) as usize).checked_mul(row))
            .and_then(|(start, end)| frame.image.bgra().get(start..end));
        let Some(copied) = copied else {
            return Added::NoMemory;
        };
        let length = (rows as usize).saturating_mul(row);
        let needed = length
            .saturating_add(copied.len())
            .saturating_add((footer as usize).saturating_mul(row));
        if reserve(
            &mut self.bgra,
            needed,
            (most_rows as usize).saturating_mul(row),
        )
        .is_none()
        {
            return Added::NoMemory;
        }
        let before = self.rows;
        self.unchanged = self.unchanged.min(rows);
        self.bgra.truncate(length);
        self.bgra.extend_from_slice(copied);
        self.rows = rows.saturating_add(taken);
        self.edge = bottom;
        self.tail = self.tail.saturating_sub(shift).max(top);
        if taken < wanted {
            Added::Full
        } else {
            Added::Grew(self.rows.saturating_sub(before))
        }
    }

    pub(super) fn finish(mut self, last: &Image) -> Option<Image> {
        let height = self.height(last.height());
        let start = (self.edge as usize).checked_mul(row_bytes(last.width()))?;
        let tail = last.bgra().get(start..)?;
        self.bgra.try_reserve_exact(tail.len()).ok()?;
        self.bgra.extend_from_slice(tail);
        Image::from_bgra(last.width(), height, self.bgra).ok()
    }
}

// A changed footer row, such as a caret's, keeps the footer out until it moves with the page.
fn kept((anchor, frame): (&Frame, &Frame), edge: u32, found: u32, shift: u32) -> u32 {
    let moved = (edge..found).all(|index| {
        let before = anchor.rows.get(index as usize);
        let after = index
            .checked_sub(shift)
            .and_then(|place| frame.rows.get(place as usize));
        // Whole rows, as a footer that stays may look like page rows to a looser match.
        before
            .zip(after)
            .is_some_and(|(before, after)| before.whole == after.whole)
    });
    if moved { found } else { edge }
}

// The seam goes up past rows changed in place, as a video's, to rows both frames show alike.
fn seam((before, after): (&[Row], &[Row]), shift: u32, places: RangeInclusive<u32>) -> Option<u32> {
    places.rev().find(|seam| {
        (seam.saturating_sub(SEAM)..seam.saturating_add(SEAM)).all(|index| {
            let one = before.get(index as usize);
            let two = index
                .checked_sub(shift)
                .and_then(|place| after.get(place as usize));
            one.zip(two)
                .is_some_and(|(one, two)| one.whole == two.whole)
        })
    })
}

// Doubling keeps a long capture from copying its rows at every step, up to the most it may hold.
fn reserve(bgra: &mut Vec<u8>, needed: usize, most: usize) -> Option<()> {
    if needed <= bgra.capacity() {
        return Some(());
    }
    let wanted = bgra.capacity().saturating_mul(2).min(most).max(needed);
    bgra.try_reserve_exact(wanted.saturating_sub(bgra.len()))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scroll::tests::{WIDTH, image, noise, rows};

    fn frame(page: &[u8], from: u32) -> Frame {
        Frame::read(image(rows(page, from, 100)), (0, WIDTH as usize)).unwrap()
    }

    #[test]
    fn the_seam_sits_just_above_the_edge_where_the_rows_agree() {
        let page = noise(130, 3);
        let (anchor, moved) = (frame(&page, 0), frame(&page, 30));
        let found = seam((&anchor.rows, &moved.rows), 30, 32..=98);
        assert_eq!(found, Some(98));
    }

    #[test]
    fn a_shift_two_rows_off_finds_no_seam() {
        let page = noise(130, 5);
        let (anchor, moved) = (frame(&page, 0), frame(&page, 30));
        assert_eq!(seam((&anchor.rows, &moved.rows), 32, 34..=98), None);
        assert_eq!(seam((&anchor.rows, &moved.rows), 28, 30..=98), None);
    }

    #[test]
    fn the_seam_goes_up_past_rows_changed_in_place() {
        let page = noise(130, 7);
        let mut playing = rows(&page, 30, 100);
        let row = (WIDTH * 4) as usize;
        playing[60 * row..70 * row].copy_from_slice(&noise(10, 11));
        let anchor = frame(&page, 0);
        let moved = Frame::read(image(playing), (0, WIDTH as usize)).unwrap();
        assert_eq!(seam((&anchor.rows, &moved.rows), 30, 32..=98), Some(88));
    }

    #[test]
    fn a_frame_two_rows_off_at_the_seam_adds_nothing() {
        let page = noise(130, 13);
        let (anchor, moved) = (frame(&page, 0), frame(&page, 30));
        let mut joined = Joined::start(&anchor, 100).unwrap();
        let added = joined.add((&anchor, &moved), 32, (0, 100), u32::MAX);
        assert!(matches!(added, Added::NoSeam));
        assert_eq!(joined.finish(&anchor.image).unwrap(), anchor.image);
    }

    #[test]
    fn growing_doubles_but_never_past_the_most_allowed() {
        let mut bytes = Vec::with_capacity(10);
        bytes.extend_from_slice(&[0; 10]);
        reserve(&mut bytes, 15, 1000).unwrap();
        assert_eq!(bytes.capacity(), 20);
        reserve(&mut bytes, 510, 100).unwrap();
        assert!(bytes.capacity() >= 510);
        let mut capped = Vec::with_capacity(90);
        capped.extend_from_slice(&[0_u8; 90]);
        reserve(&mut capped, 95, 96).unwrap();
        assert_eq!(capped.capacity(), 96);
    }

    #[test]
    fn a_frame_too_large_for_memory_is_refused() {
        let mut bytes: Vec<u8> = Vec::new();
        assert!(reserve(&mut bytes, usize::MAX, usize::MAX).is_none());
    }
}
