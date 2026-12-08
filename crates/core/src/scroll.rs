//! A scrolling capture: frames of an area taken while the user scrolls what it shows, each placed
//! by following the page from frame to frame and joined into one tall image where it overlaps,
//! and that image shrunk for its preview or cut out for its lens.

mod joined;
pub mod preview;
mod rows;
mod shifts;

use std::ops::Range;
use std::time::Duration;

use thiserror::Error;

use crate::geometry::Rect;
use crate::image::Image;
use joined::{Added, Joined};
use preview::Overview;
use rows::{Frame, Row, changed_rows, columns, row_bytes};
use shifts::{Expect, Located, locate};

pub const MOST_ROWS: u32 = 65_500;
// Ticks bunch up behind a slow one, so a gap is never taken as shorter than this.
const SHORTEST_GAP: f64 = 8.0;
// Longer than this with no frame and no tick that saw the screen still, the page is not guessed.
const HORIZON: f64 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fit {
    pub shift: i32,
    pub agreeing: u32,
    pub rows: u32,
}

impl Fit {
    pub fn share(&self) -> f64 {
        f64::from(self.agreeing) / f64::from(self.rows.max(1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Grew {
        rows: u32,
        fit: Fit,
    },
    Still,
    Back {
        shift: u32,
    },
    Unsure {
        best: Fit,
        second: Fit,
    },
    Lost {
        best: Option<Fit>,
        changed: u32,
        moving: (u32, u32),
    },
    NoSeam {
        fit: Fit,
    },
    Full,
    Unfit,
    NoMemory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ScrollStop {
    #[error("the image reached its longest")]
    Longest,
    #[error("there was no memory left for it")]
    Memory,
    #[error("the display changed or was locked")]
    Display,
}

impl ScrollStop {
    pub fn locale_id(&self) -> &'static str {
        match self {
            Self::Longest => "scrolling-stopped-longest",
            Self::Memory => "scrolling-stopped-memory",
            Self::Display => "scrolling-stopped-display",
        }
    }
}

struct Seen {
    rows: Vec<Row>,
    place: i32,
}

struct Motion {
    at: Duration,
    pace: (f64, f64),
    following: bool,
    still: Option<Duration>,
}

pub struct Stitch {
    width: u32,
    height: u32,
    columns: (usize, usize),
    anchor: Frame,
    seen: Option<Seen>,
    motion: Motion,
    joined: Option<Joined>,
    overview: Option<Overview>,
    most_rows: u32,
    full: bool,
    missing: bool,
    page: Range<usize>,
}

impl Stitch {
    pub fn new(first: Image, at: Duration, most_pixels: u64) -> Option<Self> {
        let width = first.width();
        let height = first.height();
        let columns = columns(width);
        let fitting = most_pixels / u64::from(width);
        let most_rows = u32::try_from(fitting.min(u64::from(MOST_ROWS)))
            .unwrap_or(MOST_ROWS)
            .max(height);
        Some(Self {
            width,
            height,
            columns,
            anchor: Frame::read(first, columns)?,
            seen: None,
            motion: Motion {
                at,
                pace: (0.0, 0.0),
                following: true,
                still: None,
            },
            joined: None,
            overview: None,
            most_rows,
            full: false,
            missing: false,
            page: 0..height as usize,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.joined
            .as_ref()
            .map_or(self.height, |joined| joined.height(self.height))
    }

    pub fn push(&mut self, image: Image, at: Duration) -> Step {
        let step = self.compare(image, at);
        match step {
            Step::Unsure { .. } | Step::Lost { .. } | Step::NoSeam { .. } => self.missing = true,
            Step::Grew { .. } | Step::Back { .. } | Step::Still => self.missing = false,
            Step::Full | Step::Unfit | Step::NoMemory => {}
        }
        step
    }

    pub fn rested(&mut self, at: Duration) {
        self.motion.rested(at);
    }

    pub fn finish(self) -> Option<Image> {
        match self.joined {
            Some(joined) => joined.finish(&self.anchor.image),
            None => Some(self.anchor.image),
        }
    }

    pub fn preview(&mut self, room: (u32, u32)) -> Option<Image> {
        let height = self.height();
        let mut overview = match self.overview.take() {
            Some(overview) if overview.room() == room => overview,
            _ => Overview::new(self.width, height, room),
        };
        let rows = self.joined.as_mut().map_or((0, 0), |joined| {
            (joined.rows(), joined.take_rows_unchanged_since())
        });
        let picture = overview
            .follow(|index| self.row(index), rows, height)
            .and_then(|()| overview.picture(|index| self.row(index), height));
        self.overview = Some(overview);
        picture
    }

    pub fn part(&self, part: Rect) -> Option<Image> {
        let start = usize::try_from(part.left).ok()?.checked_mul(4)?;
        let end = start.checked_add(row_bytes(part.width()))?;
        let top = u32::try_from(part.top).ok()?;
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(row_bytes(part.width()).checked_mul(part.height() as usize)?)
            .ok()?;
        for index in top..top.checked_add(part.height())? {
            bgra.extend_from_slice(self.row(index)?.get(start..end)?);
        }
        Image::from_bgra(part.width(), part.height(), bgra).ok()
    }

    fn row(&self, index: u32) -> Option<&[u8]> {
        match &self.joined {
            Some(joined) => joined.row(index, &self.anchor.image),
            None => {
                let row = row_bytes(self.width);
                let start = (index as usize).checked_mul(row)?;
                self.anchor.image.bgra().get(start..start.checked_add(row)?)
            }
        }
    }

    fn compare(&mut self, image: Image, at: Duration) -> Step {
        if self.full {
            return Step::Full;
        }
        if image.width() != self.width || image.height() != self.height {
            return Step::Unfit;
        }
        let from = self.seen.as_ref().map_or(0, |seen| seen.place);
        if image.bgra() == self.anchor.image.bgra() {
            self.motion.placed(from, 0, at);
            self.seen = None;
            return Step::Still;
        }
        let Some(frame) = Frame::read(image, self.columns) else {
            return Step::NoMemory;
        };
        let guess = self.motion.guess(at, self.height);
        // Placed against the newest frame placed, the page stays followed out of the anchor's view.
        let chained = self.seen.as_ref().and_then(|seen| {
            let (moved, _) = locate(&seen.rows, &frame, guess, &self.page, self.missing);
            moved.shift().map(|shift| seen.place.saturating_add(shift))
        });
        let expect = match chained {
            Some(place) => Some(Expect::exact(place)),
            None => guess.map(|guess| guess.after(from)),
        };
        let (located, moving) = locate(&self.anchor.rows, &frame, expect, &self.page, self.missing);
        let shown = (to_u32(moving.0), to_u32(moving.1));
        // A followed page is not moved where only the last joined frame puts it, maybe a card off.
        let confirmed = located
            .shift()
            .is_some_and(|shift| expect.is_some_and(|expect| expect.meets(shift)));
        let followed = chained.filter(|_| !confirmed);
        let place = followed.or(located.shift());
        let step = match (followed, located) {
            (Some(place), _) if place < 0 => Step::Back {
                shift: place.unsigned_abs(),
            },
            (Some(0), _) => Step::Still,
            (_, Located::Unsure { best, second }) => Step::Unsure { best, second },
            (_, Located::Lost { best, changed }) => Step::Lost {
                best,
                changed,
                moving: shown,
            },
            (Some(_), located) => Step::Lost {
                best: located.fit(),
                changed: changed_rows(&self.anchor.rows, &frame.rows, &self.page),
                moving: shown,
            },
            (None, Located::Moved(fit)) => match u32::try_from(fit.shift) {
                Ok(shift) => self.join(&frame, fit, shift, moving),
                Err(_) => Step::Back {
                    shift: fit.shift.unsigned_abs(),
                },
            },
            (None, Located::Stayed) => Step::Still,
        };
        self.follow(step, frame, (from, place), at, moving);
        step
    }

    fn follow(
        &mut self,
        step: Step,
        frame: Frame,
        (from, place): (i32, Option<i32>),
        at: Duration,
        (top, bottom): (usize, usize),
    ) {
        match (step, place) {
            (Step::NoMemory, _) => {}
            (Step::Full, _) => self.anchor = frame,
            (Step::Grew { fit, .. }, _) => {
                self.motion.placed(from, fit.shift, at);
                self.page = top..bottom.min(self.height as usize);
                self.anchor = frame;
                self.seen = None;
            }
            (_, Some(0)) => {
                self.motion.placed(from, 0, at);
                self.seen = None;
            }
            (_, Some(place)) => {
                self.motion.placed(from, place, at);
                self.seen = Some(Seen {
                    rows: frame.rows,
                    place,
                });
            }
            (_, None) => self.motion.following = false,
        }
    }

    fn join(&mut self, frame: &Frame, fit: Fit, shift: u32, (top, bottom): (usize, usize)) -> Step {
        let top = to_u32(top);
        let found = to_u32(bottom).min(self.height);
        let fresh = self.joined.is_none();
        let joined = match self.joined.take() {
            Some(joined) => Some(joined),
            None => Joined::start(&self.anchor, found),
        };
        let Some(mut joined) = joined else {
            return Step::NoMemory;
        };
        let added = joined.add((&self.anchor, frame), shift, (top, found), self.most_rows);
        // Started for a frame then refused, the image would keep that frame's footer as its edge.
        if !fresh || matches!(added, Added::Grew(_) | Added::Full) {
            self.joined = Some(joined);
        }
        match added {
            Added::Grew(rows) => Step::Grew { rows, fit },
            Added::Full => {
                self.full = true;
                Step::Full
            }
            Added::Gap => Step::Lost {
                best: Some(fit),
                changed: changed_rows(&self.anchor.rows, &frame.rows, &self.page),
                moving: (top, found),
            },
            Added::NoSeam => Step::NoSeam { fit },
            Added::NoMemory => Step::NoMemory,
        }
    }
}

impl Motion {
    // After a miss the page's place is unknown, so a fit a card away is no less likely than any.
    fn guess(&self, at: Duration, height: u32) -> Option<Expect> {
        if !self.following {
            return None;
        }
        let elapsed = millis(at.saturating_sub(self.at));
        if elapsed <= HORIZON {
            let moved = |pace: f64| (pace * elapsed).round() as i32;
            let (slow, fast) = (moved(self.pace.0), moved(self.pace.1));
            // A still screen is a page at rest or an app slow to draw it, so both are expected.
            let from = if self.still.is_some() { 0 } else { slow };
            return Some(Expect::guessed(from, fast, height));
        }
        self.still
            .filter(|still| millis(at.saturating_sub(*still)) <= HORIZON)
            .map(|_| Expect::guessed(0, 0, height))
    }

    fn placed(&mut self, from: i32, to: i32, at: Duration) {
        let moved = f64::from(to.saturating_sub(from));
        let pace = |since: Duration| moved / millis(at.saturating_sub(since)).max(SHORTEST_GAP);
        let unsettled = millis(at.saturating_sub(self.at)) <= HORIZON;
        self.pace = match (self.following, self.still) {
            (false, _) => (0.0, 0.0),
            (true, None) => (pace(self.at), pace(self.at)),
            // Moved soon after the screen was seen still, the page rested or was drawn slowly.
            (true, Some(still)) if unsettled => (pace(self.at), pace(still)),
            (true, Some(still)) => (pace(still), pace(still)),
        };
        self.at = at;
        self.following = true;
        self.still = None;
    }

    fn rested(&mut self, at: Duration) {
        if self.following && at > self.at {
            self.still = Some(at);
        }
    }
}

fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn to_u32(rows: usize) -> u32 {
    u32::try_from(rows).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const WIDTH: u32 = 64;
    pub(super) const PLAIN: [u8; 4] = [240, 240, 240, 255];
    const TALL: u32 = 100;
    const SCREEN: u32 = 200;
    const FRAME: Duration = Duration::from_millis(17);

    pub(super) fn noise(rows: u32, seed: u64) -> Vec<u8> {
        let mut state = (seed << 1) | 1;
        let mut bytes = Vec::new();
        for _ in 0..rows * WIDTH {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let [blue, green, red, ..] = state.to_le_bytes();
            bytes.extend_from_slice(&[blue, green, red, 255]);
        }
        bytes
    }

    pub(super) fn sparse(rows: u32, seed: u64) -> Vec<u8> {
        let row = (WIDTH * 4) as usize;
        let text = noise(rows, seed);
        let mut bgra = PLAIN.repeat((rows * WIDTH) as usize);
        for (line, text) in bgra.chunks_exact_mut(row).zip(text.chunks_exact(row)) {
            line[20 * 4..27 * 4].copy_from_slice(&text[20 * 4..27 * 4]);
        }
        bgra
    }

    pub(super) fn rows(page: &[u8], from: u32, count: u32) -> Vec<u8> {
        let row = (WIDTH * 4) as usize;
        page[from as usize * row..(from + count) as usize * row].to_vec()
    }

    pub(super) fn image(bgra: Vec<u8>) -> Image {
        let height = u32::try_from(bgra.len() / (WIDTH as usize * 4)).unwrap();
        Image::from_bgra(WIDTH, height, bgra).unwrap()
    }

    fn window(page: &[u8], offset: u32, tall: u32) -> Image {
        image(rows(page, offset, tall))
    }

    fn at(page: &[u8], offset: u32) -> Image {
        window(page, offset, TALL)
    }

    struct Run {
        stitch: Stitch,
        at: Duration,
    }

    impl Run {
        fn new(first: Image) -> Self {
            Self::holding(first, u64::MAX)
        }

        fn holding(first: Image, most_pixels: u64) -> Self {
            Self {
                stitch: Stitch::new(first, Duration::ZERO, most_pixels).unwrap(),
                at: Duration::ZERO,
            }
        }

        fn push(&mut self, image: Image) -> Step {
            self.at += FRAME;
            self.stitch.push(image, self.at)
        }

        fn rest(&mut self, time: Duration) {
            self.at += time;
            self.stitch.rested(self.at);
        }

        fn miss(&mut self, time: Duration) {
            self.at += time;
        }

        fn height(&self) -> u32 {
            self.stitch.height()
        }

        fn finish(self) -> Image {
            self.stitch.finish().unwrap()
        }
    }

    fn scrolled(page: &[u8], offsets: &[u32], tall: u32) -> (Vec<Step>, Image) {
        let mut run = Run::new(window(page, offsets[0], tall));
        let steps = offsets[1..]
            .iter()
            .map(|offset| run.push(window(page, *offset, tall)))
            .collect();
        (steps, run.finish())
    }

    fn stitched(page: &[u8], offsets: &[u32]) -> (Vec<Step>, Image) {
        scrolled(page, offsets, TALL)
    }

    fn path(moves: &[i32]) -> Vec<u32> {
        let mut offsets = vec![0_u32];
        for step in moves {
            let last = *offsets.last().unwrap();
            offsets.push(last.checked_add_signed(*step).unwrap());
        }
        offsets
    }

    fn cards(count: u64, titled: bool) -> Vec<u8> {
        let body = noise(48, 997);
        let blank = PLAIN.repeat((30 * WIDTH) as usize);
        (0..count)
            .flat_map(|card| {
                let mut rows = noise(12, if titled { 1009 + card } else { 1009 });
                rows.extend_from_slice(&body);
                rows.extend_from_slice(&blank);
                rows
            })
            .collect()
    }

    fn followed(step: &Step) -> bool {
        matches!(step, Step::Grew { .. } | Step::Back { .. } | Step::Still)
    }

    #[test]
    fn frames_scrolled_down_join_into_the_page() {
        let page = noise(400, 7);
        let (steps, joined) = stitched(&page, &[0, 30, 75, 140, 210, 280, 300]);
        assert!(steps.iter().all(|step| matches!(step, Step::Grew { .. })));
        assert_eq!(joined, image(page));
    }

    #[test]
    fn each_step_reports_the_rows_it_added_and_how_far_it_moved() {
        let page = noise(200, 3);
        let mut run = Run::new(at(&page, 0));
        let fit = Fit {
            shift: 40,
            agreeing: 60,
            rows: 60,
        };
        assert_eq!(run.push(at(&page, 40)), Step::Grew { rows: 40, fit });
        assert_eq!(run.height(), 140);
    }

    #[test]
    fn a_header_and_a_footer_that_stay_come_out_once() {
        let header = noise(10, 11);
        let footer = noise(8, 13);
        let content = noise(300, 17);
        let framed = |offset: u32| {
            let mut bgra = header.clone();
            bgra.extend(rows(&content, offset, TALL - 18));
            bgra.extend_from_slice(&footer);
            image(bgra)
        };
        let mut run = Run::new(framed(0));
        for offset in [40, 80, 120, 160, 200, 218] {
            assert!(matches!(run.push(framed(offset)), Step::Grew { .. }));
        }
        let mut expected = header.clone();
        expected.extend_from_slice(&content);
        expected.extend_from_slice(&footer);
        assert_eq!(run.finish(), image(expected));
    }

    fn framed_page(seed: u64) -> impl Fn(u32) -> Image {
        let header = noise(10, seed);
        let footer = noise(8, seed + 2);
        let content = noise(300, seed + 4);
        move |offset| {
            let mut bgra = header.clone();
            bgra.extend(rows(&content, offset, TALL - 18));
            bgra.extend_from_slice(&footer);
            image(bgra)
        }
    }

    fn shrunk(image: Image, room: (u32, u32)) -> Image {
        let mut whole = Stitch::new(image, Duration::ZERO, u64::MAX).unwrap();
        whole.preview(room).unwrap()
    }

    #[test]
    fn the_preview_kept_up_frame_by_frame_is_the_image_as_it_stands_shrunk() {
        let framed = framed_page(211);
        let offsets = [40, 80, 120, 160, 200, 218];
        let room = (WIDTH / 2, 100_000);
        let mut run = Run::new(framed(0));
        let mut previews = vec![run.stitch.preview(room).unwrap()];
        for offset in offsets {
            assert!(matches!(run.push(framed(offset)), Step::Grew { .. }));
            previews.push(run.stitch.preview(room).unwrap());
        }
        for (count, preview) in previews.into_iter().enumerate() {
            let mut prefix = Run::new(framed(0));
            for offset in offsets.iter().take(count) {
                prefix.push(framed(*offset));
            }
            assert_eq!(preview, shrunk(prefix.finish(), room));
        }
    }

    #[test]
    fn a_growing_preview_halves_to_stay_no_coarser_than_shown_and_within_twice_its_room() {
        let page = noise(2000, 229);
        let room = (16, 40);
        let mut run = Run::new(at(&page, 0));
        for offset in (40..=1900).step_by(40) {
            assert!(matches!(run.push(at(&page, offset)), Step::Grew { .. }));
            let picture = run.stitch.preview(room).unwrap();
            let (wide, tall) = preview::shown((WIDTH, run.height()), room);
            assert!(picture.width() >= wide && picture.height() >= tall);
            assert!(picture.width() <= 2 * room.0 && picture.height() <= 2 * room.1);
        }
    }

    #[test]
    fn the_lens_takes_its_part_from_the_image_as_it_stands_its_footer_too() {
        let framed = framed_page(239);
        let mut run = Run::new(framed(0));
        for offset in [40, 80, 120] {
            assert!(matches!(run.push(framed(offset)), Step::Grew { .. }));
        }
        let height = i32::try_from(run.height()).unwrap();
        let taken = run.stitch.part(Rect::new(10, height - 30, 40, height));
        assert_eq!(run.stitch.part(Rect::new(10, 0, 70, 10)), None);
        assert_eq!(
            run.stitch.part(Rect::new(10, height - 5, 40, height + 5)),
            None
        );
        let row = (WIDTH * 4) as usize;
        let finished = run.finish();
        let start = (finished.height() as usize - 30) * row;
        let expected: Vec<u8> = finished.bgra()[start..]
            .chunks_exact(row)
            .flat_map(|line| line[40..160].to_vec())
            .collect();
        assert_eq!(taken, Some(Image::from_bgra(30, 30, expected).unwrap()));
    }

    #[test]
    fn a_footer_row_that_changes_leaves_the_footer_out_of_the_page() {
        let content = noise(300, 89);
        let footer = noise(4, 97);
        let mut changed = footer.clone();
        changed[3 * (WIDTH * 4) as usize..].copy_from_slice(&noise(1, 101));
        let framed = |offset: u32, footer: &[u8]| {
            let mut bgra = rows(&content, offset, TALL - 4);
            bgra.extend_from_slice(footer);
            image(bgra)
        };
        let mut run = Run::new(framed(0, &footer));
        for (offset, footer) in [(30, &footer), (60, &changed), (90, &changed)] {
            assert!(matches!(
                run.push(framed(offset, footer)),
                Step::Grew { rows: 30, .. }
            ));
        }
        let mut expected = rows(&content, 0, 186);
        expected.extend_from_slice(&changed);
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn a_sparse_footer_row_that_changes_is_not_taken_for_plain_page_rows() {
        let row = (WIDTH * 4) as usize;
        let footer = sparse(4, 131);
        let mut changed = footer.clone();
        changed[3 * row..].copy_from_slice(&sparse(1, 139));
        let mut content = noise(300, 141);
        content[126 * row..130 * row].copy_from_slice(&PLAIN.repeat(4 * WIDTH as usize));
        let framed = |offset: u32, footer: &[u8]| {
            let mut bgra = rows(&content, offset, TALL - 4);
            bgra.extend_from_slice(footer);
            image(bgra)
        };
        let mut run = Run::new(framed(0, &footer));
        for (offset, footer) in [(30, &footer), (60, &changed), (90, &changed)] {
            assert!(matches!(
                run.push(framed(offset, footer)),
                Step::Grew { rows: 30, .. }
            ));
        }
        let mut expected = rows(&content, 0, 186);
        expected.extend_from_slice(&changed);
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn rows_held_back_as_a_footer_that_moved_past_the_top_are_lost_until_scrolled_back() {
        let row = (WIDTH * 4) as usize;
        let page = noise(80, 109);
        let footer = noise(30, 113);
        let below = noise(72, 127);
        let mut first = rows(&page, 0, 70);
        first.extend_from_slice(&footer);
        let mut second = rows(&page, 10, 70);
        second.extend_from_slice(&footer);
        let mut jumped = footer[2 * row..].to_vec();
        jumped.extend_from_slice(&below);
        let mut back = rows(&page, 50, 30);
        back.extend_from_slice(&footer);
        back.extend(rows(&below, 0, 40));
        let mut run = Run::new(image(first));
        assert!(matches!(
            run.push(image(second)),
            Step::Grew { rows: 10, .. }
        ));
        assert!(matches!(
            run.push(image(jumped)),
            Step::Lost {
                best: Some(Fit { shift: 72, .. }),
                ..
            }
        ));
        assert!(matches!(run.push(image(back)), Step::Grew { rows: 70, .. }));
        let mut expected = rows(&page, 0, 80);
        expected.extend_from_slice(&footer);
        expected.extend(rows(&below, 0, 40));
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn a_frame_that_did_not_move_adds_nothing() {
        let page = noise(200, 5);
        let (steps, joined) = stitched(&page, &[0, 0]);
        assert_eq!(steps, [Step::Still]);
        assert_eq!(joined, at(&page, 0));
    }

    #[test]
    fn a_hover_highlight_without_scrolling_is_still() {
        let page = noise(200, 19);
        let mut run = Run::new(at(&page, 0));
        let mut hovered = rows(&page, 0, TALL);
        for row in 40..70 {
            let start = (row * WIDTH as usize + 20) * 4;
            hovered[start..start + 12].fill(200);
        }
        assert_eq!(run.push(image(hovered)), Step::Still);
        assert_eq!(run.height(), TALL);
    }

    #[test]
    fn a_caret_in_rows_already_joined_does_not_stop_the_match() {
        let page = noise(300, 23);
        let mut run = Run::new(at(&page, 0));
        let mut moved = rows(&page, 50, TALL);
        for row in 10..30 {
            let start = (row * WIDTH as usize + 30) * 4;
            moved[start..start + 4].fill(0);
        }
        let fit = Fit {
            shift: 50,
            agreeing: 50,
            rows: 50,
        };
        assert_eq!(run.push(image(moved)), Step::Grew { rows: 50, fit });
        assert_eq!(run.finish(), image(rows(&page, 0, 150)));
    }

    #[test]
    fn a_video_playing_in_place_is_still() {
        let page = noise(200, 59);
        let mut run = Run::new(at(&page, 0));
        let row = (WIDTH * 4) as usize;
        let mut playing = rows(&page, 0, TALL);
        playing[20 * row..70 * row].copy_from_slice(&noise(50, 61));
        assert_eq!(run.push(image(playing)), Step::Still);
        assert_eq!(run.height(), TALL);
    }

    #[test]
    fn a_video_in_the_rows_already_joined_does_not_stop_the_scroll() {
        let page = noise(300, 67);
        let mut run = Run::new(at(&page, 0));
        assert!(matches!(
            run.push(at(&page, 20)),
            Step::Grew { rows: 20, .. }
        ));
        let row = (WIDTH * 4) as usize;
        let mut moved = rows(&page, 40, TALL);
        moved[10 * row..40 * row].copy_from_slice(&noise(30, 71));
        let fit = Fit {
            shift: 20,
            agreeing: 50,
            rows: 80,
        };
        assert_eq!(run.push(image(moved)), Step::Grew { rows: 20, fit });
        assert_eq!(run.finish(), image(rows(&page, 0, 140)));
    }

    #[test]
    fn a_video_at_the_seam_is_taken_whole_from_the_newer_frame() {
        let page = noise(300, 223);
        let mut run = Run::new(at(&page, 0));
        assert!(matches!(
            run.push(at(&page, 20)),
            Step::Grew { rows: 20, .. }
        ));
        let row = (WIDTH * 4) as usize;
        let video = noise(15, 227);
        let mut playing = rows(&page, 40, TALL);
        playing[65 * row..80 * row].copy_from_slice(&video);
        assert!(matches!(
            run.push(image(playing)),
            Step::Grew { rows: 20, .. }
        ));
        let mut expected = rows(&page, 0, 105);
        expected.extend_from_slice(&video);
        expected.extend(rows(&page, 120, 20));
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn a_picture_moving_inside_a_still_page_does_not_scroll_it() {
        let page = noise(200, 73);
        let mut run = Run::new(at(&page, 0));
        let row = (WIDTH * 4) as usize;
        let mut panned = rows(&page, 0, TALL);
        panned[30 * row..60 * row].copy_from_slice(&rows(&page, 35, 30));
        assert_eq!(run.push(image(panned)), Step::Still);
        assert_eq!(run.height(), TALL);
    }

    #[test]
    fn rows_alike_a_pixel_apart_neither_move_a_still_frame_nor_stop_a_scroll() {
        let row = (WIDTH * 4) as usize;
        let page: Vec<u8> = noise(200, 79)
            .chunks(row)
            .flat_map(|line| line.repeat(2))
            .collect();
        let mut run = Run::new(at(&page, 0));
        let mut touched = rows(&page, 0, TALL);
        touched[2 * row..3 * row].fill(9);
        touched[97 * row..98 * row].fill(9);
        assert_eq!(run.push(image(touched)), Step::Still);
        assert!(matches!(
            run.push(at(&page, 10)),
            Step::Grew { rows: 10, .. }
        ));
        assert_eq!(run.finish(), image(rows(&page, 0, 110)));
    }

    #[test]
    fn rows_repeated_in_runs_do_not_make_a_near_shift_a_rival() {
        let mut border = [30, 30, 30, 255].repeat(WIDTH as usize);
        border[20 * 4..21 * 4].fill(200);
        border[40 * 4..41 * 4].fill(200);
        let page: Vec<u8> = (0..20_u64)
            .flat_map(|unit| {
                let mut block = noise(10, 83 + unit);
                block.extend(border.repeat(10));
                block
            })
            .collect();
        let (steps, joined) = stitched(&page, &[0, 12]);
        assert!(matches!(steps[0], Step::Grew { rows: 12, .. }));
        assert_eq!(joined, image(rows(&page, 0, 112)));
    }

    #[test]
    fn scrolling_back_up_is_skipped_and_joining_goes_on_below() {
        let page = noise(300, 29);
        let (steps, joined) = stitched(&page, &[0, 50, 20, 90]);
        assert!(matches!(steps[0], Step::Grew { rows: 50, .. }));
        assert_eq!(steps[1], Step::Back { shift: 30 });
        assert!(matches!(steps[2], Step::Grew { rows: 40, .. }));
        assert_eq!(joined, image(rows(&page, 0, 190)));
    }

    #[test]
    fn a_page_followed_above_the_last_frame_joined_is_back_not_lost() {
        let page = noise(600, 229);
        let mut moves = vec![30; 10];
        moves.extend([-30; 8]);
        moves.extend([30; 12]);
        let (steps, joined) = stitched(&page, &path(&moves));
        assert!(steps.iter().all(followed));
        assert!(steps.contains(&Step::Back { shift: 240 }));
        assert_eq!(joined, image(rows(&page, 0, 420 + TALL)));
    }

    #[test]
    fn a_jump_past_the_last_frame_is_lost_until_the_user_scrolls_back_to_it() {
        let page = noise(400, 31);
        let (steps, joined) = stitched(&page, &[0, 50, 200, 90]);
        let lost = Step::Lost {
            best: None,
            changed: TALL,
            moving: (0, TALL),
        };
        assert_eq!(steps[1], lost);
        assert!(matches!(steps[2], Step::Grew { rows: 40, .. }));
        assert_eq!(joined, image(rows(&page, 0, 190)));
    }

    #[test]
    fn a_header_back_over_content_far_away_stays_lost_until_the_page_joins_again() {
        let header = noise(30, 163);
        let page = noise(400, 167);
        let framed = |offset: u32| {
            let mut bgra = header.clone();
            bgra.extend(rows(&page, offset, TALL - 30));
            bgra
        };
        let mut run = Run::new(image(framed(0)));
        assert!(matches!(
            run.push(image(framed(30))),
            Step::Grew { rows: 30, .. }
        ));
        assert!(matches!(
            run.push(at(&page, 250)),
            Step::Lost { changed: 70, .. }
        ));
        let back = Step::Lost {
            best: None,
            changed: 70,
            moving: (30, TALL),
        };
        assert_eq!(run.push(image(framed(250))), back);
        assert!(matches!(
            run.push(image(framed(60))),
            Step::Grew { rows: 30, .. }
        ));
        let row = (WIDTH * 4) as usize;
        let mut playing = framed(60);
        playing[40 * row..60 * row].copy_from_slice(&noise(20, 181));
        assert_eq!(run.push(image(playing)), Step::Still);
        let mut expected = header.clone();
        expected.extend(rows(&page, 0, 130));
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn a_tall_header_seen_while_scrolling_neither_stops_a_long_step_nor_hides_a_jump() {
        let header = noise(30, 199);
        let page = noise(400, 211);
        let framed = |offset: u32| {
            let mut bgra = header.clone();
            bgra.extend(rows(&page, offset, TALL - 30));
            image(bgra)
        };
        let mut run = Run::new(framed(0));
        assert!(matches!(run.push(framed(10)), Step::Grew { rows: 10, .. }));
        assert!(matches!(run.push(framed(55)), Step::Grew { rows: 45, .. }));
        let jumped = Step::Lost {
            best: None,
            changed: 70,
            moving: (30, TALL),
        };
        assert_eq!(run.push(framed(200)), jumped);
        assert!(matches!(run.push(framed(100)), Step::Grew { rows: 45, .. }));
        let mut expected = header.clone();
        expected.extend(rows(&page, 0, 170));
        assert_eq!(run.finish(), image(expected));
    }

    #[test]
    fn short_lines_far_away_are_lost_though_their_blank_bands_agree() {
        let anchor = sparse(TALL, 191);
        let mut run = Run::new(image(anchor.clone()));
        let far = Step::Lost {
            best: None,
            changed: TALL,
            moving: (0, TALL),
        };
        assert_eq!(run.push(image(sparse(TALL, 193))), far);
        assert_eq!(run.push(image(sparse(TALL, 197))), far);
        assert_eq!(run.finish(), image(anchor));
    }

    #[test]
    fn a_frame_back_where_the_page_was_lost_settles_the_miss() {
        let row = (WIDTH * 4) as usize;
        let page = noise(400, 173);
        let mut run = Run::new(at(&page, 0));
        assert!(matches!(run.push(at(&page, 200)), Step::Lost { .. }));
        let mut caret = rows(&page, 0, TALL);
        caret[(40 * WIDTH as usize + 30) * 4..][..4].fill(0);
        assert_eq!(run.push(image(caret)), Step::Still);
        let mut playing = rows(&page, 0, TALL);
        playing[20 * row..60 * row].copy_from_slice(&noise(40, 179));
        assert_eq!(run.push(image(playing)), Step::Still);
    }

    #[test]
    fn rows_repeating_too_often_to_place_add_nothing() {
        let stripe = noise(10, 37);
        let page: Vec<u8> = stripe.repeat(30);
        let (steps, joined) = stitched(&page, &[0, 35]);
        assert!(!matches!(steps[0], Step::Grew { .. }));
        assert_eq!(joined, at(&page, 0));
    }

    #[test]
    fn twins_as_near_where_the_page_was_expected_leave_the_step_unsure() {
        let block = noise(40, 41);
        let page: Vec<u8> = block.repeat(5);
        let (steps, joined) = stitched(&page, &[0, 20]);
        assert!(matches!(steps[0], Step::Unsure { .. }));
        assert_eq!(joined, at(&page, 0));
    }

    #[test]
    fn a_small_step_on_a_repeating_page_is_taken_as_the_least_move() {
        let block = noise(40, 43);
        let page: Vec<u8> = block.repeat(5);
        let (steps, joined) = stitched(&page, &[0, 8]);
        assert!(matches!(steps[0], Step::Grew { rows: 8, .. }));
        assert_eq!(joined, image(rows(&page, 0, 108)));
    }

    #[test]
    fn a_page_that_rested_without_a_frame_is_not_expected_to_go_on_moving() {
        let page: Vec<u8> = noise(40, 233).repeat(5);
        let mut run = Run::new(at(&page, 0));
        assert!(matches!(
            run.push(at(&page, 12)),
            Step::Grew { rows: 12, .. }
        ));
        assert!(matches!(
            run.push(at(&page, 26)),
            Step::Grew { rows: 14, .. }
        ));
        run.rest(Duration::from_millis(283));
        assert!(matches!(
            run.push(at(&page, 27)),
            Step::Grew { rows: 1, .. }
        ));
        assert_eq!(run.finish(), image(rows(&page, 0, 127)));
    }

    const MARKED: [u64; 6] = [269, 270, 271, 272, 273, 274];
    const MARKED_TWICE: [u64; 6] = [269, 270, 270, 271, 272, 273];

    fn blocks_nearly_alike(marks: [u64; 6]) -> Vec<u8> {
        let row = (WIDTH * 4) as usize;
        let block = noise(40, 263);
        let mut page = Vec::new();
        for seed in marks {
            let mut part = block.clone();
            part[20 * row..23 * row].copy_from_slice(&noise(3, seed));
            page.extend(part);
        }
        page
    }

    fn scrolled_to_26(page: &[u8]) -> Run {
        let mut run = Run::new(at(page, 0));
        assert!(matches!(
            run.push(at(page, 12)),
            Step::Grew { rows: 12, .. }
        ));
        assert!(matches!(
            run.push(at(page, 26)),
            Step::Grew { rows: 14, .. }
        ));
        run
    }

    #[test]
    fn frames_missed_while_scrolling_leave_the_page_followed_at_its_speed() {
        for marks in [MARKED, MARKED_TWICE] {
            let page = blocks_nearly_alike(marks);
            let mut run = scrolled_to_26(&page);
            run.miss(Duration::from_millis(34));
            assert!(matches!(
                run.push(at(&page, 67)),
                Step::Grew { rows: 41, .. }
            ));
            assert_eq!(run.finish(), image(rows(&page, 0, 167)));
        }
    }

    #[test]
    fn a_page_drawn_too_slowly_to_tell_from_a_pause_joins_where_its_rows_fit_best() {
        let page = blocks_nearly_alike(MARKED);
        let mut run = scrolled_to_26(&page);
        run.rest(Duration::from_millis(51));
        let fit = Fit {
            shift: 41,
            agreeing: 59,
            rows: 59,
        };
        assert_eq!(run.push(at(&page, 67)), Step::Grew { rows: 41, fit });
        assert_eq!(run.finish(), image(rows(&page, 0, 167)));
    }

    #[test]
    fn a_page_moved_soon_after_a_pause_joins_where_its_rows_fit_best() {
        let page = blocks_nearly_alike(MARKED);
        let mut run = scrolled_to_26(&page);
        run.rest(Duration::from_millis(51));
        assert!(matches!(
            run.push(at(&page, 27)),
            Step::Grew { rows: 1, .. }
        ));
        assert_eq!(run.finish(), image(rows(&page, 0, 127)));
    }

    #[test]
    fn blocks_too_alike_to_tell_a_pause_from_slow_drawing_leave_the_step_unsure() {
        let page = blocks_nearly_alike(MARKED_TWICE);
        let mut run = scrolled_to_26(&page);
        run.rest(Duration::from_millis(51));
        let best = Fit {
            shift: 1,
            agreeing: 96,
            rows: 99,
        };
        let second = Fit {
            shift: 41,
            agreeing: 59,
            rows: 59,
        };
        assert_eq!(run.push(at(&page, 67)), Step::Unsure { best, second });
        assert_eq!(run.finish(), image(rows(&page, 0, 126)));
    }

    #[test]
    fn a_weak_fit_never_resumes_a_lost_capture() {
        let row = (WIDTH * 4) as usize;
        let mut page = noise(400, 257);
        let repeated = page[70 * row..100 * row].to_vec();
        page[300 * row..330 * row].copy_from_slice(&repeated);
        let (steps, joined) = stitched(&page, &[0, 220, 240]);
        assert!(steps.iter().all(|step| !matches!(step, Step::Grew { .. })));
        assert_eq!(joined, at(&page, 0));
    }

    #[test]
    fn a_first_frame_without_a_seam_leaves_the_next_to_join_from_the_whole_anchor() {
        let row = (WIDTH * 4) as usize;
        let page = noise(300, 239);
        let mut run = Run::new(at(&page, 0));
        let mut touched = rows(&page, 20, 68);
        for line in (0..68).step_by(3) {
            touched[line * row + 30 * 4..][..4].fill(0);
        }
        touched.extend(rows(&page, 68, 32));
        assert!(matches!(
            run.push(image(touched)),
            Step::NoSeam {
                fit: Fit { shift: 20, .. }
            }
        ));
        assert!(matches!(
            run.push(at(&page, 70)),
            Step::Grew { rows: 70, .. }
        ));
        assert_eq!(run.finish(), image(rows(&page, 0, 170)));
    }

    #[test]
    fn a_weak_fit_near_where_the_page_rested_beside_sure_ones_far_away_joins_nothing() {
        let frame = noise(180, 103);
        let mut previous = rows(&frame, 135, 45);
        previous.extend(noise(15, 107));
        previous.extend(rows(&frame, 70, 50));
        previous.extend(rows(&frame, 0, 70));
        let mut run = Run::new(image(previous.clone()));
        assert!(matches!(
            run.push(image(frame)),
            Step::Unsure {
                best: Fit { shift: -10, .. },
                second: Fit { shift: 110, .. },
            }
        ));
        assert_eq!(run.finish(), image(previous));
    }

    #[test]
    fn a_video_over_much_of_the_area_does_not_stop_a_scroll_from_rest() {
        let row = (WIDTH * 4) as usize;
        let page = noise(600, 241);
        let offsets = [0, 16, 40, 70, 100, 130, 160, 190, 220, 250, 280];
        let filmed = |offset: u32, frame: u64| {
            let mut shown = rows(&page, offset, SCREEN);
            let playing =
                100_u32.saturating_sub(offset)..200_u32.saturating_sub(offset).min(SCREEN);
            for line in playing {
                let seed = 251 + frame * 1009 + u64::from(line);
                shown[line as usize * row..][..row].copy_from_slice(&noise(1, seed));
            }
            image(shown)
        };
        let mut run = Run::new(filmed(0, 0));
        let steps: Vec<Step> = (1..)
            .zip(&offsets[1..])
            .map(|(frame, offset)| run.push(filmed(*offset, frame)))
            .collect();
        assert!(steps.iter().all(|step| matches!(step, Step::Grew { .. })));
        let joined = run.finish();
        assert_eq!(joined.height(), 280 + SCREEN);
        for line in (0..280 + SCREEN).filter(|line| !(100..200).contains(line)) {
            let at = line as usize * row;
            assert_eq!(
                joined.bgra()[at..at + row],
                page[at..at + row],
                "row {line}"
            );
        }
    }

    #[test]
    fn a_page_of_cards_alike_scrolled_slowly_comes_out_whole() {
        let page = cards(20, true);
        let (steps, joined) = scrolled(&page, &path(&[4; 300]), SCREEN);
        assert!(steps.iter().all(|step| matches!(step, Step::Grew { .. })));
        assert_eq!(joined, window(&page, 0, 1200 + SCREEN));
    }

    #[test]
    fn a_page_of_cards_alike_scrolled_fast_comes_out_whole() {
        let page = cards(20, true);
        let mut moves = vec![4, 8, 14, 22, 32, 44, 56, 66];
        moves.extend([72; 10]);
        moves.extend([60, 44, 28, 14, 6, 2]);
        let (steps, joined) = scrolled(&page, &path(&moves), SCREEN);
        assert!(steps.iter().all(|step| matches!(step, Step::Grew { .. })));
        assert_eq!(joined, window(&page, 0, 1120 + SCREEN));
    }

    #[test]
    fn a_page_of_cards_alike_run_past_by_a_free_wheel_comes_out_whole_once_scrolled_back() {
        let page = cards(20, true);
        let mut moves = vec![6, 14, 28, 50, 80, 120, 170, 230, 300, 300];
        moves.extend([-100; 8]);
        moves.extend([10; 50]);
        let (steps, joined) = scrolled(&page, &path(&moves), SCREEN);
        assert!(steps.iter().any(|step| !followed(step)));
        assert_eq!(joined, window(&page, 0, 998 + SCREEN));
    }

    #[test]
    fn a_page_of_cards_alike_scrolled_up_and_back_down_comes_out_whole() {
        let page = cards(20, true);
        let mut moves = vec![10; 30];
        moves.extend([-10; 15]);
        moves.extend([10; 60]);
        let (steps, joined) = scrolled(&page, &path(&moves), SCREEN);
        assert!(steps.iter().all(followed));
        assert_eq!(joined, window(&page, 0, 750 + SCREEN));
    }

    #[test]
    fn a_page_of_the_same_card_followed_smoothly_up_and_down_comes_out_whole() {
        let page = cards(20, false);
        let moves = [
            2, 5, 9, 14, 20, 27, 34, 40, 40, 40, 40, 40, 40, 40, 40, 40, 40, 32, 24, 16, 9, 4, 1,
            -2, -6, -12, -20, -28, -34, -34, -34, -34, -34, -24, -14, -6, -2, 3, 8, 15, 24, 32, 38,
            38, 38, 38, 38, 38, 38, 38, 38, 24, 10, 3,
        ];
        let offsets = path(&moves);
        let furthest = *offsets.iter().max().unwrap();
        let (steps, joined) = scrolled(&page, &offsets, SCREEN);
        assert!(steps.iter().all(followed));
        assert_eq!(joined, window(&page, 0, furthest + SCREEN));
    }

    #[test]
    fn a_blank_area_is_still() {
        let blank = PLAIN.repeat((WIDTH * TALL) as usize);
        let mut run = Run::new(image(blank.clone()));
        let mut dotted = blank;
        dotted[400..404].fill(0);
        assert_eq!(run.push(image(dotted)), Step::Still);
    }

    #[test]
    fn the_image_stops_growing_at_its_most_pixels_and_keeps_what_it_has() {
        let page = noise(300, 43);
        let mut run = Run::holding(at(&page, 0), u64::from(WIDTH) * 150);
        assert!(matches!(run.push(at(&page, 40)), Step::Grew { .. }));
        assert_eq!(run.push(at(&page, 80)), Step::Full);
        assert_eq!(run.push(at(&page, 120)), Step::Full);
        assert_eq!(run.finish(), image(rows(&page, 0, 150)));
    }

    #[test]
    fn a_frame_of_another_size_is_refused() {
        let page = noise(200, 47);
        let mut run = Run::new(at(&page, 0));
        assert_eq!(run.push(image(rows(&page, 10, 50))), Step::Unfit);
    }

    #[test]
    fn a_capture_never_scrolled_is_its_first_frame() {
        let page = noise(100, 53);
        let run = Run::new(at(&page, 0));
        assert_eq!(run.finish(), at(&page, 0));
    }
}
