//! The preview of a scrolling capture: a small copy of the whole image kept up as it grows, where
//! it and the lens beside it sit, and which part of the image the lens shows at full size.

use crate::geometry::{Point, Rect};
use crate::image::Image;

// At most half size, so the preview of a small area is never taken for a second copy of it.
const FEWEST_PER_PIXEL: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
    InsideRight,
    InsideLeft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub side: Side,
    pub most: (u32, u32),
    edge: i32,
    top: i32,
    work: Rect,
    gap: i32,
}

pub(super) struct Overview {
    width: u32,
    room: (u32, u32),
    factor: u32,
    bgra: Vec<u8>,
    made: u32,
}

impl Overview {
    pub(super) fn new(width: u32, height: u32, room: (u32, u32)) -> Self {
        Self {
            width,
            room,
            factor: factor(width, height, room),
            bgra: Vec::new(),
            made: 0,
        }
    }

    pub(super) fn room(&self) -> (u32, u32) {
        self.room
    }

    // Rows from `unchanged` down may have been replaced at a seam since, so they are made again.
    pub(super) fn follow<'a>(
        &mut self,
        row: impl Fn(u32) -> Option<&'a [u8]>,
        (rows, unchanged): (u32, u32),
        height: u32,
    ) -> Option<()> {
        let kept = unchanged.min(self.made) / self.factor;
        self.bgra
            .truncate(self.row_bytes().saturating_mul(kept as usize));
        self.made = kept.saturating_mul(self.factor);
        while self.factor.saturating_mul(2) <= factor(self.width, height, self.room) {
            self.halve()?;
        }
        let end = rows / self.factor * self.factor;
        let blocks = (end.saturating_sub(self.made) / self.factor) as usize;
        self.bgra
            .try_reserve(self.row_bytes().saturating_mul(blocks))
            .ok()?;
        while self.made < end {
            let block = gather(&row, self.made, self.factor)?;
            shrink(&block, (self.width, self.factor), |_| 1, &mut self.bgra);
            self.made = self.made.saturating_add(self.factor);
        }
        Some(())
    }

    pub(super) fn picture<'a>(
        &self,
        row: impl Fn(u32) -> Option<&'a [u8]>,
        height: u32,
    ) -> Option<Image> {
        let columns = self.width.div_ceil(self.factor);
        let rows = (self.made / self.factor)
            .saturating_add(height.saturating_sub(self.made).div_ceil(self.factor));
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(
            (columns as usize)
                .saturating_mul(rows as usize)
                .saturating_mul(4),
        )
        .ok()?;
        bgra.extend_from_slice(&self.bgra);
        let mut start = self.made;
        while start < height {
            let count = self.factor.min(height - start);
            let block = gather(&row, start, count)?;
            shrink(&block, (self.width, self.factor), |_| 1, &mut bgra);
            start = start.saturating_add(count);
        }
        Image::from_bgra(columns, rows, bgra).ok()
    }

    fn row_bytes(&self) -> usize {
        (self.width.div_ceil(self.factor) as usize).saturating_mul(4)
    }

    fn halve(&mut self) -> Option<()> {
        let row = self.row_bytes();
        let columns = self.width.div_ceil(self.factor);
        let pairs = (self.made / self.factor / 2) as usize;
        let mut halved = Vec::new();
        halved
            .try_reserve_exact(
                pairs
                    .saturating_mul(columns.div_ceil(2) as usize)
                    .saturating_mul(4),
            )
            .ok()?;
        // The last column may stand for fewer of the image's columns than the others.
        let (width, factor) = (self.width, self.factor);
        let stands_for = |column: usize| {
            let first = u32::try_from(column)
                .unwrap_or(u32::MAX)
                .saturating_mul(factor);
            u64::from(factor.min(width.saturating_sub(first)))
        };
        for pair in self.bgra.chunks_exact(row.saturating_mul(2)) {
            let (upper, lower) = pair.split_at(row);
            shrink(&[upper, lower], (columns, 2), stands_for, &mut halved);
        }
        self.bgra = halved;
        self.factor = self.factor.saturating_mul(2);
        self.made = u32::try_from(pairs)
            .unwrap_or(0)
            .saturating_mul(self.factor);
        Some(())
    }
}

pub fn shown((width, height): (u32, u32), (wide, tall): (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(wide) / f64::from(width.max(1)))
        .min(f64::from(tall) / f64::from(height.max(1)))
        .min(1.0 / f64::from(FEWEST_PER_PIXEL));
    let side =
        |length: u32, most: u32| ((f64::from(length) * scale).round() as u32).clamp(1, most.max(1));
    (side(width, wide), side(height, tall))
}

// Inside the area a scroll bar as wide as the system's stays uncovered, so it can still be dragged.
pub fn place(
    (area, work): (Rect, Rect),
    bar: Option<Rect>,
    widest: u32,
    (gap, scroll_bar): (i32, i32),
    right_to_left: bool,
) -> Place {
    let side = side(area, work, widest, gap, right_to_left);
    let inset = gap.saturating_add(scroll_bar);
    let wide = to_i32(widest);
    let edge = match side {
        Side::Right => area.right.saturating_add(gap),
        Side::Left => area.left.saturating_sub(gap),
        Side::InsideRight => area.right.saturating_sub(inset),
        Side::InsideLeft => area.left.saturating_add(inset),
    };
    let column = match side {
        Side::Right | Side::InsideLeft => (edge, edge.saturating_add(wide)),
        Side::Left | Side::InsideRight => (edge.saturating_sub(wide), edge),
    };
    let margin = match side {
        Side::Right | Side::Left => 0,
        Side::InsideRight | Side::InsideLeft => gap,
    };
    let top = area.top.saturating_add(margin).max(work.top);
    let bottom = area.bottom.saturating_sub(margin).min(work.bottom);
    let bottom = bar
        .filter(|bar| {
            bar.left < column.1 && bar.right > column.0 && bar.top < bottom && bar.bottom > top
        })
        .map_or(bottom, |bar| bottom.min(bar.top.saturating_sub(gap)));
    Place {
        side,
        most: (
            widest,
            u32::try_from(bottom.saturating_sub(top)).unwrap_or(0),
        ),
        edge,
        top,
        work,
        gap,
    }
}

impl Place {
    pub fn panel(&self, (width, height): (u32, u32)) -> Rect {
        let (width, height) = (to_i32(width), to_i32(height));
        let left = match self.side {
            Side::Right | Side::InsideLeft => self.edge,
            Side::Left | Side::InsideRight => self.edge.saturating_sub(width),
        };
        let left = left
            .min(self.work.right.saturating_sub(width))
            .max(self.work.left);
        let top = self
            .top
            .min(self.work.bottom.saturating_sub(height))
            .max(self.work.top);
        Rect::new(
            left,
            top,
            left.saturating_add(width),
            top.saturating_add(height),
        )
    }

    pub fn lens(&self, panel: Rect, (width, height): (u32, u32), pointer: i32) -> Option<Rect> {
        let (work, gap) = (self.work, self.gap);
        let toward_left = matches!(self.side, Side::Right | Side::InsideRight);
        let room = if toward_left {
            panel.left.saturating_sub(gap).saturating_sub(work.left)
        } else {
            work.right.saturating_sub(gap).saturating_sub(panel.right)
        };
        let width = to_i32(width).min(room);
        let height = to_i32(height).min(to_i32(work.height()));
        if width <= 0 || height <= 0 {
            return None;
        }
        let left = if toward_left {
            panel.left.saturating_sub(gap).saturating_sub(width)
        } else {
            panel.right.saturating_add(gap)
        };
        let top = pointer
            .saturating_sub(height / 2)
            .min(work.bottom.saturating_sub(height))
            .max(work.top);
        Some(Rect::new(
            left,
            top,
            left.saturating_add(width),
            top.saturating_add(height),
        ))
    }
}

// First where lines of text end, so the preview is not where reading starts.
fn side(area: Rect, work: Rect, wide: u32, gap: i32, right_to_left: bool) -> Side {
    let wide = to_i32(wide);
    let fits = |side: &Side| match side {
        Side::Right => area.right.saturating_add(gap).saturating_add(wide) <= work.right,
        Side::Left => area.left.saturating_sub(gap).saturating_sub(wide) >= work.left,
        Side::InsideRight | Side::InsideLeft => true,
    };
    let order = if right_to_left {
        [Side::Left, Side::Right, Side::InsideLeft]
    } else {
        [Side::Right, Side::Left, Side::InsideRight]
    };
    order.into_iter().find(fits).unwrap_or(Side::InsideRight)
}

pub fn under(pointer: Point, shown: (u32, u32), image: (u32, u32), lens: (u32, u32)) -> Rect {
    let axis = |at: i32, shown: u32, whole: u32, size: u32| {
        let size = size.min(whole);
        let centre = (f64::from(at) + 0.5) * f64::from(whole) / f64::from(shown.max(1));
        let start = (centre - f64::from(size) / 2.0)
            .round()
            .min(f64::from(whole - size))
            .max(0.0) as i32;
        (start, start.saturating_add(to_i32(size)))
    };
    let (left, right) = axis(pointer.x, shown.0, image.0, lens.0);
    let (top, bottom) = axis(pointer.y, shown.1, image.1, lens.1);
    Rect::new(left, top, right, bottom)
}

// Rounded down, so the copy never has fewer pixels than the preview shows.
fn factor(width: u32, height: u32, (wide, tall): (u32, u32)) -> u32 {
    (width / wide.max(1))
        .max(height / tall.max(1))
        .max(FEWEST_PER_PIXEL)
}

fn gather<'a>(
    row: &impl Fn(u32) -> Option<&'a [u8]>,
    start: u32,
    count: u32,
) -> Option<Vec<&'a [u8]>> {
    (start..start.saturating_add(count)).map(row).collect()
}

fn shrink(
    rows: &[&[u8]],
    (width, factor): (u32, u32),
    weight: impl Fn(usize) -> u64,
    out: &mut Vec<u8>,
) {
    let step = factor as usize;
    let mut sums = vec![(0_u64, [0_u64; 4]); width.div_ceil(factor) as usize];
    for row in rows {
        let parts = row.chunks(step.saturating_mul(4)).enumerate();
        for ((count, total), (index, part)) in sums.iter_mut().zip(parts) {
            for (offset, pixel) in part.as_chunks::<4>().0.iter().enumerate() {
                let weight = weight(index.saturating_mul(step).saturating_add(offset));
                *count += weight;
                for (sum, value) in total.iter_mut().zip(pixel) {
                    *sum += u64::from(*value) * weight;
                }
            }
        }
    }
    for (count, total) in sums {
        let count = count.max(1);
        out.extend(total.map(|sum| ((sum + count / 2) / count) as u8));
    }
}

fn to_i32(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect::new(0, 0, 1920, 1040);

    fn pixel(value: u8) -> [u8; 4] {
        [value, value, value, 255]
    }

    #[test]
    fn a_shrunk_pixel_is_the_mean_of_the_pixels_it_stands_for_a_partial_block_too() {
        let upper = [pixel(0), pixel(100), pixel(10), pixel(20), pixel(7)].concat();
        let lower = [pixel(50), pixel(50), pixel(30), pixel(40), pixel(9)].concat();
        let mut out = Vec::new();
        shrink(&[&upper, &lower], (5, 2), |_| 1, &mut out);
        assert_eq!(out, [pixel(50), pixel(25), pixel(8)].concat());
    }

    #[test]
    fn the_whole_image_is_shown_as_large_as_the_room_allows_and_never_above_half_size() {
        assert_eq!(shown((1920, 1000), (200, 1000)), (200, 104));
        assert_eq!(shown((1920, 20_000), (200, 1000)), (96, 1000));
        assert_eq!(shown((300, 200), (200, 1000)), (150, 100));
        assert_eq!(shown((1920, 65_500), (200, 1000)), (29, 1000));
        assert_eq!(shown((1, 1), (200, 1000)), (1, 1));
    }

    #[test]
    fn the_copy_is_never_coarser_than_the_preview_shows_it_nor_twice_as_fine() {
        for height in [100, 999, 1000, 4000, 20_000, 65_500] {
            let factor = factor(1920, height, (200, 1000));
            let (wide, tall) = shown((1920, height), (200, 1000));
            assert!(1920_u32.div_ceil(factor) >= wide);
            assert!(height.div_ceil(factor) >= tall);
            assert!(1920 / factor < wide * 2 + 2 || height / factor < tall * 2 + 2);
        }
    }

    #[test]
    fn the_preview_goes_beside_the_area_where_there_is_room_and_inside_it_where_there_is_none() {
        let middle = Rect::new(600, 100, 1200, 900);
        assert_eq!(side(middle, WORK, 200, 8, false), Side::Right);
        assert_eq!(side(middle, WORK, 200, 8, true), Side::Left);
        let at_right = Rect::new(900, 100, 1800, 900);
        assert_eq!(side(at_right, WORK, 200, 8, false), Side::Left);
        let at_left = Rect::new(100, 100, 1000, 900);
        assert_eq!(side(at_left, WORK, 200, 8, true), Side::Right);
        let wide = Rect::new(0, 0, 1920, 1040);
        assert_eq!(side(wide, WORK, 200, 8, false), Side::InsideRight);
        assert_eq!(side(wide, WORK, 200, 8, true), Side::InsideLeft);
    }

    fn placed(area: Rect, bar: Option<Rect>, right_to_left: bool) -> Place {
        place((area, WORK), bar, 100, (8, 17), right_to_left)
    }

    #[test]
    fn the_preview_starts_level_with_the_area_and_stays_on_the_work_area() {
        let area = Rect::new(600, 100, 1200, 900);
        let right = placed(area, None, false);
        assert_eq!(right.side, Side::Right);
        assert_eq!(right.most, (100, 800));
        assert_eq!(right.panel((100, 400)), Rect::new(1208, 100, 1308, 500));
        let left = placed(area, None, true);
        assert_eq!(left.panel((60, 400)), Rect::new(532, 100, 592, 500));
    }

    #[test]
    fn inside_the_area_the_preview_keeps_clear_of_the_pages_scroll_bar() {
        let wide = Rect::new(0, -20, 1920, 1040);
        let right = placed(wide, None, false);
        assert_eq!(right.side, Side::InsideRight);
        assert_eq!(right.most, (100, 1032));
        assert_eq!(right.panel((100, 400)), Rect::new(1795, 0, 1895, 400));
        let left = placed(wide, None, true);
        assert_eq!(left.side, Side::InsideLeft);
        assert_eq!(left.panel((100, 400)), Rect::new(25, 0, 125, 400));
    }

    #[test]
    fn a_bar_reaching_into_the_previews_column_ends_the_preview_above_it() {
        let area = Rect::new(1400, 0, 1700, 1040);
        let bar = Rect::new(1300, 980, 1800, 1030);
        let beside = placed(area, Some(bar), false);
        assert_eq!(beside.side, Side::Right);
        assert_eq!(beside.most, (100, 972));
        let elsewhere = placed(area, Some(Rect::new(1450, 980, 1650, 1030)), false);
        assert_eq!(elsewhere.most, (100, 1040));
    }

    #[test]
    fn the_lens_sits_on_the_areas_side_level_with_the_pointer_and_narrows_to_the_room() {
        let right = placed(Rect::new(600, 100, 1200, 900), None, false);
        let panel = right.panel((100, 400));
        assert_eq!(
            right.lens(panel, (480, 320), 300),
            Some(Rect::new(720, 140, 1200, 460))
        );
        assert_eq!(
            right.lens(panel, (480, 320), 1000),
            Some(Rect::new(720, 720, 1200, 1040))
        );
        let inside = placed(Rect::new(0, 0, 1920, 1040), None, true);
        let panel = inside.panel((100, 400));
        assert_eq!(
            inside.lens(panel, (480, 320), 300),
            Some(Rect::new(133, 140, 613, 460))
        );
        let narrow = placed(Rect::new(10, 100, 150, 900), None, false);
        let panel = narrow.panel((100, 400));
        assert_eq!(
            narrow.lens(panel, (480, 320), 300),
            Some(Rect::new(0, 140, 150, 460))
        );
        let edge = placed(Rect::new(-8, 100, 0, 900), None, false);
        assert_eq!(edge.lens(edge.panel((100, 400)), (480, 320), 300), None);
    }

    #[test]
    fn the_lens_shows_the_part_under_the_pointer_kept_inside_the_image() {
        let image = (1920, 20_000);
        let shown = (96, 1000);
        assert_eq!(
            under(Point::new(48, 500), shown, image, (480, 320)),
            Rect::new(730, 9850, 1210, 10_170)
        );
        assert_eq!(
            under(Point::new(0, 0), shown, image, (480, 320)),
            Rect::new(0, 0, 480, 320)
        );
        assert_eq!(
            under(Point::new(200, 2000), shown, image, (480, 320)),
            Rect::new(1440, 19_680, 1920, 20_000)
        );
        assert_eq!(
            under(Point::new(10, 10), (50, 50), (100, 100), (480, 320)),
            Rect::new(0, 0, 100, 100)
        );
    }

    #[test]
    fn halving_keeps_each_pixel_the_mean_of_what_it_stands_for() {
        let width = 8;
        let rows: Vec<Vec<u8>> = (0..16_u8)
            .map(|row| {
                (0..width)
                    .flat_map(|column| pixel(row * 8 + column))
                    .collect()
            })
            .collect();
        let row = |index: u32| rows.get(index as usize).map(Vec::as_slice);
        let mut overview = Overview::new(8, 16, (4, 8));
        assert_eq!(overview.factor, 2);
        overview.follow(row, (16, 0), 16).unwrap();
        let fine = overview.picture(row, 16).unwrap();
        assert_eq!((fine.width(), fine.height()), (4, 8));
        overview.room = (2, 4);
        overview.follow(row, (16, 16), 16).unwrap();
        assert_eq!(overview.factor, 4);
        let coarse = overview.picture(row, 16).unwrap();
        let mut direct = Overview::new(8, 16, (2, 4));
        assert_eq!(direct.factor, 4);
        direct.follow(row, (16, 0), 16).unwrap();
        assert_eq!(coarse, direct.picture(row, 16).unwrap());
    }

    #[test]
    fn halving_weighs_a_narrow_last_column_by_the_columns_it_stands_for() {
        let line = [pixel(0).repeat(64), pixel(255).to_vec()].concat();
        let rows = vec![line; 256];
        let row = |index: u32| rows.get(index as usize).map(Vec::as_slice);
        let mut overview = Overview::new(65, 128, (65, 2));
        assert_eq!(overview.factor, 64);
        overview.follow(row, (128, 0), 128).unwrap();
        overview.follow(row, (256, 128), 256).unwrap();
        assert_eq!(overview.factor, 128);
        let halved = overview.picture(row, 256).unwrap();
        let mut direct = Overview::new(65, 256, (65, 2));
        assert_eq!(direct.factor, 128);
        direct.follow(row, (256, 0), 256).unwrap();
        let direct = direct.picture(row, 256).unwrap();
        assert_eq!(halved, direct);
        assert_eq!(halved.bgra(), [pixel(4), pixel(4)].concat());
    }
}
