//! A soft shadow beneath a clicked window cut from its background, drawn in a margin around it
//! from the window's own transparency.

use std::ops::Range;

use crate::geometry::Rect;
use crate::image::Image;

// Fitted to Windows 11's active window shadow; the second layer is its longer fall below.
const LAYERS: [Layer; 2] = [
    Layer {
        across: 16.0,
        down: 16.0,
        drop: 6.0,
        opacity: 0.75,
    },
    Layer {
        across: 16.0,
        down: 23.0,
        drop: 25.0,
        opacity: 0.65,
    },
];
const PASSES: usize = 3;
// Fainter than this the shadow cannot be seen, so the image ends where it fades under it.
const FAINTEST: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub scale: f32,
    pub open: Open,
}

// The sides where the screen's edge cut the window off, so it goes on past the image there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Open {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Open {
    pub fn between(shown: Rect, window: Rect) -> Self {
        Self {
            left: shown.left > window.left,
            top: shown.top > window.top,
            right: shown.right < window.right,
            bottom: shown.bottom < window.bottom,
        }
    }
}

// A part no monitor shows is left clear, so a shadow would run along that hole in the window.
pub fn shown_whole(shown: Rect, monitors: &[Rect]) -> bool {
    let area = |rect: Rect| u64::from(rect.width()) * u64::from(rect.height());
    let covered: u64 = monitors
        .iter()
        .filter_map(|monitor| shown.intersection(monitor))
        .map(area)
        .sum();
    covered >= area(shown)
}

#[derive(Clone, Copy)]
struct Layer {
    across: f32,
    down: f32,
    drop: f32,
    opacity: f32,
}

#[derive(Clone, Copy)]
struct Spread {
    across: usize,
    down: usize,
    drop: usize,
    opacity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Margin {
    side: usize,
    top: usize,
    bottom: usize,
}

pub fn cast(image: &Image, shadow: Shadow) -> Option<Image> {
    let (spreads, open) = (spreads(shadow.scale), shadow.open);
    let margin = margin(&spreads);
    let width = (image.width() as usize).checked_add(margin.side.checked_mul(2)?)?;
    let height = (image.height() as usize)
        .checked_add(margin.top)?
        .checked_add(margin.bottom)?;
    let pixels = width.checked_mul(height)?;
    let mut bgra = zeroed::<u8>(pixels.checked_mul(4)?)?;
    let mut mask = zeroed::<f32>(pixels)?;
    for spread in spreads {
        let top = margin.top.checked_add(spread.drop)?;
        lay_alpha(image, &mut mask, width, (margin.side, top), open);
        blur(&mut mask, width, (spread.across, spread.down))?;
        // The darker layer wins, so the fall below adds nothing at the sides, as Windows' does.
        for (pixel, covered) in bgra.as_chunks_mut::<4>().0.iter_mut().zip(&mask) {
            let laid = (covered.clamp(0.0, 1.0) * spread.opacity * 255.0).round() as u8;
            let [.., dark] = pixel;
            *dark = (*dark).max(laid);
        }
    }
    lay_window(image, &mut bgra, width, (margin.side, margin.top));
    let (columns, rows) = seen(&bgra, width)?;
    let (across, down) = (image.width() as usize, image.height() as usize);
    let columns = cut(columns, margin.side, across, (open.left, open.right));
    let rows = cut(rows, margin.top, down, (open.top, open.bottom));
    let kept = crop(&bgra, width, &columns, &rows)?;
    let (width, height) = (
        u32::try_from(columns.len()).ok()?,
        u32::try_from(rows.len()).ok()?,
    );
    Image::from_bgra(width, height, kept).ok()
}

// A large window's shadow needs tens of MiB, and a failed allocation would end the whole app.
fn zeroed<T: Clone + Default>(length: usize) -> Option<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(length).ok()?;
    values.resize(length, T::default());
    Some(values)
}

fn seen(bgra: &[u8], width: usize) -> Option<(Range<usize>, Range<usize>)> {
    let shows = |&[.., alpha]: &[u8; 4]| alpha >= FAINTEST;
    let (mut columns, mut rows): (Option<Range<usize>>, Option<Range<usize>>) = (None, None);
    for (row, line) in bgra.as_chunks::<4>().0.chunks_exact(width).enumerate() {
        let Some(first) = line.iter().position(shows) else {
            continue;
        };
        let end = line.iter().rposition(shows).unwrap_or(first) + 1;
        columns = Some(columns.map_or(first..end, |seen| seen.start.min(first)..seen.end.max(end)));
        rows = Some(rows.map_or(row..row + 1, |seen| seen.start..row + 1));
    }
    Some((columns?, rows?))
}

fn cut(seen: Range<usize>, start: usize, length: usize, open: (bool, bool)) -> Range<usize> {
    let (before, after) = open;
    let first = if before { start } else { seen.start };
    let end = if after {
        start.saturating_add(length)
    } else {
        seen.end
    };
    first..end
}

fn crop(bgra: &[u8], width: usize, columns: &Range<usize>, rows: &Range<usize>) -> Option<Vec<u8>> {
    let across = columns.start * 4..columns.end * 4;
    let length = across.len().checked_mul(rows.len())?;
    let mut kept = Vec::new();
    kept.try_reserve_exact(length).ok()?;
    let lines = bgra
        .chunks_exact(width * 4)
        .skip(rows.start)
        .take(rows.len());
    for line in lines {
        kept.extend_from_slice(line.get(across.clone())?);
    }
    Some(kept)
}

fn spreads(scale: f32) -> [Spread; 2] {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let scaled = |length: f32| (length * scale).round() as usize;
    LAYERS.map(|layer| Spread {
        across: scaled(layer.across).max(1),
        down: scaled(layer.down).max(1),
        drop: scaled(layer.drop),
        opacity: layer.opacity,
    })
}

// Each pass of a box reaches its radius further, so the margin holds every pixel the shadow lays.
fn margin(spreads: &[Spread]) -> Margin {
    spreads.iter().fold(Margin::default(), |margin, spread| {
        let (across, down) = (
            spread.across.saturating_mul(PASSES),
            spread.down.saturating_mul(PASSES),
        );
        Margin {
            side: margin.side.max(across),
            top: margin.top.max(down.saturating_sub(spread.drop)),
            bottom: margin.bottom.max(down.saturating_add(spread.drop)),
        }
    })
}

fn lay_alpha(
    image: &Image,
    mask: &mut [f32],
    width: usize,
    (left, top): (usize, usize),
    open: Open,
) {
    let (columns, rows) = (image.width() as usize, image.height() as usize);
    let pixels = image.bgra().as_chunks::<4>().0;
    let covered = |&[.., alpha]: &[u8; 4]| f32::from(alpha) / 255.0;
    let edge = |pixel: Option<&[u8; 4]>, laid: bool| pixel.filter(|_| laid).map_or(0.0, covered);
    for (y, row) in mask.chunks_exact_mut(width).enumerate() {
        let line = reach(y, top, rows, (open.top, open.bottom))
            .and_then(|at| pixels.get(at * columns..(at + 1) * columns));
        let parts = row
            .split_at_mut_checked(left)
            .and_then(|(before, rest)| Some((before, rest.split_at_mut_checked(columns)?)));
        let (Some(line), Some((before, (inside, after)))) = (line, parts) else {
            row.fill(0.0);
            continue;
        };
        before.fill(edge(line.first(), open.left));
        for (to, pixel) in inside.iter_mut().zip(line) {
            *to = covered(pixel);
        }
        after.fill(edge(line.last(), open.right));
    }
}

// Past a side the screen cut, the window goes on, so its edge there is read again.
fn reach(at: usize, start: usize, length: usize, (before, after): (bool, bool)) -> Option<usize> {
    match at.checked_sub(start) {
        None => before.then_some(0),
        Some(inside) if inside < length => Some(inside),
        Some(_) => after.then(|| length.saturating_sub(1)),
    }
}

// The window lies over its shadow, which is black, so only the alpha beneath it grows.
fn lay_window(image: &Image, bgra: &mut [u8], width: usize, (left, top): (usize, usize)) {
    let rows = image.bgra().chunks_exact(image.width() as usize * 4);
    let pixels = bgra.as_chunks_mut::<4>().0;
    for (row, line) in pixels.chunks_exact_mut(width).skip(top).zip(rows) {
        let window = line.as_chunks::<4>().0;
        for (to, &[blue, green, red, alpha]) in row.iter_mut().skip(left).zip(window) {
            let [.., dark] = *to;
            let alpha = alpha.saturating_add(times(dark, u8::MAX - alpha));
            *to = [blue, green, red, alpha];
        }
    }
}

fn times(a: u8, b: u8) -> u8 {
    let product = u16::from(a) * u16::from(b);
    u8::try_from((product + 127) / 255).unwrap_or(u8::MAX)
}

// Three passes of a box come close to a Gaussian blur at a cost that does not grow with its size.
fn blur(values: &mut [f32], width: usize, (across, down): (usize, usize)) -> Option<()> {
    let longest = width.max(values.len().checked_div(width)?);
    let (mut line, mut spare) = (Vec::new(), Vec::new());
    line.try_reserve_exact(longest).ok()?;
    spare.try_reserve_exact(longest).ok()?;
    for row in values.chunks_exact_mut(width) {
        line.clear();
        line.extend_from_slice(row);
        spread_line(&mut line, &mut spare, across);
        row.copy_from_slice(&line);
    }
    for column in 0..width {
        line.clear();
        line.extend(values.iter().skip(column).step_by(width).copied());
        spread_line(&mut line, &mut spare, down);
        for (value, &spread) in values.iter_mut().skip(column).step_by(width).zip(&line) {
            *value = spread;
        }
    }
    Some(())
}

fn spread_line(line: &mut Vec<f32>, spare: &mut Vec<f32>, radius: usize) {
    spare.clear();
    spare.resize(line.len(), 0.0);
    for _ in 0..PASSES {
        box_pass(line, spare, radius);
        std::mem::swap(line, spare);
    }
}

fn box_pass(from: &[f32], to: &mut [f32], radius: usize) {
    let width = radius as f64 * 2.0 + 1.0;
    let mut sum: f64 = from.iter().take(radius).copied().map(f64::from).sum();
    for (index, out) in to.iter_mut().enumerate() {
        sum += value(from, index.checked_add(radius));
        *out = (sum / width).max(0.0) as f32;
        sum -= value(from, index.checked_sub(radius));
    }
}

fn value(line: &[f32], at: Option<usize>) -> f64 {
    at.and_then(|at| line.get(at))
        .copied()
        .map_or(0.0, f64::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSIDE: [u8; 4] = [10, 20, 30, 255];

    fn filled(width: u32, height: u32, pixel: [u8; 4]) -> Image {
        Image::from_bgra(width, height, pixel.repeat((width * height) as usize)).unwrap()
    }

    fn at(image: &Image, x: usize, y: usize) -> [u8; 4] {
        let start = (y * image.width() as usize + x) * 4;
        image.bgra()[start..start + 4].try_into().unwrap()
    }

    fn put(image: &mut Image, x: usize, y: usize, pixel: [u8; 4]) {
        let start = (y * image.width() as usize + x) * 4;
        image.bgra_mut()[start..start + 4].copy_from_slice(&pixel);
    }

    fn alpha(image: &Image, x: usize, y: usize) -> u8 {
        at(image, x, y)[3]
    }

    fn whole(scale: f32) -> Shadow {
        Shadow {
            scale,
            open: Open::default(),
        }
    }

    #[test]
    fn the_margin_holds_the_widest_reach_and_the_drop_below() {
        assert_eq!(
            margin(&spreads(1.0)),
            Margin {
                side: 48,
                top: 44,
                bottom: 94,
            }
        );
        assert_eq!(
            margin(&spreads(2.0)),
            Margin {
                side: 96,
                top: 88,
                bottom: 188,
            }
        );
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(margin(&spreads(scale)), margin(&spreads(1.0)), "{scale}");
        }
    }

    fn window_at(cast: &Image) -> (usize, usize) {
        let opaque = |x, y| alpha(cast, x, y) == u8::MAX;
        let (width, height) = (cast.width() as usize, cast.height() as usize);
        let left = (0..width).find(|&x| (0..height).any(|y| opaque(x, y)));
        let top = (0..height).find(|&y| (0..width).any(|x| opaque(x, y)));
        (left.unwrap(), top.unwrap())
    }

    #[test]
    fn the_image_ends_where_the_shadow_fades_and_keeps_the_window_s_pixels() {
        let cast = cast(&filled(200, 150, INSIDE), whole(1.0)).unwrap();
        let (left, top) = window_at(&cast);
        let (width, height) = (cast.width() as usize, cast.height() as usize);
        let (right, bottom) = (width - left - 200, height - top - 150);
        let reach = margin(&spreads(1.0));
        assert_eq!(left, right);
        assert!(left < reach.side && top < reach.top && bottom < reach.bottom);
        assert!(top < bottom && left < bottom, "{top}, {left}, {bottom}");
        for (x, y) in [(0, 0), (199, 0), (100, 75), (0, 149), (199, 149)] {
            assert_eq!(at(&cast, left + x, top + y), INSIDE, "({x}, {y})");
        }
        let edges: [Vec<(usize, usize)>; 4] = [
            (0..width).map(|x| (x, 0)).collect(),
            (0..width).map(|x| (x, height - 1)).collect(),
            (0..height).map(|y| (0, y)).collect(),
            (0..height).map(|y| (width - 1, y)).collect(),
        ];
        for edge in edges {
            let darkest = edge.iter().map(|&(x, y)| alpha(&cast, x, y)).max().unwrap();
            assert!((FAINTEST..FAINTEST * 3).contains(&darkest), "{darkest}");
        }
        let shadow = [
            (left + 100, top + 170),
            (left - 10, top + 75),
            (left + 100, top - 4),
        ];
        for (x, y) in shadow {
            let [blue, green, red, alpha] = at(&cast, x, y);
            assert_eq!([blue, green, red], [0; 3], "({x}, {y})");
            assert!(alpha > 0, "({x}, {y})");
        }
    }

    #[test]
    fn the_shadow_lies_darker_and_further_below_the_window_than_above_it() {
        let cast = cast(&filled(200, 150, INSIDE), whole(1.0)).unwrap();
        let (left, top) = window_at(&cast);
        let (middle, bottom) = (left + 100, top + 150);
        for distance in [1, 8, 24] {
            let above = alpha(&cast, middle, top - distance);
            let below = alpha(&cast, middle, bottom - 1 + distance);
            assert!(below > above, "{distance}: {below} against {above}");
        }
        let side = alpha(&cast, left - 8, top + 75);
        assert!(side > alpha(&cast, middle, top - 8));
        assert!(side < alpha(&cast, middle, bottom - 1 + 8));
    }

    #[test]
    fn the_fall_below_reaches_under_the_window_s_corners() {
        let cast = cast(&filled(200, 150, INSIDE), whole(1.0)).unwrap();
        let (left, top) = window_at(&cast);
        for distance in [10, 30, 50] {
            let below = top + 150 - 1 + distance;
            let corner = u32::from(alpha(&cast, left, below));
            let middle = u32::from(alpha(&cast, left + 100, below));
            assert!(
                corner * 5 >= middle * 2,
                "{distance}: {corner} against {middle}"
            );
        }
    }

    #[test]
    fn the_sides_the_screen_cut_are_those_the_window_goes_on_past() {
        let window = Rect::new(-20, 10, 100, 120);
        let open = Open::between(Rect::new(0, 10, 100, 90), window);
        let expected = Open {
            left: true,
            bottom: true,
            ..Open::default()
        };
        assert_eq!(open, expected);
        assert_eq!(Open::between(window, window), Open::default());
    }

    #[test]
    fn a_window_the_screen_cut_ends_there_with_its_shadow_running_on() {
        let window = filled(200, 150, INSIDE);
        let closed = cast(&window, whole(1.0)).unwrap();
        let open = Open {
            top: true,
            right: true,
            ..Open::default()
        };
        let opened = cast(&window, Shadow { scale: 1.0, open }).unwrap();
        let ((left, top), closed_at) = (window_at(&opened), window_at(&closed));
        assert_eq!((left, top), (closed_at.0, 0));
        assert_eq!(opened.width() as usize, left + 200);
        let bottom = opened.height() as usize - 150;
        assert_eq!(bottom, closed.height() as usize - closed_at.1 - 150);
        assert_eq!(at(&opened, left + 199, 0), INSIDE);
        let below = 150 + 20;
        let edge = alpha(&opened, left + 199, below);
        let middle = alpha(&opened, left + 100, below);
        assert!(edge.abs_diff(middle) <= 1, "{edge} against {middle}");
    }

    #[test]
    fn a_selection_with_a_part_no_monitor_shows_is_not_whole() {
        let monitors = [
            Rect::new(0, 360, 1920, 1440),
            Rect::new(1920, 0, 4480, 1440),
        ];
        assert!(shown_whole(Rect::new(1500, 700, 2500, 1300), &monitors));
        assert!(!shown_whole(Rect::new(1500, 300, 2500, 900), &monitors));
        assert!(!shown_whole(Rect::new(10, 10, 20, 20), &[]));
    }

    #[test]
    fn only_rows_and_columns_where_the_shadow_shows_are_kept() {
        fn set(bgra: &mut [u8], (x, y): (usize, usize), alpha: u8) {
            bgra[(y * 5 + x) * 4 + 3] = alpha;
        }
        let mut bgra = vec![0; 5 * 4 * 4];
        set(&mut bgra, (1, 1), FAINTEST);
        set(&mut bgra, (2, 2), 200);
        set(&mut bgra, (3, 2), FAINTEST - 1);
        set(&mut bgra, (4, 3), FAINTEST - 1);
        assert_eq!(seen(&bgra, 5), Some((1..3, 1..3)));
        let kept = crop(&bgra, 5, &(1..3), &(1..3)).unwrap();
        assert_eq!(kept.len(), 2 * 2 * 4);
        assert_eq!(kept[3], FAINTEST);
        assert_eq!(kept[(2 + 1) * 4 + 3], 200);
        assert_eq!(seen(&[0; 16], 2), None);
        assert_eq!(crop(&bgra, 5, &(4..6), &(0..1)), None);
    }

    #[test]
    fn a_buffer_too_large_to_reserve_is_refused_instead_of_ending_the_app() {
        assert_eq!(zeroed::<f32>(usize::MAX), None);
        assert_eq!(zeroed::<u8>(3), Some(vec![0; 3]));
    }

    #[test]
    fn a_see_through_corner_or_border_shows_the_shadow_beneath_it() {
        let mut window = filled(200, 150, INSIDE);
        let border = [50, 40, 30, 128];
        put(&mut window, 0, 0, [0; 4]);
        put(&mut window, 199, 149, [0; 4]);
        put(&mut window, 100, 149, border);
        let cast = cast(&window, whole(1.0)).unwrap();
        let (left, top) = window_at(&cast);
        for (x, y) in [(0, 0), (199, 149)] {
            let [blue, green, red, alpha] = at(&cast, left + x, top + y);
            assert_eq!([blue, green, red], [0; 3], "({x}, {y})");
            assert!(alpha > 0, "({x}, {y})");
        }
        let [blue, green, red, alpha] = at(&cast, left + 100, top + 149);
        assert_eq!([blue, green, red], [50, 40, 30]);
        assert!(alpha > 128);
    }

    #[test]
    fn a_larger_scale_casts_a_larger_shadow() {
        let window = filled(200, 150, INSIDE);
        let small = cast(&window, whole(1.0)).unwrap();
        let large = cast(&window, whole(2.0)).unwrap();
        let (small_at, large_at) = (window_at(&small), window_at(&large));
        assert!(large_at.0 > small_at.0 && large_at.1 > small_at.1);
        assert!(large.width() > small.width() && large.height() > small.height());
        assert_eq!(at(&large, large_at.0 + 100, large_at.1 + 75), INSIDE);
        let below =
            |image: &Image, (left, top): (usize, usize)| alpha(image, left + 100, top + 150 + 60);
        assert!(below(&large, large_at) > below(&small, small_at));
    }

    #[test]
    fn a_spread_keeps_what_it_spreads_and_spreads_it_evenly() {
        let radius = 3;
        let middle = PASSES * radius + 2;
        let mut line = vec![0.0; middle * 2 + 1];
        line[middle] = 1.0;
        spread_line(&mut line, &mut Vec::new(), radius);
        let total: f32 = line.iter().sum();
        assert!((total - 1.0).abs() < 1e-5, "{total}");
        for distance in 0..=middle {
            let (before, after) = (line[middle - distance], line[middle + distance]);
            assert!((before - after).abs() < 1e-6, "{distance}");
        }
        assert_eq!(line[1], 0.0);
        assert!(line[2] > 0.0);
        assert!(line[middle] > line[middle - 1]);
    }
}
