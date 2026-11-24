//! The button a pin shows for its frequent actions: when it shows and how faintly, where it sits a
//! little off the pin, the actions it unfolds beside it at a steady speed, what is pointed at, and
//! the checkmark a done action turns into for a moment.

use std::time::Duration;

use crate::geometry::{Point, Rect, length};

pub const SIDE: f32 = 28.0;
pub const GAP: f32 = 4.0;
pub const FAINT: f32 = 0.4;
pub const UNFOLD_MS: u32 = 50;
pub const UNFOLD_FRAME_MS: u32 = 10;
pub const CHECKMARK_MS: u32 = 1000;
pub const CHECKMARK_TURN_MS: u32 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Copy,
    Save,
    Close,
    More,
}

pub const ACTIONS: [Action; 4] = [Action::Copy, Action::Save, Action::Close, Action::More];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reasons {
    pub pointed: bool,
    pub on_button: bool,
    pub focused: bool,
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Faint,
    Shown,
    Open,
}

impl Reasons {
    pub fn look(self) -> Option<Look> {
        if self.open {
            Some(Look::Open)
        } else if self.on_button || self.focused {
            Some(Look::Shown)
        } else if self.pointed {
            Some(Look::Faint)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Button,
    Action(Action),
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Right,
    Above,
    Below,
    Left,
    Inside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Toward {
    Down,
    Up,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkmark {
    pub shown: f32,
    pub next: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub button: Rect,
    pub actions: [Rect; ACTIONS.len()],
    edge: Edge,
    gap: i32,
}

pub fn lay_out(pin: Rect, scale: f32, monitor: Rect) -> Layout {
    let (side, gap) = (scaled(SIDE, scale), scaled(GAP, scale));
    let pitch = side.saturating_add(gap);
    let lay = |(button, edge): (Rect, Edge), toward: Toward| Layout {
        button,
        actions: line(button, toward, pitch),
        edge,
        gap,
    };
    let inside = (inside(pin, side, monitor), Edge::Inside);
    let beside = beside(pin, side, gap)
        .into_iter()
        .filter(|(button, _)| within(*button, monitor));
    let first = beside.clone().next().unwrap_or(inside);
    let whole = |layout: &Layout| {
        within(layout.button, monitor) && layout.actions.iter().all(|at| within(*at, monitor))
    };
    let found = beside
        .chain([inside])
        .flat_map(|place| towards(place.1).map(|toward| lay(place, toward)))
        .find(whole);
    // Where no line shows whole, the button still keeps by the pin, as reaching it matters more.
    found.unwrap_or_else(|| {
        let [toward, ..] = towards(first.1);
        lay(first, toward)
    })
}

pub fn unfolded(from: f32, elapsed: Duration, opening: bool) -> f32 {
    let moved = elapsed.as_secs_f32() * 1000.0 / UNFOLD_MS as f32;
    let from = fraction(from);
    if opening {
        fraction(from + moved)
    } else {
        fraction(from - moved)
    }
}

pub fn checkmark(elapsed: Duration, turning: bool) -> Option<Checkmark> {
    let millis = |ms: u32| Duration::from_millis(u64::from(ms));
    let turn = if turning {
        millis(CHECKMARK_TURN_MS)
    } else {
        Duration::ZERO
    };
    let held = turn.saturating_add(millis(CHECKMARK_MS));
    let frame = millis(UNFOLD_FRAME_MS);
    let share = |part: Duration| part.as_secs_f32() / turn.as_secs_f32();
    if elapsed < turn {
        Some(Checkmark {
            shown: share(elapsed),
            next: frame,
        })
    } else if elapsed < held {
        Some(Checkmark {
            shown: 1.0,
            next: held.saturating_sub(elapsed),
        })
    } else if elapsed < held.saturating_add(turn) {
        Some(Checkmark {
            shown: 1.0 - share(elapsed.saturating_sub(held)),
            next: frame,
        })
    } else {
        None
    }
}

impl Layout {
    pub fn revealed(&self, shown: f32) -> Rect {
        let (closed, open) = (self.window(false), self.window(true));
        let shown = fraction(shown);
        let between = |from: i32, to: i32| {
            from.saturating_add((to.saturating_sub(from) as f32 * shown).round() as i32)
        };
        Rect::new(
            between(closed.left, open.left),
            between(closed.top, open.top),
            between(closed.right, open.right),
            between(closed.bottom, open.bottom),
        )
    }

    pub fn at(&self, action: Action) -> Rect {
        ACTIONS
            .into_iter()
            .zip(self.actions)
            .find_map(|(each, at)| (each == action).then_some(at))
            .unwrap_or(self.button)
    }

    pub fn part_at(&self, point: Point, shown: f32) -> Option<Part> {
        if !self.revealed(shown).contains(point) {
            return None;
        }
        if self.button.contains(point) {
            return Some(Part::Button);
        }
        let action = ACTIONS
            .into_iter()
            .zip(self.actions)
            .find_map(|(action, at)| at.contains(point).then_some(Part::Action(action)));
        Some(action.unwrap_or(Part::Gap))
    }

    fn window(&self, open: bool) -> Rect {
        let shown: &[Rect] = if open { &self.actions } else { &[] };
        let strip = shown.iter().fold(self.button, |strip, at| strip.union(at));
        self.bridge(strip)
            .map_or(strip, |bridge| strip.union(&bridge))
    }

    // The pointer crossing the gap from the pin stays on the button's window, which keeps it shown.
    fn bridge(&self, strip: Rect) -> Option<Rect> {
        let gap = self.gap;
        match self.edge {
            Edge::Right => Some(Rect::new(
                strip.left.saturating_sub(gap),
                strip.top,
                strip.left,
                strip.bottom,
            )),
            Edge::Above => Some(Rect::new(
                strip.left,
                strip.bottom,
                strip.right,
                strip.bottom.saturating_add(gap),
            )),
            Edge::Below => Some(Rect::new(
                strip.left,
                strip.top.saturating_sub(gap),
                strip.right,
                strip.top,
            )),
            Edge::Left => Some(Rect::new(
                strip.right,
                strip.top,
                strip.right.saturating_add(gap),
                strip.bottom,
            )),
            Edge::Inside => None,
        }
    }
}

fn fraction(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

fn scaled(size: f32, scale: f32) -> i32 {
    (size * scale).round().max(1.0) as i32
}

fn square(left: i32, top: i32, side: i32) -> Rect {
    Rect::new(
        left,
        top,
        left.saturating_add(side),
        top.saturating_add(side),
    )
}

fn beside(pin: Rect, side: i32, gap: i32) -> [(Rect, Edge); 4] {
    let at = |left: i32, top: i32| square(left, top, side);
    let off = side.saturating_add(gap);
    let corner = pin.right.saturating_sub(side);
    [
        (at(pin.right.saturating_add(gap), pin.top), Edge::Right),
        (at(corner, pin.top.saturating_sub(off)), Edge::Above),
        (at(corner, pin.bottom.saturating_add(gap)), Edge::Below),
        (at(pin.left.saturating_sub(off), pin.top), Edge::Left),
    ]
}

// Over a strip too thin to hold it, the button drops its margin and stays on screen, in reach.
fn inside(pin: Rect, side: i32, monitor: Rect) -> Rect {
    let shown = pin.intersection(&monitor).unwrap_or(pin);
    let margin = side / 4;
    let inset = |extent: u32| {
        let holds = length(extent) >= side.saturating_add(margin);
        if holds { margin } else { 0 }
    };
    let right = shown.right.saturating_sub(inset(shown.width()));
    let top = shown.top.saturating_add(inset(shown.height()));
    let on_monitor = |at: i32, low: i32, high: i32| at.max(low).min(high.saturating_sub(side));
    let left = on_monitor(right.saturating_sub(side), monitor.left, monitor.right);
    square(left, on_monitor(top, monitor.top, monitor.bottom), side)
}

fn towards(edge: Edge) -> [Toward; 3] {
    match edge {
        Edge::Right => [Toward::Down, Toward::Up, Toward::Right],
        Edge::Left => [Toward::Down, Toward::Up, Toward::Left],
        Edge::Above => [Toward::Left, Toward::Right, Toward::Up],
        Edge::Below | Edge::Inside => [Toward::Left, Toward::Right, Toward::Down],
    }
}

fn line(button: Rect, toward: Toward, pitch: i32) -> [Rect; ACTIONS.len()] {
    let (x, y) = match toward {
        Toward::Down => (0, 1),
        Toward::Up => (0, -1),
        Toward::Left => (-1, 0),
        Toward::Right => (1, 0),
    };
    std::array::from_fn(|index| {
        let steps = i32::try_from(index).unwrap_or(i32::MAX).saturating_add(1);
        let by = pitch.saturating_mul(steps);
        button.translated(by.saturating_mul(x), by.saturating_mul(y))
    })
}

fn within(rect: Rect, monitor: Rect) -> bool {
    monitor.intersection(&rect) == Some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect::new(0, 0, 1920, 1080);
    const PIN: Rect = Rect::new(100, 200, 500, 500);

    fn button_of(pin: Rect) -> Rect {
        lay_out(pin, 1.0, MONITOR).button
    }

    fn taking(share: f64) -> Duration {
        Duration::from_secs_f64(f64::from(UNFOLD_MS) * share / 1000.0)
    }

    fn near(one: f32, other: f32) -> bool {
        (one - other).abs() < 1e-5
    }

    fn meets(window: Rect, pin: Rect) -> bool {
        let wider = Rect::new(window.left - 1, window.top, window.right + 1, window.bottom);
        let taller = Rect::new(window.left, window.top - 1, window.right, window.bottom + 1);
        [wider, taller]
            .iter()
            .any(|grown| grown.intersection(&pin).is_some())
    }

    #[test]
    fn pointing_at_the_pin_shows_the_button_faintly_and_a_click_or_the_button_shows_it_fully() {
        assert_eq!(Reasons::default().look(), None);
        let pointed = Reasons {
            pointed: true,
            ..Reasons::default()
        };
        assert_eq!(pointed.look(), Some(Look::Faint));
        let focused = Reasons {
            focused: true,
            ..Reasons::default()
        };
        assert_eq!(focused.look(), Some(Look::Shown));
        let on_button = Reasons {
            on_button: true,
            ..Reasons::default()
        };
        assert_eq!(on_button.look(), Some(Look::Shown));
        let open = Reasons {
            open: true,
            ..pointed
        };
        assert_eq!(open.look(), Some(Look::Open));
    }

    #[test]
    fn the_button_and_its_gap_keep_their_effective_size_at_every_scale() {
        assert_eq!((scaled(SIDE, 1.0), scaled(GAP, 1.0)), (28, 4));
        assert_eq!((scaled(SIDE, 1.25), scaled(GAP, 1.25)), (35, 5));
        assert_eq!((scaled(SIDE, 2.0), scaled(GAP, 2.0)), (56, 8));
        assert_eq!(scaled(SIDE, 0.0), 1);
        assert_eq!(scaled(SIDE, f32::NAN), 1);
        assert_eq!(
            lay_out(PIN, 2.0, MONITOR).button,
            Rect::new(508, 200, 564, 256)
        );
    }

    #[test]
    fn the_button_sits_a_gap_right_of_the_pins_top_right_corner() {
        assert_eq!(button_of(PIN), Rect::new(504, 200, 532, 228));
        let small = Rect::new(100, 200, 120, 210);
        assert_eq!(button_of(small), Rect::new(124, 200, 152, 228));
    }

    #[test]
    fn off_the_screen_on_the_right_it_goes_above_then_below_then_left() {
        let at_right = Rect::new(1500, 300, 1920, 600);
        assert_eq!(button_of(at_right), Rect::new(1892, 268, 1920, 296));
        let top_right = Rect::new(1500, 0, 1920, 300);
        assert_eq!(button_of(top_right), Rect::new(1892, 304, 1920, 332));
        let tall = Rect::new(1500, 0, 1920, 1080);
        assert_eq!(button_of(tall), Rect::new(1468, 0, 1496, 28));
    }

    #[test]
    fn a_pin_past_every_edge_keeps_the_button_in_the_corner_still_shown() {
        let zoomed = Rect::new(-400, -300, 2400, 1300);
        let layout = lay_out(zoomed, 1.0, MONITOR);
        assert_eq!(layout.button, Rect::new(1885, 7, 1913, 35));
        assert_eq!(layout.revealed(0.0), layout.button);
    }

    #[test]
    fn a_pin_showing_only_a_thin_strip_keeps_the_button_over_it_on_the_monitor() {
        let left_strip = Rect::new(-320, -100, 5, 1100);
        let left = lay_out(left_strip, 1.0, MONITOR);
        assert_eq!(left.button, Rect::new(0, 7, 28, 35));
        assert_eq!(left.at(Action::Copy), Rect::new(32, 7, 60, 35));
        assert_eq!(left.at(Action::More), Rect::new(128, 7, 156, 35));
        let bottom_strip = Rect::new(-100, 1075, 2000, 3000);
        let bottom = lay_out(bottom_strip, 1.0, MONITOR);
        assert_eq!(bottom.button, Rect::new(1885, 1052, 1913, 1080));
        assert_eq!(bottom.at(Action::More), Rect::new(1757, 1052, 1785, 1080));
        for (layout, pin) in [(left, left_strip), (bottom, bottom_strip)] {
            let shown = pin.intersection(&MONITOR).unwrap();
            assert!(within(layout.revealed(1.0), MONITOR));
            assert!(meets(layout.revealed(0.0), shown));
        }
    }

    #[test]
    fn the_window_spans_the_gap_so_the_pointer_crossing_it_keeps_the_button() {
        let layout = lay_out(PIN, 1.0, MONITOR);
        assert_eq!(layout.revealed(0.0), Rect::new(500, 200, 532, 228));
        assert_eq!(layout.revealed(1.0), Rect::new(500, 200, 532, 356));
        let above = lay_out(Rect::new(1500, 300, 1920, 600), 1.0, MONITOR);
        assert_eq!(above.revealed(0.0), Rect::new(1892, 268, 1920, 300));
        let below = lay_out(Rect::new(1500, 0, 1920, 300), 1.0, MONITOR);
        assert_eq!(below.revealed(0.0), Rect::new(1892, 300, 1920, 332));
        let left = lay_out(Rect::new(1500, 0, 1920, 1080), 1.0, MONITOR);
        assert_eq!(left.revealed(0.0), Rect::new(1468, 0, 1500, 28));
    }

    #[test]
    fn the_actions_go_down_beside_the_pin_or_left_along_it_and_turn_back_at_the_monitors_edge() {
        let beside = lay_out(PIN, 1.0, MONITOR);
        assert_eq!(
            beside.actions,
            [
                Rect::new(504, 232, 532, 260),
                Rect::new(504, 264, 532, 292),
                Rect::new(504, 296, 532, 324),
                Rect::new(504, 328, 532, 356),
            ]
        );
        let low = lay_out(Rect::new(100, 960, 500, 1060), 1.0, MONITOR);
        assert_eq!(low.button, Rect::new(504, 960, 532, 988));
        assert_eq!(low.at(Action::Copy), Rect::new(504, 928, 532, 956));
        assert_eq!(low.at(Action::More), Rect::new(504, 832, 532, 860));
        let above = lay_out(Rect::new(1500, 300, 1920, 600), 1.0, MONITOR);
        assert_eq!(above.at(Action::Copy), Rect::new(1860, 268, 1888, 296));
        assert_eq!(above.at(Action::More), Rect::new(1764, 268, 1792, 296));
        assert_eq!(above.revealed(1.0), Rect::new(1764, 268, 1920, 300));
    }

    #[test]
    fn the_actions_go_down_left_of_the_pin_and_left_along_it_below_or_inside() {
        let left = lay_out(Rect::new(1500, 0, 1920, 1080), 1.0, MONITOR);
        assert_eq!(left.at(Action::Copy), Rect::new(1468, 32, 1496, 60));
        assert_eq!(left.at(Action::More), Rect::new(1468, 128, 1496, 156));
        assert_eq!(left.revealed(1.0), Rect::new(1468, 0, 1500, 156));
        let below = lay_out(Rect::new(1500, 0, 1920, 300), 1.0, MONITOR);
        assert_eq!(below.at(Action::Copy), Rect::new(1860, 304, 1888, 332));
        assert_eq!(below.at(Action::More), Rect::new(1764, 304, 1792, 332));
        assert_eq!(below.revealed(1.0), Rect::new(1764, 300, 1920, 332));
        let inside = lay_out(Rect::new(-400, -300, 2400, 1300), 1.0, MONITOR);
        assert_eq!(inside.at(Action::Copy), Rect::new(1853, 7, 1881, 35));
        assert_eq!(inside.at(Action::More), Rect::new(1757, 7, 1785, 35));
        assert_eq!(inside.revealed(1.0), Rect::new(1757, 7, 1913, 35));
    }

    #[test]
    fn a_line_too_long_either_way_along_the_pin_goes_out_from_it_or_from_another_edge() {
        let work = Rect::new(0, 0, 1280, 576);
        let low = Rect::new(100, 350, 600, 700);
        let out = lay_out(low, 3.0, work);
        assert_eq!(out.button, Rect::new(612, 350, 696, 434));
        assert_eq!(out.at(Action::Copy), Rect::new(708, 350, 792, 434));
        assert_eq!(out.at(Action::More), Rect::new(996, 350, 1080, 434));
        let narrow = Rect::new(0, 0, 170, 1080);
        let thin = Rect::new(0, 400, 150, 700);
        let up = lay_out(thin, 1.0, narrow);
        assert_eq!(up.button, Rect::new(122, 368, 150, 396));
        assert_eq!(up.at(Action::Copy), Rect::new(122, 336, 150, 364));
        assert_eq!(up.at(Action::More), Rect::new(122, 240, 150, 268));
        let crowded = Rect::new(700, 250, 1150, 560);
        let other = lay_out(crowded, 3.0, work);
        assert_eq!(other.button, Rect::new(1066, 154, 1150, 238));
        assert_eq!(other.at(Action::Copy), Rect::new(970, 154, 1054, 238));
        assert_eq!(other.at(Action::More), Rect::new(682, 154, 766, 238));
        for (layout, pin, room) in [(out, low, work), (up, thin, narrow), (other, crowded, work)] {
            let shown = pin.intersection(&room).unwrap();
            assert!(within(layout.revealed(1.0), room));
            assert!(meets(layout.revealed(0.0), shown));
        }
    }

    #[test]
    fn where_no_line_shows_whole_the_button_stays_by_the_pin() {
        let tiny = Rect::new(0, 0, 150, 150);
        let pin = Rect::new(10, 60, 60, 90);
        let layout = lay_out(pin, 1.0, tiny);
        assert_eq!(layout.button, Rect::new(64, 60, 92, 88));
        assert_eq!(layout.at(Action::More), Rect::new(64, 188, 92, 216));
        assert!(meets(layout.revealed(0.0), pin));
    }

    #[test]
    fn the_shown_part_grows_out_of_the_button_in_proportion() {
        let beside = lay_out(PIN, 1.0, MONITOR);
        assert_eq!(beside.revealed(0.25), Rect::new(500, 200, 532, 260));
        assert_eq!(beside.revealed(0.5), Rect::new(500, 200, 532, 292));
        assert_eq!(beside.revealed(f32::NAN), beside.revealed(0.0));
        assert_eq!(beside.revealed(7.0), beside.revealed(1.0));
        let above = lay_out(Rect::new(1500, 300, 1920, 600), 1.0, MONITOR);
        assert_eq!(above.revealed(0.5), Rect::new(1828, 268, 1920, 300));
        let low = lay_out(Rect::new(100, 960, 500, 1060), 1.0, MONITOR);
        assert_eq!(low.revealed(0.5), Rect::new(500, 896, 532, 988));
    }

    #[test]
    fn the_actions_come_out_and_go_back_at_one_steady_speed() {
        assert!(near(unfolded(0.0, taking(0.0), true), 0.0));
        assert!(near(unfolded(0.0, taking(0.25), true), 0.25));
        assert!(near(unfolded(0.0, taking(0.5), true), 0.5));
        assert!(near(unfolded(0.0, taking(2.25), true), 1.0));
        assert!(near(unfolded(1.0, taking(0.25), false), 0.75));
        assert!(near(unfolded(0.6, taking(0.3), false), 0.3));
        assert!(near(unfolded(0.3, taking(0.3), true), 0.6));
        assert!(near(unfolded(0.25, taking(0.5), false), 0.0));
        assert!(near(unfolded(f32::NAN, taking(0.5), true), 0.5));
        assert_eq!(unfolded(0.9, taking(1.0), true), 1.0);
        assert_eq!(unfolded(0.1, taking(1.0), false), 0.0);
    }

    #[test]
    fn a_done_action_turns_into_a_checkmark_holds_it_and_turns_back() {
        let at = |ms: u64| checkmark(Duration::from_millis(ms), true);
        let frame = Duration::from_millis(u64::from(UNFOLD_FRAME_MS));
        let coming = at(75).unwrap();
        assert!(near(coming.shown, 0.5));
        assert_eq!(coming.next, frame);
        assert_eq!(
            at(150),
            Some(Checkmark {
                shown: 1.0,
                next: Duration::from_millis(1000),
            })
        );
        assert_eq!(at(600).unwrap().next, Duration::from_millis(550));
        let going = at(1225).unwrap();
        assert!(near(going.shown, 0.5));
        assert_eq!(going.next, frame);
        assert_eq!(at(1300), None);
    }

    #[test]
    fn with_animation_effects_off_the_checkmark_shows_whole_for_its_time() {
        let at = |ms: u64| checkmark(Duration::from_millis(ms), false);
        assert_eq!(
            at(0),
            Some(Checkmark {
                shown: 1.0,
                next: Duration::from_millis(1000),
            })
        );
        assert_eq!(at(999).map(|mark| mark.shown), Some(1.0));
        assert_eq!(at(1000), None);
    }

    #[test]
    fn the_pointer_is_on_the_button_an_action_or_the_gaps_between_them_as_far_as_they_show() {
        let layout = lay_out(PIN, 1.0, MONITOR);
        let on = |x, y, shown| layout.part_at(Point::new(x, y), shown);
        assert_eq!(on(510, 210, 0.0), Some(Part::Button));
        assert_eq!(on(502, 210, 0.0), Some(Part::Gap));
        assert_eq!(on(510, 240, 0.0), None);
        assert_eq!(on(510, 240, 1.0), Some(Part::Action(Action::Copy)));
        assert_eq!(on(510, 230, 1.0), Some(Part::Gap));
        assert_eq!(on(510, 340, 1.0), Some(Part::Action(Action::More)));
        assert_eq!(on(510, 340, 0.5), None);
        assert_eq!(on(510, 280, 0.5), Some(Part::Action(Action::Save)));
        assert_eq!(on(502, 300, 1.0), Some(Part::Gap));
        assert_eq!(on(540, 210, 1.0), None);
    }
}
