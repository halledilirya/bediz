//! What is asked of one pin: its mouse, keys and window events, a press elsewhere, a shortcut
//! pressed on it, its menu, and copying, saving or closing it.

use bediz_core::delivery::{CopyAgain, Delivery, copy_again};
use bediz_core::notice::Notice;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, MSG};

use crate::event::PinAction;
use crate::windows::hotkey;
use crate::windows::menu_capture;
use crate::windows::pin::button::Heard;
use crate::windows::pin::menu::{self, Choice, Place};
use crate::windows::pin::{Asked, Pin, PinEvent};
use crate::windows::recording::Next;
use crate::windows::runtime::Runtime;
use crate::windows::runtime::delivery::Origin;
use crate::windows::window_class;

impl Runtime {
    pub(crate) fn on_pin_input(&mut self, message: &MSG) {
        let window = message.hwnd;
        let Some(id) = self
            .pins
            .id_of(window)
            .or_else(|| self.pins.id_of_button(window))
        else {
            return;
        };
        match self.with_shown_pin(id, |pin, devices| pin.handle(devices, message)) {
            Ok(asked) => self.act_on_pin(id, asked),
            Err(error) => self.pin_trouble(&error),
        }
    }

    pub(crate) fn on_pin_events(&mut self) {
        for (window, event) in window_class::take_pin_events() {
            let Some(id) = self.pins.id_of(window) else {
                continue;
            };
            let done = match event {
                PinEvent::Close => {
                    self.close_pin(id);
                    Ok(())
                }
                PinEvent::Activated(focused) => {
                    let saving = self.asks_to_save(id);
                    let done = self
                        .with_shown_pin(id, |pin, devices| pin.activated(devices, focused, saving));
                    if focused && self.pins.shelf.is_shown(id) {
                        self.keep_frames_on_top();
                    }
                    done
                }
                PinEvent::Rescaled => self.with_shown_pin(id, |pin, devices| pin.rescale(devices)),
                PinEvent::Painted => self.recover_pins().map(drop),
                PinEvent::Left => self.with_shown_pin(id, |pin, _| pin.find_pointer()),
                // Only a step stops its timer, so it reaches the pin without the devices.
                PinEvent::Button(heard @ (Heard::Step | Heard::Checkmark)) => self
                    .pins
                    .find_mut(id)
                    .map_or(Ok(()), |pin| pin.hear_button(heard).map(drop)),
                PinEvent::Button(heard) => self
                    .with_shown_pin(id, |pin, _| pin.hear_button(heard))
                    .map(|asked| self.act_on_pin(id, asked)),
            };
            if let Err(error) = done {
                self.pin_trouble(&error);
            }
        }
    }

    // The bars and pins never take the focus, so the press itself folds the open actions.
    pub(crate) fn fold_pin_rows_from(&mut self, window: HWND) {
        let pressed = self
            .pins
            .id_of(window)
            .or_else(|| self.pins.id_of_button(window));
        let on_bar = self.ready.as_ref().is_some_and(|bar| bar.owns(window))
            || self.markup_bar.as_ref().is_some_and(|bar| bar.owns(window))
            || self
                .recording
                .as_ref()
                .is_some_and(|recording| recording.bar_owns(window));
        if pressed.is_none() && !on_bar {
            return;
        }
        let failed: Vec<_> = self
            .pins
            .pins
            .iter_mut()
            .filter(|pin| Some(pin.id()) != pressed)
            .filter_map(|pin| pin.pressed_elsewhere().err())
            .collect();
        for error in &failed {
            self.pin_trouble(error);
        }
    }

    // The shortcut is taken from every window, a pin too, so on the pin in front it acts as its key.
    pub(crate) fn press_in_pin(&mut self, keys: LPARAM) -> bool {
        let press = hotkey::as_key_press(keys);
        if !Pin::takes(press) {
            return false;
        }
        let front = unsafe { GetForegroundWindow() };
        let Some(id) = self.pins.id_of(front) else {
            return false;
        };
        if !self.pins.shelf.is_shown(id) {
            return false;
        }
        match self.with_shown_pin(id, |pin, devices| pin.press(devices, press)) {
            Ok(asked) => self.act_on_pin(id, asked),
            Err(error) => self.pin_trouble(&error),
        }
        true
    }

    fn act_on_pin(&mut self, id: u64, asked: Asked) {
        match asked {
            Asked::Nothing => {}
            Asked::Close => self.close_pin(id),
            Asked::Copy => self.deliver_pin(id, Delivery::COPY),
            Asked::Save => self.deliver_pin(id, Delivery::SAVE),
            Asked::SaveAs => {
                if let Some(pin) = self.pins.find(id) {
                    let (near, pixels, size) = (pin.rect(), pin.pixels(), pin.size());
                    self.save_pin_as(id, near, pixels, size);
                }
            }
            Asked::Menu(place) => self.open_pin_menu(id, place),
            Asked::Row => self.open_pin_row(id),
        }
    }

    pub(crate) fn saved_pin(&mut self, id: u64) {
        if let Err(error) = self.with_shown_pin(id, |pin, _| pin.saved()) {
            self.pin_trouble(&error);
        }
    }

    pub(crate) fn shown_pin_window(&self, id: u64) -> Option<HWND> {
        self.pins
            .find(id)
            .filter(|_| self.pins.shelf.is_shown(id))
            .map(Pin::window)
    }

    fn close_pin(&mut self, id: u64) {
        let changes = self.pins.shelf.close(id);
        self.apply_pins(changes);
    }

    fn deliver_pin(&mut self, id: u64, delivery: Delivery) {
        let Some(pin) = self.pins.find(id) else {
            return;
        };
        let (near, pixels, size) = (pin.rect(), pin.pixels(), pin.size());
        let just_done = pin.just_done(delivery);
        let origin = Origin::Pin(id);
        if delivery != Delivery::COPY {
            // A save under way or just done takes no second press, so quick clicks make one file.
            if !just_done && !self.saving(origin) {
                self.deliver_pixels(id, near, pixels, size, delivery);
            }
            return;
        }
        let held = self.holds_pin_copy(id);
        match copy_again(self.copying(origin), &self.copies, held, just_done) {
            CopyAgain::Make => self.deliver_pixels(id, near, pixels, size, delivery),
            // Its last copy is still on the clipboard, and another would repeat it in the history.
            CopyAgain::Confirm => {
                self.notify(vec![Notice::Copied], near);
                self.pin_delivered(id, Delivery::COPY);
            }
            CopyAgain::Leave => {}
        }
    }

    pub(crate) fn pin_delivered(&mut self, id: u64, done: Delivery) {
        if !self.pins.shelf.is_shown(id) {
            return;
        }
        let checked = self
            .pins
            .find_mut(id)
            .map_or(Ok(()), |pin| pin.delivered(done));
        if let Err(error) = checked {
            self.pin_trouble(&error);
        }
    }

    fn open_pin_menu(&mut self, id: u64, place: Place) {
        let pressed = matches!(place, Place::Beside(_));
        if pressed {
            self.hold_pin_menu(id, true);
        }
        let chosen = self.choose_on_pin(id, place);
        if pressed {
            self.hold_pin_menu(id, false);
        }
        let Some(chosen) = chosen else {
            return;
        };
        let changed = match chosen {
            Choice::Copy => {
                self.act_on_pin(id, Asked::Copy);
                Ok(())
            }
            Choice::Save => {
                self.act_on_pin(id, Asked::Save);
                Ok(())
            }
            Choice::SaveAs => {
                self.act_on_pin(id, Asked::SaveAs);
                Ok(())
            }
            Choice::ZoomIn => {
                self.with_shown_pin(id, |pin, devices| pin.zoom(devices, 1, false, None))
            }
            Choice::ZoomOut => {
                self.with_shown_pin(id, |pin, devices| pin.zoom(devices, -1, false, None))
            }
            Choice::ActualSize => self.with_shown_pin(id, Pin::show_actual_size),
            Choice::Fill => self.with_shown_pin(id, Pin::fill),
            Choice::Opacity(percent) => self.with_shown_pin(id, |pin, devices| {
                pin.change_look(devices, pin.look().with_opacity(percent), None)
            }),
            Choice::Close => {
                self.close_pin(id);
                Ok(())
            }
            Choice::HideAll => {
                let changes = self.pins.shelf.hide_all();
                self.apply_pins(changes);
                Ok(())
            }
            Choice::CloseAll => {
                self.on_pin_action(PinAction::CloseAll);
                Ok(())
            }
        };
        if let Err(error) = changed {
            self.pin_trouble(&error);
        }
    }

    // The pin takes the focus first, so a click elsewhere closes the actions as it would a menu.
    fn open_pin_row(&mut self, id: u64) {
        let Some(texts) = self.menu_texts.as_ref() else {
            return;
        };
        let (names, right_to_left) = (Pin::action_names(texts), texts.right_to_left);
        let instance = self.instance;
        let opened = self.with_shown_pin(id, |pin, _| {
            pin.focus();
            pin.open_row(instance, &names, right_to_left)
        });
        if let Err(error) = opened {
            self.pin_trouble(&error);
        }
    }

    fn hold_pin_menu(&mut self, id: u64, open: bool) {
        if let Err(error) = self.with_shown_pin(id, |pin, _| pin.hold_menu(open)) {
            self.pin_trouble(&error);
        }
    }

    fn choose_on_pin(&mut self, id: u64, place: Place) -> Option<Choice> {
        let (Some(texts), Some(pin)) = (self.menu_texts.as_ref(), self.pins.find(id)) else {
            return None;
        };
        let kept_out = !self.pins.in_captures;
        let choose = || menu_capture::kept_out_while(kept_out, || menu::choose(pin, place, texts));
        let mut notes = Vec::new();
        let held = match (self.recording.as_mut(), self.scene.as_mut()) {
            (Some(recording), Some(scene)) => recording.record_while(scene, &mut notes, choose),
            _ => Ok((choose(), Next::Going)),
        };
        let ((chosen, note), next) = match held {
            Ok(held) => held,
            Err(error) => {
                self.emit_notes(vec![format!(
                    "the pin's menu was not opened, as it would hold up the recording: {error}"
                )]);
                return None;
            }
        };
        notes.extend(note);
        self.emit_notes(notes);
        if let Next::Stop(stop) = next {
            self.stop_recording(stop);
        }
        chosen.unwrap_or_else(|error| {
            self.pin_trouble(&error);
            None
        })
    }
}
