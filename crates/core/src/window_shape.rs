//! A clicked window on a transparent background: its rounded corners and translucent border taken
//! from a frame of the window itself, everything else kept as the screen showed it.

use crate::geometry::{Point, Rect, length};
use crate::image::Image;

// Microsoft gives windows an 8 px radius and does not say how it scales; it is taken to follow DPI.
const RADIUS: f32 = 8.0;
// The shadow is pure black; on a corner's curve the window shows too, so only a faint one counts.
const SHADOW_LIMIT: u8 = 0x20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub window: Rect,
    pub border: u32,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Area<'a> {
    pub shown: Rect,
    pub above: &'a [Rect],
}

impl Outline {
    fn radius(&self) -> f32 {
        RADIUS * self.scale
    }

    fn size(&self) -> (u32, u32) {
        (self.window.width(), self.window.height())
    }

    // Twice the radius, since how the radius follows the display scale is a guess.
    fn square(&self) -> u32 {
        (self.radius() * 2.0).ceil() as u32
    }
}

fn inset(rect: Rect, by: u32) -> Rect {
    let by = length(by);
    Rect::new(
        rect.left.saturating_add(by),
        rect.top.saturating_add(by),
        rect.right.saturating_sub(by),
        rect.bottom.saturating_sub(by),
    )
}

// The window's own frame may or may not hold its invisible resize borders; either is placed.
pub fn frame_origin(frame: (u32, u32), bounds: Rect, window: Rect) -> Option<Point> {
    let size = |rect: Rect| (rect.width(), rect.height());
    if frame == size(bounds) {
        Some(Point::new(bounds.left, bounds.top))
    } else if frame == size(window) && window.contains(Point::new(bounds.left, bounds.top)) {
        Some(Point::new(window.left, window.top))
    } else {
        None
    }
}

// A first frame can come blank, as another project found; a window shows across its middle.
pub fn shows_window(frame: &Image, origin: Point, bounds: Rect) -> bool {
    middle_cross(bounds).any(|at| pixel_at(frame, at, origin).is_some_and(|[.., alpha]| alpha > 0))
}

// Every window's border and corners are see-through, so only its middle tells a see-through one.
pub fn is_see_through(frame: &Image, origin: Point, outline: &Outline) -> bool {
    middle_cross(inset(outline.window, outline.square()))
        .any(|at| pixel_at(frame, at, origin).is_some_and(|[.., alpha]| alpha < u8::MAX))
}

fn middle_cross(bounds: Rect) -> impl Iterator<Item = Point> {
    let middle_x = bounds.left.saturating_add_unsigned(bounds.width() / 2);
    let middle_y = bounds.top.saturating_add_unsigned(bounds.height() / 2);
    let across = (bounds.left..bounds.right).map(move |x| Point::new(x, middle_y));
    let down = (bounds.top..bounds.bottom).map(move |y| Point::new(middle_x, y));
    across.chain(down)
}

// Taken after the click, the frame gives only the outline; a see-through window stays as seen.
pub fn take_outline(image: &mut Image, area: &Area, outline: &Outline, frame: &Image, at: Point) {
    let (size, radius) = (outline.size(), outline.radius());
    let (band, square) = (outline.border, outline.square());
    let (window, cut) = (outline.window, cut_corners(frame, at, outline));
    let see_through = is_see_through(frame, at, outline);
    each_window_pixel(image, area, window, |pixel, inside, screen| {
        let in_cut = cut.get(corner(inside, size)).copied().unwrap_or(false);
        let border = on_border(inside, size, band);
        if !border && !(in_cut && on_corner(inside, size, square)) {
            return;
        }
        if let Some(live @ [.., alpha]) = pixel_at(frame, screen, at) {
            let covered = coverage(inside, size, radius);
            // A clear pixel with the window between it and the edge is a hole, kept as shown.
            let outside = if alpha == 0 {
                outside_outline(frame, at, window, inside)
            } else {
                in_cut
                    && covered < 1.0
                    && is_shadow(live)
                    && (is_faint(live)
                        || (covered <= 0.0 && outside_outline(frame, at, window, inside)))
            };
            // The whole border is the frame's, so an edge never mixes two looks of the window.
            let taken = !see_through && alpha > 0 && (alpha < u8::MAX || border);
            *pixel = edge_pixel(*pixel, live, outside, taken);
        }
    });
    clear_outside(image, area.shown, outline.window);
}

// An effect clear of the outline reads what the screen showed, as the one made before it did.
pub fn leaves_alone(area: Rect, outline: &Outline) -> bool {
    let (window, square) = (outline.window, length(outline.square()));
    let (left, top) = (
        window.left.saturating_add(square),
        window.top.saturating_add(square),
    );
    let (right, bottom) = (
        window.right.saturating_sub(square),
        window.bottom.saturating_sub(square),
    );
    let corners = [
        Rect::new(window.left, window.top, left, top),
        Rect::new(right, window.top, window.right, top),
        Rect::new(window.left, bottom, left, window.bottom),
        Rect::new(right, bottom, window.right, window.bottom),
    ];
    area.intersection(&inset(window, outline.border)) == Some(area)
        && corners.iter().all(|part| area.intersection(part).is_none())
}

// An effect can reach past the window, and what it reads there lay behind the window too.
fn clear_outside(image: &mut Image, shown: Rect, window: Rect) {
    let width = shown.width() as usize;
    let sized = (image.width(), image.height()) == (shown.width(), shown.height());
    if !sized || width == 0 || shown.intersection(&window) == Some(shown) {
        return;
    }
    let pixels = image.bgra_mut().as_chunks_mut::<4>().0;
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let (column, row) = ((index % width) as u32, (index / width) as u32);
        let at = Point::new(
            shown.left.saturating_add_unsigned(column),
            shown.top.saturating_add_unsigned(row),
        );
        if !window.contains(at) {
            *pixel = [0; 4];
        }
    }
}

// Only a corner the frame shows cut away holds the shadow; a square one, as a pin's, is kept.
pub fn cut_corners(frame: &Image, at: Point, outline: &Outline) -> [bool; 4] {
    let (window, step) = (outline.window, outline.radius().ceil() as i32);
    let right = window.right.saturating_sub(1);
    let bottom = window.bottom.saturating_sub(1);
    let corners = [
        (window.left, window.top, step, step),
        (right, window.top, -step, step),
        (window.left, bottom, step, -step),
        (right, bottom, -step, -step),
    ];
    corners.map(|(x, y, across, down)| {
        let holds = |dx: i32, dy: i32| {
            let point = Point::new(x.saturating_add(dx), y.saturating_add(dy));
            pixel_at(frame, point, at).is_some_and(is_window)
        };
        !holds(0, 0) && holds(across, 0) && holds(0, down)
    })
}

fn corner((x, y): (u32, u32), (width, height): (u32, u32)) -> usize {
    usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2)
}

// The outline is convex, so no pixel of the window stands between its shadow and either edge.
fn outside_outline(frame: &Image, at: Point, window: Rect, (x, y): (u32, u32)) -> bool {
    let toward_edge = |from: u32, extent: u32| {
        if from < extent / 2 {
            0..from
        } else {
            from.saturating_add(1)..extent
        }
    };
    let along_row = toward_edge(x, window.width()).map(|column| (column, y));
    let along_column = toward_edge(y, window.height()).map(|row| (x, row));
    along_row.chain(along_column).all(|(column, row)| {
        let point = Point::new(
            window.left.saturating_add_unsigned(column),
            window.top.saturating_add_unsigned(row),
        );
        !pixel_at(frame, point, at).is_some_and(is_window)
    })
}

fn is_window(pixel @ [.., alpha]: [u8; 4]) -> bool {
    alpha > 0 && !is_shadow(pixel)
}

fn is_shadow([blue, green, red, alpha]: [u8; 4]) -> bool {
    [blue, green, red] == [0; 3] && alpha < u8::MAX
}

fn is_faint([.., alpha]: [u8; 4]) -> bool {
    alpha <= SHADOW_LIMIT
}

// A screen's edge pixel holds what lay behind it; a pixel no monitor showed stays clear.
fn edge_pixel(frozen: [u8; 4], live: [u8; 4], outside: bool, taken: bool) -> [u8; 4] {
    let ([.., shown], [blue, green, red, alpha]) = (frozen, live);
    if shown == 0 {
        return frozen;
    }
    if outside {
        return [0; 4];
    }
    if !taken {
        return frozen;
    }
    [blue.min(alpha), green.min(alpha), red.min(alpha), alpha]
}

// The frame shows a window's parts even under the windows above it; the screen did not.
fn each_window_pixel(
    image: &mut Image,
    area: &Area,
    window: Rect,
    mut visit: impl FnMut(&mut [u8; 4], (u32, u32), Point),
) {
    let (width, shown) = (image.width() as usize, area.shown);
    if (image.width(), image.height()) != (shown.width(), shown.height()) {
        return;
    }
    let Some(visible) = shown.intersection(&window) else {
        return;
    };
    let above: Vec<Rect> = area
        .above
        .iter()
        .filter_map(|rect| rect.intersection(&visible))
        .collect();
    let pixels = image.bgra_mut();
    for y in visible.top..visible.bottom {
        for x in visible.left..visible.right {
            let at = Point::new(x, y);
            let place = (
                usize::try_from(y.saturating_sub(shown.top)),
                usize::try_from(x.saturating_sub(shown.left)),
                u32::try_from(x.saturating_sub(window.left)),
                u32::try_from(y.saturating_sub(window.top)),
            );
            let (Ok(row), Ok(column), Ok(inside_x), Ok(inside_y)) = place else {
                continue;
            };
            if above.iter().any(|rect| rect.contains(at)) {
                continue;
            }
            let start = (row * width + column) * 4;
            if let Some(pixel) = pixels.get_mut(start..).and_then(<[u8]>::first_chunk_mut) {
                visit(pixel, (inside_x, inside_y), at);
            }
        }
    }
}

fn near_edge(at: u32, extent: u32, within: u32) -> bool {
    at < within || at >= extent.saturating_sub(within)
}

fn on_border((x, y): (u32, u32), (width, height): (u32, u32), band: u32) -> bool {
    near_edge(x, width, band) || near_edge(y, height, band)
}

fn on_corner((x, y): (u32, u32), (width, height): (u32, u32), square: u32) -> bool {
    near_edge(x, width, square) && near_edge(y, height, square)
}

fn coverage((x, y): (u32, u32), (width, height): (u32, u32), radius: f32) -> f32 {
    let from_edge =
        |at: u32, extent: u32| at.min(extent.saturating_sub(1).saturating_sub(at)) as f32 + 0.5;
    let (across, down) = (radius - from_edge(x, width), radius - from_edge(y, height));
    if across <= 0.0 || down <= 0.0 {
        return 1.0;
    }
    (radius - across.hypot(down) + 0.5).clamp(0.0, 1.0)
}

fn pixel_at(image: &Image, at: Point, origin: Point) -> Option<[u8; 4]> {
    let x = u32::try_from(at.x.checked_sub(origin.x)?).ok()?;
    let y = u32::try_from(at.y.checked_sub(origin.y)?).ok()?;
    if x >= image.width() || y >= image.height() {
        return None;
    }
    let start = (y as usize * image.width() as usize + x as usize) * 4;
    image.bgra().get(start..)?.first_chunk().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect::new(100, 50, 140, 80);
    const FROZEN: [u8; 4] = [10, 20, 30, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    fn outline() -> Outline {
        Outline {
            window: WINDOW,
            border: 1,
            scale: 1.0,
        }
    }

    fn whole(shown: Rect) -> Area<'static> {
        Area { shown, above: &[] }
    }

    fn filled(width: u32, height: u32, pixel: [u8; 4]) -> Image {
        Image::from_bgra(width, height, pixel.repeat((width * height) as usize)).unwrap()
    }

    fn at(image: &Image, x: u32, y: u32) -> [u8; 4] {
        pixel_at(image, Point::new(x as i32, y as i32), Point::new(0, 0)).unwrap()
    }

    fn put(image: &mut Image, x: u32, y: u32, pixel: [u8; 4]) {
        let start = ((y * image.width() + x) * 4) as usize;
        image.bgra_mut()[start..start + 4].copy_from_slice(&pixel);
    }

    fn window_frame() -> Image {
        let mut frame = filled(40, 30, [99, 99, 99, 255]);
        put(&mut frame, 0, 0, CLEAR);
        put(&mut frame, 39, 0, CLEAR);
        put(&mut frame, 39, 29, CLEAR);
        put(&mut frame, 3, 1, [50, 40, 30, 128]);
        put(&mut frame, 20, 0, [70, 70, 70, 200]);
        put(&mut frame, 38, 2, [200, 10, 10, 100]);
        put(&mut frame, 5, 5, [1, 2, 3, 255]);
        put(&mut frame, 20, 15, [1, 1, 1, 255]);
        frame
    }

    #[test]
    fn the_window_s_own_corners_and_border_replace_what_the_screen_showed_there() {
        let (mut image, frame) = (filled(40, 30, FROZEN), window_frame());
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &whole(WINDOW), &outline(), &frame, origin);
        assert_eq!(at(&image, 0, 0), CLEAR);
        assert_eq!(at(&image, 39, 29), CLEAR);
        assert_eq!(at(&image, 3, 1), [50, 40, 30, 128]);
        assert_eq!(at(&image, 20, 0), [70, 70, 70, 200]);
        assert_eq!(at(&image, 38, 2), [100, 10, 10, 100]);
        assert_eq!(at(&image, 0, 15), [99, 99, 99, 255]);
        assert_eq!(at(&image, 5, 5), FROZEN);
        assert_eq!(at(&image, 20, 15), FROZEN);
        assert_eq!(at(&image, 20, 1), FROZEN);
    }

    #[test]
    fn only_the_border_and_the_corners_the_frame_shows_cut_away_come_from_the_window() {
        let line = [40, 40, 40, 120];
        let mut frame = filled(40, 30, BORDER);
        put(&mut frame, 0, 0, CLEAR);
        for (x, y) in [(1, 1), (12, 10), (20, 0), (36, 10), (21, 1), (20, 15)] {
            put(&mut frame, x, y, line);
        }
        let image = outline_taken(&frame);
        for (x, y) in [(1, 1), (12, 10), (20, 0)] {
            assert_eq!(at(&image, x, y), line, "({x}, {y})");
        }
        assert_eq!(at(&image, 0, 15), BORDER);
        for (x, y) in [(36, 10), (21, 1), (20, 15), (20, 1)] {
            assert_eq!(at(&image, x, y), FROZEN, "({x}, {y})");
        }
    }

    #[test]
    fn a_clear_hole_inside_the_border_stays_as_shown_by_a_corner_as_in_the_middle() {
        let holes = [(2, 2), (3, 2), (20, 12), (37, 27)];
        let mut frame = filled(40, 30, BORDER);
        put(&mut frame, 0, 0, CLEAR);
        for (x, y) in holes {
            put(&mut frame, x, y, CLEAR);
        }
        let image = outline_taken(&frame);
        assert_eq!(at(&image, 0, 0), CLEAR);
        for (x, y) in holes {
            assert_eq!(at(&image, x, y), FROZEN, "({x}, {y})");
        }
    }

    #[test]
    fn a_see_through_window_stays_as_shown_but_for_what_lies_outside_it() {
        let glass = [40, 40, 40, 120];
        let mut frame = filled(40, 30, glass);
        put(&mut frame, 0, 0, CLEAR);
        let origin = Point::new(WINDOW.left, WINDOW.top);
        assert!(is_see_through(&frame, origin, &outline()));
        assert!(!is_see_through(&window_frame(), origin, &outline()));
        let image = outline_taken(&frame);
        assert_eq!(at(&image, 0, 0), CLEAR);
        for (x, y) in [(1, 1), (20, 0), (0, 15), (20, 15), (38, 28)] {
            assert_eq!(at(&image, x, y), FROZEN, "({x}, {y})");
        }
    }

    #[test]
    fn the_faint_shadow_in_a_cut_away_corner_is_dropped() {
        let mut frame = filled(40, 30, [99, 99, 99, 255]);
        put(&mut frame, 0, 0, [0, 0, 0, 8]);
        put(&mut frame, 2, 2, [0, 0, 0, SHADOW_LIMIT]);
        put(&mut frame, 3, 0, [8, 8, 8, 0x1c]);
        put(&mut frame, 2, 3, [0, 0, 0, 0x40]);
        let mut image = filled(40, 30, FROZEN);
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &whole(WINDOW), &outline(), &frame, origin);
        assert_eq!(at(&image, 0, 0), CLEAR);
        assert_eq!(at(&image, 2, 2), CLEAR);
        assert_eq!(at(&image, 3, 0), [8, 8, 8, 0x1c]);
        assert_eq!(at(&image, 2, 3), [0, 0, 0, 0x40]);
    }

    #[test]
    fn a_selection_cut_off_by_the_screen_keeps_the_edges_it_shows() {
        let shown = Rect::new(120, 50, 140, 80);
        let (mut image, frame) = (filled(20, 30, FROZEN), window_frame());
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &whole(shown), &outline(), &frame, origin);
        assert_eq!(at(&image, 19, 29), CLEAR);
        assert_eq!(at(&image, 0, 0), [70, 70, 70, 200]);
        assert_eq!(at(&image, 18, 2), [100, 10, 10, 100]);
        assert_eq!(at(&image, 0, 15), FROZEN);
    }

    #[test]
    fn edges_under_a_window_above_or_off_every_monitor_stay_as_the_screen_showed_them() {
        let mut image = filled(40, 30, FROZEN);
        put(&mut image, 20, 0, CLEAR);
        let above = [Rect::new(130, 70, 150, 90)];
        let area = Area {
            above: &above,
            ..whole(WINDOW)
        };
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &area, &outline(), &window_frame(), origin);
        assert_eq!(at(&image, 39, 29), FROZEN);
        assert_eq!(at(&image, 20, 0), CLEAR);
        assert_eq!(at(&image, 0, 0), CLEAR);
        assert_eq!(at(&image, 3, 1), [50, 40, 30, 128]);
        assert_eq!(at(&image, 38, 2), [100, 10, 10, 100]);
    }

    #[test]
    fn a_frame_with_the_invisible_borders_is_placed_by_the_window_s_rectangle() {
        let with_borders = Rect::new(93, 50, 147, 87);
        assert_eq!(
            frame_origin((54, 37), WINDOW, with_borders),
            Some(Point::new(93, 50))
        );
        assert_eq!(
            frame_origin((40, 30), WINDOW, with_borders),
            Some(Point::new(100, 50))
        );
        assert_eq!(frame_origin((41, 30), WINDOW, with_borders), None);
        let mut frame = filled(54, 37, [99, 99, 99, 255]);
        put(&mut frame, 7, 0, CLEAR);
        put(&mut frame, 8, 0, [70, 70, 70, 200]);
        let mut image = filled(40, 30, FROZEN);
        take_outline(
            &mut image,
            &whole(WINDOW),
            &outline(),
            &frame,
            Point::new(93, 50),
        );
        assert_eq!(at(&image, 0, 0), CLEAR);
        assert_eq!(at(&image, 1, 0), [70, 70, 70, 200]);
    }

    #[test]
    fn only_a_frame_showing_the_window_across_its_middle_is_used() {
        let origin = Point::new(WINDOW.left, WINDOW.top);
        assert!(shows_window(&window_frame(), origin, WINDOW));
        let see_through = filled(40, 30, [20, 20, 20, 0x80]);
        assert!(shows_window(&see_through, origin, WINDOW));
        let faint = filled(40, 30, [0x10, 0x08, 0x04, 0x1A]);
        assert!(shows_window(&faint, origin, WINDOW));
        let mut with_a_hole = filled(40, 30, CLEAR);
        put(&mut with_a_hole, 0, 15, [99, 99, 99, 255]);
        assert!(shows_window(&with_a_hole, origin, WINDOW));
        assert!(!shows_window(&filled(40, 30, CLEAR), origin, WINDOW));
        let faint_black = filled(40, 30, [0, 0, 0, SHADOW_LIMIT]);
        assert!(shows_window(&faint_black, origin, WINDOW));
        assert!(!shows_window(&filled(10, 10, FROZEN), origin, WINDOW));
    }

    const FAINT: [u8; 4] = [0, 0, 0, SHADOW_LIMIT];
    const BORDER: [u8; 4] = [99, 99, 99, 255];

    fn bordered(inside: [u8; 4], left_out: u32) -> Image {
        let mut frame = filled(40, 30, inside);
        for x in left_out..40 - left_out {
            put(&mut frame, x, 0, BORDER);
            put(&mut frame, x, 29, BORDER);
        }
        for y in left_out..30 - left_out {
            put(&mut frame, 0, y, BORDER);
            put(&mut frame, 39, y, BORDER);
        }
        frame
    }

    fn outline_taken(frame: &Image) -> Image {
        let mut image = filled(40, 30, FROZEN);
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &whole(WINDOW), &outline(), frame, origin);
        image
    }

    #[test]
    fn faint_black_is_dropped_only_where_the_frame_shows_the_corners_cut_away() {
        let image = outline_taken(&bordered(FAINT, 8));
        for (x, y) in [(0, 0), (1, 1), (2, 2), (39, 0), (0, 29), (38, 28)] {
            assert_eq!(at(&image, x, y), CLEAR, "({x}, {y})");
        }
        for (x, y) in [(5, 5), (8, 8), (31, 6), (20, 0)] {
            assert_eq!(at(&image, x, y), FROZEN, "({x}, {y})");
        }
    }

    #[test]
    fn a_square_or_borderless_faint_black_window_stays_as_shown() {
        for frame in [bordered(FAINT, 0), filled(40, 30, FAINT)] {
            assert_eq!(outline_taken(&frame), filled(40, 30, FROZEN));
        }
    }

    #[test]
    fn a_dense_shadow_beyond_the_curve_goes_but_black_in_a_square_or_black_window_stays() {
        let dense = [0, 0, 0, 0x60];
        let mut frame = filled(40, 30, BORDER);
        let cut_away = [(0, 29), (1, 29), (0, 28), (1, 28), (0, 27)];
        for (x, y) in cut_away.into_iter().chain([(2, 27), (38, 1)]) {
            put(&mut frame, x, y, dense);
        }
        let origin = Point::new(WINDOW.left, WINDOW.top);
        let cut = cut_corners(&frame, origin, &outline());
        assert_eq!(cut, [false, false, true, false]);
        let image = outline_taken(&frame);
        for (x, y) in cut_away {
            assert_eq!(at(&image, x, y), CLEAR, "({x}, {y})");
        }
        assert_eq!(at(&image, 2, 27), dense);
        assert_eq!(at(&image, 38, 1), FROZEN);
        let black = filled(40, 30, [0, 0, 0, 0xCC]);
        assert_eq!(outline_taken(&black), filled(40, 30, FROZEN));
    }

    #[test]
    fn black_inside_a_smaller_corner_stays_though_the_usual_curve_would_cut_it() {
        let mut frame = filled(40, 30, BORDER);
        for (x, y) in [(0, 0), (1, 0), (0, 1), (39, 29)] {
            put(&mut frame, x, y, CLEAR);
        }
        let content = [0, 0, 0, 128];
        let inside = [(1, 2), (0, 3), (39, 26)];
        for (x, y) in inside {
            put(&mut frame, x, y, content);
        }
        let image = outline_taken(&frame);
        assert_eq!(at(&image, 0, 0), CLEAR);
        for (x, y) in inside {
            assert_eq!(at(&image, x, y), content, "({x}, {y})");
        }
    }

    #[test]
    fn what_lies_beside_the_window_in_a_wider_area_is_cleared() {
        let shown = Rect::new(90, 45, 150, 85);
        let mut image = filled(60, 40, FROZEN);
        let (origin, frame) = (Point::new(WINDOW.left, WINDOW.top), window_frame());
        take_outline(&mut image, &whole(shown), &outline(), &frame, origin);
        for (x, y) in [(0, 0), (5, 20), (59, 39), (30, 2), (55, 20)] {
            assert_eq!(at(&image, x, y), CLEAR, "({x}, {y})");
        }
        assert_eq!(at(&image, 10, 5), CLEAR);
        assert_eq!(at(&image, 30, 5), [70, 70, 70, 200]);
        assert_eq!(at(&image, 30, 20), FROZEN);
        assert_eq!(at(&image, 10, 20), [99, 99, 99, 255]);
    }

    #[test]
    fn an_image_of_another_size_is_left_alone() {
        let (mut image, frame) = (filled(20, 30, FROZEN), window_frame());
        let origin = Point::new(WINDOW.left, WINDOW.top);
        take_outline(&mut image, &whole(WINDOW), &outline(), &frame, origin);
        assert_eq!(image, filled(20, 30, FROZEN));
    }

    #[test]
    fn only_an_area_clear_of_the_window_s_edges_and_corners_is_left_alone() {
        let leaves = |area| leaves_alone(area, &outline());
        assert!(leaves(Rect::new(117, 55, 123, 75)));
        assert!(!leaves(Rect::new(115, 55, 123, 75)));
        assert!(!leaves(Rect::new(117, 50, 123, 75)));
        assert!(!leaves(Rect::new(117, 55, 125, 79)));
        assert!(!leaves(Rect::new(99, 55, 123, 75)));
    }
}
