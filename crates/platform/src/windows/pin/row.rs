//! A pin's frequent actions: when its button shows and how faintly, what the pointer is on, the
//! copy, save, close and more that it unfolds and folds back at a steady speed, and what is chosen.

use std::time::Instant;

use bediz_core::geometry::Point;
use bediz_core::pin::button::{self, ACTIONS, Action, Layout, Look, Part};
use windows::Win32::Foundation::{HINSTANCE, POINT};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WindowFromPoint,
};
use windows::core::{BOOL, Result};

use super::button::{Chip, Heard, State};
use super::menu::Place;
use super::tips::Tips;
use super::{Asked, Pin, bounds_of};
use crate::event::MenuTexts;
use crate::windows::monitor::{Monitor, scale_of};
use crate::windows::window_class;

const MORE: u16 = 0xE712;

pub struct Row {
    tips: Option<Tips>,
    from: f32,
    since: Instant,
    opening: bool,
}

impl Row {
    fn shown(&self, now: Instant) -> f32 {
        button::unfolded(
            self.from,
            now.saturating_duration_since(self.since),
            self.opening,
        )
    }

    fn moving(&self, now: Instant) -> bool {
        let shown = self.shown(now);
        if self.opening {
            shown < 1.0
        } else {
            shown > 0.0
        }
    }
}

impl Pin {
    pub fn action_names(texts: &MenuTexts) -> Vec<String> {
        ACTIONS
            .iter()
            .map(|action| match action {
                Action::Copy => texts.copy.clone(),
                Action::Save => texts.save.clone(),
                Action::Close => texts.pins.close.clone(),
                Action::More => texts.pins.more.clone(),
            })
            .collect()
    }

    pub fn point(&mut self) -> Result<()> {
        window_class::hear_leave(self.window.0);
        if self.reasons.pointed && !self.reasons.on_button && self.hovered.is_none() {
            return Ok(());
        }
        self.pointing(None, true)
    }

    // A leave may come before the move onto the other window, so the pointer is looked for.
    pub fn find_pointer(&mut self) -> Result<()> {
        let mut at = POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_err() {
            return self.pointing(None, false);
        }
        let under = unsafe { WindowFromPoint(at) };
        if under == self.window.0 {
            return self.pointing(None, true);
        }
        let part = if under == self.button.window() {
            self.layout()
                .part_at(Point::new(at.x, at.y), self.shown_now())
        } else {
            None
        };
        self.pointing(part, false)
    }

    pub fn hear_button(&mut self, heard: Heard) -> Result<Asked> {
        match heard {
            // A press holds the pointer, so the button hears it over the pin as well.
            Heard::Moved(at) => {
                let part = self.layout().part_at(at, self.shown_now());
                self.pointing(part, self.rect().contains(at))?;
            }
            Heard::Left => self.find_pointer()?,
            // Actions folding back were put away, so a press on one is not taken.
            Heard::Pressed(at) => {
                let unfolding = self.unfolding();
                let part = self.layout().part_at(at, self.shown_now());
                self.pressed = part.filter(|part| match part {
                    Part::Button => true,
                    Part::Action(_) => unfolding,
                    Part::Gap => false,
                });
            }
            // A click that closed the menu was the menu's, so only a press on the button counts.
            Heard::Released(at) => {
                let layout = self.layout();
                let shown = self.shown_now();
                let clicked = self
                    .pressed
                    .take()
                    .filter(|part| layout.part_at(at, shown) == Some(*part));
                return Ok(match clicked {
                    Some(Part::Button) if !self.unfolding() => Asked::Row,
                    Some(Part::Button) => {
                        self.close_row();
                        Asked::Nothing
                    }
                    Some(Part::Action(action)) => asked(&layout, action),
                    Some(Part::Gap) | None => Asked::Nothing,
                });
            }
            // Heard after the release is acted on, so a failed redraw never loses the click.
            Heard::Lost => {
                self.pressed = None;
                self.find_pointer()?;
            }
            Heard::Menu => {
                let layout = self.layout();
                let beside = if self.unfolding() {
                    self.unfold_fully();
                    layout.at(Action::More)
                } else {
                    self.drop_row();
                    layout.button
                };
                self.place_button()?;
                return Ok(Asked::Menu(Place::Beside(beside)));
            }
            Heard::Step => {
                self.step_row();
                self.place_button()?;
            }
            Heard::Checkmark => {
                self.step_checks();
                self.place_button()?;
            }
        }
        Ok(Asked::Nothing)
    }

    pub fn hold_menu(&mut self, open: bool) -> Result<()> {
        self.reasons.open = open || self.unfolding();
        self.hold_row(open);
        if open {
            return self.place_button();
        }
        // The menu gave the pin the focus, whose message is heard only after this one.
        self.reasons.focused = unsafe { GetForegroundWindow() } == self.window.0;
        self.find_pointer()
    }

    pub fn open_row(
        &mut self,
        instance: HINSTANCE,
        names: &[String],
        right_to_left: bool,
    ) -> Result<()> {
        let now = Instant::now();
        let from = if animates() && self.button.start_unfolding() {
            self.row.as_ref().map_or(0.0, |row| row.shown(now))
        } else {
            self.button.stop_unfolding();
            1.0
        };
        let tips = Tips::create(instance, self.button.window(), right_to_left, names).ok();
        self.row = Some(Row {
            tips,
            from,
            since: now,
            opening: true,
        });
        self.reasons.open = true;
        self.place_button()
    }

    pub(super) fn unfolding(&self) -> bool {
        self.row.as_ref().is_some_and(|row| row.opening)
    }

    pub(super) fn close_row(&mut self) {
        if !self.unfolding() {
            return;
        }
        let now = Instant::now();
        let from = self.row.as_ref().map_or(0.0, |row| row.shown(now));
        if animates() && self.button.start_unfolding() {
            self.row = Some(Row {
                tips: None,
                from,
                since: now,
                opening: false,
            });
            self.reasons.open = false;
        } else {
            self.drop_row();
        }
    }

    pub(super) fn drop_row(&mut self) {
        self.row = None;
        self.button.stop_unfolding();
        self.reasons.open = false;
    }

    // The actions never take the focus, so losing it to anything but Save as is a click elsewhere.
    pub(super) fn follow_focus(&mut self, focused: bool, saving: bool) {
        if !focused && !saving {
            self.close_row();
        }
    }

    pub fn pressed_elsewhere(&mut self) -> Result<()> {
        if !self.unfolding() {
            return Ok(());
        }
        self.close_row();
        self.place_button()
    }

    // The dialog gives the focus back as it closes, unless something else took it meanwhile.
    pub fn saved(&mut self) -> Result<()> {
        if unsafe { GetForegroundWindow() } == self.window.0 {
            return Ok(());
        }
        self.close_row();
        self.place_button()
    }

    pub(super) fn place_button(&self) -> Result<()> {
        // Actions folding back stay in sight until they are in, whatever ended them.
        let look = match (self.reasons.look(), self.row.is_some()) {
            (None | Some(Look::Faint), true) => Some(Look::Shown),
            (look, _) => look,
        };
        let Some(look) = look.filter(|_| self.on_screen) else {
            self.button.hide();
            return Ok(());
        };
        let layout = self.layout();
        let state = |part: Part| {
            if self.hovered == Some(part) {
                State::Pointed
            } else {
                State::Resting
            }
        };
        let mut chips = vec![Chip {
            at: layout.button,
            glyph: MORE,
            state: if look == Look::Open {
                State::Pressed
            } else {
                state(Part::Button)
            },
            checked: 0,
        }];
        if self.row.is_some() {
            chips.extend(
                ACTIONS
                    .into_iter()
                    .zip(layout.actions)
                    .map(|(action, at)| Chip {
                        at,
                        glyph: glyph(action),
                        state: state(Part::Action(action)),
                        checked: self.checked(action),
                    }),
            );
        }
        let window = layout.revealed(self.shown_now());
        self.button.show(look, window, &chips)?;
        if let Some(tips) = self.row.as_ref().and_then(|row| row.tips.as_ref()) {
            let placed = layout
                .actions
                .map(|at| at.translated(-window.left, -window.top));
            tips.place(&placed);
        }
        Ok(())
    }

    fn pointing(&mut self, part: Option<Part>, on_pin: bool) -> Result<()> {
        self.reasons.pointed = on_pin || part == Some(Part::Gap);
        self.reasons.on_button = matches!(part, Some(Part::Button | Part::Action(_)));
        self.hovered = part.filter(|part| *part != Part::Gap);
        self.place_button()
    }

    // A menu holds the thread, so the actions wait where they are and go on once it closes.
    fn hold_row(&mut self, held: bool) {
        let now = Instant::now();
        let Some(row) = &mut self.row else {
            return;
        };
        if held {
            row.from = row.shown(now);
            row.since = now;
            self.button.stop_unfolding();
            return;
        }
        row.since = now;
        if row.moving(now) {
            self.button.start_unfolding();
        } else {
            self.step_row();
        }
    }

    fn unfold_fully(&mut self) {
        if let Some(row) = &mut self.row {
            row.from = 1.0;
            row.since = Instant::now();
        }
    }

    fn step_row(&mut self) {
        let Some(row) = &self.row else {
            self.button.stop_unfolding();
            return;
        };
        if row.moving(Instant::now()) {
            return;
        }
        let folded = !row.opening;
        self.button.stop_unfolding();
        if folded {
            self.row = None;
        }
    }

    fn shown_now(&self) -> f32 {
        self.row
            .as_ref()
            .map_or(0.0, |row| row.shown(Instant::now()))
    }

    // The taskbar may cover the monitor's edge, so the button and actions keep to the work area.
    fn layout(&self) -> Layout {
        let scale = scale_of(unsafe { GetDpiForWindow(self.window.0) });
        let monitor = Monitor::of(self.window.0);
        let room = monitor.work().unwrap_or_else(|| bounds_of(monitor));
        button::lay_out(self.rect(), scale, room)
    }
}

// The actions stay out after one is chosen, as a toolbar's do, until folded away on purpose.
fn asked(layout: &Layout, action: Action) -> Asked {
    match action {
        Action::Copy => Asked::Copy,
        Action::Save => Asked::Save,
        Action::Close => Asked::Close,
        Action::More => Asked::Menu(Place::Beside(layout.at(Action::More))),
    }
}

fn glyph(action: Action) -> u16 {
    match action {
        Action::Copy => 0xE8C8,
        Action::Save => 0xE74E,
        Action::Close => 0xE711,
        Action::More => 0xE700,
    }
}

// Windows' Animation effects setting, which the actions follow as Windows' own controls do.
pub(super) fn animates() -> bool {
    let mut on = BOOL::default();
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && on.as_bool()
}
