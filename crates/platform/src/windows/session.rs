//! One selection on the overlays, for a screenshot, a recording or an opened picture: turns the
//! mouse and keys into the selection, its marks, the words chosen in it, the window under the
//! pointer or the one clicked and the action chosen, and redraws.

mod keys;
mod live;
mod marks;
mod picture;
mod pointer;
mod words;

pub use picture::Picture;
pub use words::{Content, Found};

use bediz_core::delivery::Delivery;
use bediz_core::geometry::{Point, Rect};
use bediz_core::markup::{Mark, Markup, Shape, shape};
use bediz_core::selection::Selection;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, IDC_CROSS, MSG, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};
use windows::core::Result;

use super::cursor;
use super::marking::{Decor, Marking};
use super::overlay::View;
use super::scene::Scene;
use super::window_list::{Listed, WindowList};
use keys::is_down;
use live::LiveFrames;
use pointer::{Chosen, Click, Hovering};
use words::Words;

const HANDLES_REACH: i32 = 32;
pub const WAS_DOWN: isize = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Cancel,
    Deliver(Delivery),
    SaveAs,
    Pin,
    Record,
    CopyColour(Point),
    Menu(Point),
    CopyText { cut: bool },
    PasteText,
    ReadText,
    CopyWords,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Screenshot,
    Recording,
    Picture,
}

impl Purpose {
    pub fn is_still(self) -> bool {
        self != Self::Recording
    }

    pub fn shows_live_screen(self) -> bool {
        self != Self::Screenshot
    }

    pub fn reshapes(self) -> bool {
        self != Self::Picture
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub key: VIRTUAL_KEY,
    pub alt: bool,
    pub control: bool,
    pub shift: bool,
    pub repeat: bool,
}

pub struct Session {
    previous: HWND,
    enter: Delivery,
    purpose: Purpose,
    selection: Option<Selection>,
    click: Option<Click>,
    chosen: Option<Chosen>,
    beside: Option<Point>,
    pointer: Option<Point>,
    hovering: Hovering,
    views: Vec<View>,
    live: LiveFrames,
    marking: Marking,
    picture: Option<Picture>,
    words: Option<Words>,
    words_shown: u64,
}

impl Session {
    pub fn new(
        previous: HWND,
        enter: Delivery,
        purpose: Purpose,
        scene: &Scene,
        reply_to: HWND,
    ) -> Self {
        cursor::show(IDC_CROSS);
        let mut at = POINT::default();
        let pointer = unsafe { GetCursorPos(&mut at) }
            .ok()
            .map(|()| Point::new(at.x, at.y));
        let scale = pointer.map_or(1.0, |pointer| scene.scale_at(pointer));
        Self {
            previous,
            enter,
            purpose,
            selection: None,
            click: None,
            chosen: None,
            beside: None,
            pointer,
            hovering: Hovering::default(),
            views: Vec::new(),
            live: LiveFrames::default(),
            marking: Marking::new(scale, reply_to),
            picture: None,
            words: None,
            words_shown: 0,
        }
    }

    pub fn marking(&self) -> &Marking {
        &self.marking
    }

    pub fn marking_mut(&mut self) -> &mut Marking {
        &mut self.marking
    }

    pub fn previous(&self) -> HWND {
        self.previous
    }

    pub fn set_previous(&mut self, previous: HWND) {
        self.previous = previous;
    }

    pub fn purpose(&self) -> Purpose {
        self.purpose
    }

    pub fn enter(&self) -> Delivery {
        self.enter
    }

    pub fn repaint(
        &mut self,
        scene: &Scene,
        refreshed: &[usize],
        input_waiting: bool,
    ) -> Result<()> {
        let shown = self.live.arrived(refreshed, input_waiting);
        let decor = decor(&self.marking, self.words.as_ref());
        for index in shown {
            if let Some(view) = self.views.get(index) {
                scene.draw_one(index, view, &decor)?;
            }
        }
        Ok(())
    }

    pub fn selected(&self) -> Option<Rect> {
        self.selection?.rect()
    }

    pub fn settled(&self) -> Option<Rect> {
        if self.reshaping() {
            return None;
        }
        self.selected()
    }

    pub fn reshaping(&self) -> bool {
        self.click.is_some() || self.is_dragging()
    }

    // Once reshaped, the selection is no longer the window, and its outline must not cut it.
    pub fn window(&self) -> Option<Listed> {
        let chosen = self.chosen?;
        (self.settled() == Some(chosen.selected)).then_some(chosen.window)
    }

    // Coming back to the window's place later would pair the frozen screen with a newer frame.
    pub fn forget_moved_window(&mut self) {
        self.chosen = kept_choice(self.chosen, self.selected(), self.reshaping());
    }

    pub fn handle(
        &mut self,
        scene: &Scene,
        windows: Option<&WindowList>,
        last_region: Option<Rect>,
        message: &MSG,
    ) -> Result<Action> {
        let point = Point::new(message.pt.x, message.pt.y);
        if message.message == WM_MOUSEMOVE {
            self.pointer = Some(point);
            self.entered(message.hwnd, point);
        }
        let changed = match message.message {
            WM_LBUTTONDBLCLK
                if self.marking.tool().is_none()
                    && !self.shows_words()
                    && self.inside_selection(scene, point) =>
            {
                return Ok(confirm(self.purpose, self.enter));
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                self.hovering.width_at = None;
                if !self.press_words(scene, point) && !self.press_mark(scene, message.hwnd, point) {
                    self.press(scene, windows, point);
                }
                if self.selection.is_some() {
                    unsafe { SetCapture(message.hwnd) };
                }
                true
            }
            // Alt+Tab or the Win key can take the mouse mid-drag; the button then comes up elsewhere.
            WM_MOUSEMOVE
                if message.wParam.0 & MK_LBUTTON.0 as usize == 0
                    && (self.click.is_some()
                        || self.beside.is_some()
                        || self.is_dragging()
                        || self.marks_busy()
                        || self.choosing_words()) =>
            {
                let _ = unsafe { ReleaseCapture() };
                self.release(scene, message.hwnd, point)
            }
            WM_MOUSEMOVE => self.hover(scene, point) || self.follows_pointer(),
            WM_MOUSELEAVE => self.left(scene),
            WM_LBUTTONUP => {
                let _ = unsafe { ReleaseCapture() };
                self.release(scene, message.hwnd, point)
            }
            WM_RBUTTONUP if !self.is_dragging() && !self.marks_busy() && !self.choosing_words() => {
                return Ok(Action::Menu(point));
            }
            WM_MBUTTONUP
                if self.purpose.is_still()
                    && self.settled().is_some()
                    && !self.marks_busy()
                    && !self.choosing_words() =>
            {
                return Ok(Action::Pin);
            }
            WM_CHAR => self.type_unit(scene, message.hwnd, message.wParam.0 as u16),
            WM_MOUSEWHEEL => {
                let turned = self.turn_wheel((message.wParam.0 >> 16) as u16 as i16);
                if turned {
                    self.point_again(scene);
                }
                turned
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let press = KeyPress {
                    key: VIRTUAL_KEY(message.wParam.0 as u16),
                    alt: message.message == WM_SYSKEYDOWN,
                    control: is_down(VK_CONTROL),
                    shift: is_down(VK_SHIFT),
                    repeat: message.lParam.0 & WAS_DOWN != 0,
                };
                return self.press_key(scene, windows, last_region, press, point);
            }
            WM_KEYUP | WM_SYSKEYUP => self.modifiers_changed(VIRTUAL_KEY(message.wParam.0 as u16)),
            _ => false,
        };
        if changed {
            self.redraw(scene, windows)?;
        }
        Ok(Action::None)
    }

    pub fn press_key(
        &mut self,
        scene: &Scene,
        windows: Option<&WindowList>,
        last_region: Option<Rect>,
        press: KeyPress,
        point: Point,
    ) -> Result<Action> {
        match self.key(scene, last_region, press, point) {
            Some(Action::None) => {
                self.point_again(scene);
                self.redraw(scene, windows).map(|()| Action::None)
            }
            Some(action) => Ok(action),
            None => Ok(Action::None),
        }
    }

    pub fn select_whole_monitor(&mut self, scene: &Scene, at: Point) {
        (self.click, self.chosen, self.beside) = (None, None, None);
        self.selection = Selection::whole_monitor(scene.monitor_rects(), at);
    }

    pub fn select_region(&mut self, scene: &Scene, region: Rect) {
        (self.click, self.chosen, self.beside) = (None, None, None);
        self.selection = Selection::restore(scene.monitor_rects(), region);
    }

    fn is_dragging(&self) -> bool {
        self.selection
            .is_some_and(|selection| selection.is_dragging())
    }

    pub fn redraw_all(&mut self, scene: &Scene, windows: Option<&WindowList>) -> Result<()> {
        self.views.clear();
        self.redraw(scene, windows)
    }

    pub fn redraw(&mut self, scene: &Scene, windows: Option<&WindowList>) -> Result<()> {
        self.marking.measure_texts(scene);
        self.marking.refresh_previews(scene);
        self.forget_stale_words();
        let monitors = scene.monitor_rects();
        self.views.resize(monitors.len(), View::default());
        let decor = decor(&self.marking, self.words.as_ref());
        let words = words::stamp(self.words.as_ref());
        let marks = self.marking.version();
        let selection = self.selected();
        let highlight = match (&self.click, selection) {
            (Some(click), _) => Some(click.window.rect),
            (None, None) => self
                .pointer
                .zip(windows)
                .and_then(|(pointer, windows)| windows.window_at(pointer))
                .map(|listed| listed.rect),
            (None, Some(_)) => None,
        };
        let labelled = selection.or(highlight).and_then(|rect| {
            label_monitor(monitors, rect).map(|monitor| (monitor, self.size_of(rect)))
        });
        let magnified = self.magnified();
        let brush = self.brush();
        let unclipped = unclipped_area(self.marking.markup());
        for (index, (bounds, drawn)) in monitors.iter().zip(self.views.iter_mut()).enumerate() {
            let shown_here = |rect: &Rect| bounds.intersection(rect).is_some();
            let view = View {
                selection: selection.filter(shown_here),
                handles: self.purpose.reshapes(),
                highlight: highlight.filter(shown_here),
                label: labelled
                    .filter(|(monitor, _)| *monitor == index)
                    .map(|(_, size)| size),
                pointer: magnified.filter(|pointer| bounds.contains(*pointer)),
                marks: shows_marks(*bounds, selection, unclipped).then_some(marks),
                words: selection.filter(shown_here).and(words),
                brush: brush.filter(|brush| brush.reaches(*bounds)),
            };
            if *drawn != view || self.live.owed(index) {
                scene.draw_one(index, &view, &decor)?;
                *drawn = view;
                self.live.drawn(index);
            }
        }
        Ok(())
    }

    fn magnified(&self) -> Option<Point> {
        match &self.selection {
            None => self.pointer,
            Some(selection) => selection.focus(),
        }
    }
}

fn confirm(purpose: Purpose, enter: Delivery) -> Action {
    match purpose {
        Purpose::Screenshot | Purpose::Picture => Action::Deliver(enter),
        Purpose::Recording => Action::Record,
    }
}

fn decor<'a>(marking: &'a Marking, words: Option<&'a Words>) -> Decor<'a> {
    Decor {
        words: words::rects(words),
        words_turn: words::turn(words),
        codes: words::code_rects(words),
        words_chosen: words::chosen(words),
        ..marking.decor()
    }
}

fn shows_marks(monitor: Rect, selection: Option<Rect>, unclipped: Option<Rect>) -> bool {
    [selection, unclipped]
        .into_iter()
        .flatten()
        .any(|area| monitor.intersection(&area).is_some())
}

// A selected mark's handles and a typed text's caret are drawn without the selection's clip.
fn unclipped_area(markup: &Markup) -> Option<Rect> {
    let composed = markup.composed().map(|composed| composed.mark);
    [markup.selected(), markup.editing(), composed.as_ref()]
        .into_iter()
        .flatten()
        .map(reach)
        .reduce(|all, area| all.union(&area))
}

fn reach(mark: &Mark) -> Rect {
    let mut by = HANDLES_REACH;
    // A text not measured yet is estimated, and full-width characters run past the estimate.
    if let Shape::Text {
        text, extent: None, ..
    } = &mark.shape
    {
        by = by.saturating_add(shape::text_extent(text, mark.width).0.ceil() as i32);
    }
    let bounds = shape::bounds(mark);
    Rect::new(
        bounds.left.saturating_sub(by),
        bounds.top.saturating_sub(by),
        bounds.right.saturating_add(by),
        bounds.bottom.saturating_add(by),
    )
}

fn label_monitor(monitors: &[Rect], rect: Rect) -> Option<usize> {
    let corner = Point::new(rect.left, rect.top);
    monitors
        .iter()
        .position(|monitor| monitor.contains(corner))
        .or_else(|| {
            monitors
                .iter()
                .position(|monitor| monitor.intersection(&rect).is_some())
        })
}

fn kept_choice(chosen: Option<Chosen>, selected: Option<Rect>, reshaping: bool) -> Option<Chosen> {
    chosen.filter(|chosen| reshaping || selected == Some(chosen.selected))
}

#[cfg(test)]
mod tests {
    use bediz_core::markup::composition::Composition;
    use bediz_core::markup::{Swatch, Tool};

    use super::*;

    const LEFT: Rect = Rect::new(0, 0, 1920, 1080);
    const RIGHT: Rect = Rect::new(1920, 0, 3840, 1080);

    #[test]
    fn marks_are_redrawn_only_on_the_monitors_they_can_show_on() {
        let selection = Some(Rect::new(100, 100, 1800, 900));
        assert!(shows_marks(LEFT, selection, None));
        assert!(!shows_marks(RIGHT, selection, None));
        let mut markup = Markup::default();
        markup.draw(Tool::Line, Point::new(1700, 500), Swatch::Red.colour(), 3.0);
        markup.finish(Point::new(1915, 500), false);
        assert!(shows_marks(RIGHT, selection, unclipped_area(&markup)));
        markup.deselect();
        assert_eq!(unclipped_area(&markup), None);
        assert!(!shows_marks(RIGHT, selection, unclipped_area(&markup)));
    }

    #[test]
    fn a_text_being_composed_reaches_as_far_as_full_width_characters_go() {
        let mut markup = Markup::default();
        markup.draw(Tool::Text, Point::new(1800, 500), Swatch::Red.colour(), 3.0);
        let units: Vec<u16> = "日本語日本語".encode_utf16().collect();
        markup.compose(Composition::from_input_method(
            &units,
            &[],
            &[],
            units.len(),
        ));
        let full_width = 1800 + 6 * shape::text_size(3.0).ceil() as i32;
        let reached = unclipped_area(&markup).map(|area| area.right);
        assert!(reached.is_some_and(|right| right >= full_width));
        assert!(shows_marks(RIGHT, None, unclipped_area(&markup)));
    }

    #[test]
    fn a_clicked_window_lasts_through_a_release_in_place_but_not_a_move_and_back() {
        let window = Listed {
            rect: LEFT,
            handle: HWND::default(),
        };
        let chosen = Some(Chosen {
            window,
            selected: LEFT,
        });
        let moved = Rect::new(1, 0, 1921, 1080);
        assert_eq!(kept_choice(chosen, Some(LEFT), true), chosen);
        assert_eq!(kept_choice(chosen, Some(moved), true), chosen);
        assert_eq!(kept_choice(chosen, Some(LEFT), false), chosen);
        let nudged = kept_choice(chosen, Some(moved), false);
        assert_eq!(nudged, None);
        assert_eq!(kept_choice(nudged, Some(LEFT), false), None);
        assert_eq!(kept_choice(chosen, None, false), None);
    }

    #[test]
    fn only_an_opened_picture_keeps_its_selection_and_shows_it_without_handles() {
        assert!(Purpose::Screenshot.reshapes());
        assert!(Purpose::Recording.reshapes());
        assert!(!Purpose::Picture.reshapes());
    }
}
