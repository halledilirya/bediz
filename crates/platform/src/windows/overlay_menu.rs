//! The overlay's menus, from parts a pin's menu shares: the context menu that copies, saves,
//! pins, records or scrolls the selection, copies its text, sets how its lines or a clicked window
//! come out, copies a colour, picks the whole monitor or last region or cancels; and marks' colour.

use bediz_core::delivery::Delivery;
use bediz_core::geometry::{Point, Rect};
use bediz_core::markup::Swatch;
use bediz_core::ocr::Layout;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, SetMenuDefaultItem, TPM_LAYOUTRTL, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_VERTICAL, TPMPARAMS, TRACK_POPUP_MENU_FLAGS,
    TrackPopupMenuEx,
};
use windows::core::{PCWSTR, Result};

use crate::event::MenuTexts;

const COPY_AND_SAVE: usize = 1;
const COPY: usize = 2;
const SAVE: usize = 3;
const COPY_COLOUR: usize = 4;
const WHOLE_MONITOR: usize = 5;
const LAST_REGION: usize = 6;
const CANCEL: usize = 7;
const SAVE_AS: usize = 8;
const RECORD: usize = 9;
const READ_TEXT: usize = 10;
const COPY_WORDS: usize = 11;
const JOIN_LINES: usize = 12;
const KEEP_INDENTATION: usize = 13;
const PIN: usize = 14;
const TRANSPARENT_BACKGROUND: usize = 15;
const WINDOW_SHADOW: usize = 16;
const SCROLL: usize = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Deliver(Delivery),
    SaveAs,
    Pin,
    ReadText,
    CopyWords,
    Layout(Layout),
    WindowTransparency(bool),
    WindowShadow(bool),
    Record,
    Scroll,
    CopyColour,
    WholeMonitor,
    LastRegion,
    Cancel,
}

pub struct Offer {
    pub selected: bool,
    pub last_region: bool,
    pub enter: Delivery,
    pub recording: bool,
    pub picture: bool,
    pub marked: bool,
    pub words: Option<Layout>,
    pub window_transparency: Option<bool>,
    pub window_shadow: Option<bool>,
}

pub(super) struct OwnedMenu(HMENU);

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

impl OwnedMenu {
    pub(super) fn popup() -> Result<Self> {
        Ok(Self(unsafe { CreatePopupMenu() }?))
    }

    // A submenu is destroyed with the menu it is put in, so it is no longer owned on its own.
    pub(super) fn put_in(self, menu: &OwnedMenu, text: &str) -> Result<()> {
        let label: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let submenu = std::mem::ManuallyDrop::new(self);
        let put = unsafe {
            AppendMenuW(
                menu.0,
                MF_STRING | MF_POPUP,
                submenu.0.0 as usize,
                PCWSTR(label.as_ptr()),
            )
        };
        if put.is_err() {
            let _ = unsafe { DestroyMenu(submenu.0) };
        }
        put
    }

    pub(super) fn track(&self, owner: HWND, at: Point, right_to_left: bool) -> i32 {
        let flags = flags(right_to_left);
        unsafe { TrackPopupMenuEx(self.0, flags.0, at.x, at.y, owner, None) }.0
    }

    // Kept off the button, a menu with no room below it goes above it rather than beside it.
    pub(super) fn track_beside(&self, owner: HWND, button: Rect, right_to_left: bool) -> i32 {
        let x = if right_to_left {
            button.right
        } else {
            button.left
        };
        let params = TPMPARAMS {
            cbSize: size_of::<TPMPARAMS>() as u32,
            rcExclude: RECT {
                left: button.left,
                top: button.top,
                right: button.right,
                bottom: button.bottom,
            },
        };
        let flags = flags(right_to_left) | TPM_VERTICAL;
        unsafe {
            TrackPopupMenuEx(
                self.0,
                flags.0,
                x,
                button.bottom,
                owner,
                Some(&raw const params),
            )
        }
        .0
    }

    pub(super) fn item(&self, id: usize, text: &str, key: &str, enabled: bool) -> Result<()> {
        self.add(id, &label(text, key), enabled, false)
    }

    pub(super) fn add(&self, id: usize, label: &str, enabled: bool, checked: bool) -> Result<()> {
        let label: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        let mut flags = MF_STRING;
        if !enabled {
            flags |= MF_GRAYED;
        }
        if checked {
            flags |= MF_CHECKED;
        }
        unsafe { AppendMenuW(self.0, flags, id, PCWSTR(label.as_ptr())) }
    }

    pub(super) fn separator(&self) -> Result<()> {
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, PCWSTR::null()) }
    }
}

pub fn choose(owner: HWND, at: Point, texts: &MenuTexts, offer: &Offer) -> Result<Option<Choice>> {
    let menu = OwnedMenu::popup()?;
    if offer.recording {
        menu.item(RECORD, &texts.record, "Enter", offer.selected)?;
        if offer.selected {
            unsafe { SetMenuDefaultItem(menu.0, RECORD as u32, 0) }?;
        }
        menu.separator()?;
    } else if offer.selected {
        let key = |delivery: Delivery, own: &'static str| {
            if delivery == offer.enter {
                "Enter"
            } else {
                own
            }
        };
        let copy_key = if offer.words.is_some() { "" } else { "Ctrl+C" };
        for delivery in in_order(offer.enter) {
            let (text, own) = match item_for(delivery) {
                COPY => (&texts.copy, copy_key),
                SAVE => (&texts.save, "Ctrl+S"),
                _ => (&texts.copy_and_save, ""),
            };
            menu.item(item_for(delivery), text, key(delivery, own), true)?;
        }
        menu.item(SAVE_AS, &texts.save_as, "Ctrl+Shift+S", true)?;
        menu.item(PIN, &texts.pin, "F3", true)?;
        match offer.words {
            Some(layout) => {
                menu.separator()?;
                menu.item(COPY_WORDS, &texts.read_text, "Ctrl+C", true)?;
                menu.add(JOIN_LINES, &texts.join_lines, true, layout.join_lines)?;
                menu.add(
                    KEEP_INDENTATION,
                    &texts.keep_indentation,
                    !layout.join_lines,
                    layout.keep_indentation,
                )?;
            }
            None => menu.item(READ_TEXT, &texts.read_text, "O", true)?,
        }
        if let Some(transparent) = offer.window_transparency {
            menu.separator()?;
            let text = &texts.transparent_background;
            menu.add(TRANSPARENT_BACKGROUND, text, true, transparent)?;
            if let Some(shadow) = offer.window_shadow {
                menu.add(WINDOW_SHADOW, &texts.window_shadow, true, shadow)?;
            }
        }
        menu.separator()?;
        if !offer.picture {
            menu.item(RECORD, &texts.record, "", true)?;
            menu.item(SCROLL, &texts.scroll_capture, "", !offer.marked)?;
            menu.separator()?;
        }
        unsafe { SetMenuDefaultItem(menu.0, item_for(offer.enter) as u32, 0) }?;
    }
    if !offer.recording {
        menu.item(COPY_COLOUR, &texts.copy_colour, "C", true)?;
    }
    if !offer.picture {
        let key = if offer.words.is_some() { "" } else { "Ctrl+A" };
        menu.item(WHOLE_MONITOR, &texts.whole_monitor, key, true)?;
        menu.item(LAST_REGION, &texts.last_region, "R", offer.last_region)?;
    }
    menu.separator()?;
    menu.item(CANCEL, &texts.cancel, "Esc", true)?;
    let chosen = menu.track(owner, at, texts.right_to_left);
    let shown = Shown {
        layout: offer.words.unwrap_or_default(),
        transparent: offer.window_transparency.unwrap_or_default(),
        shadow: offer.window_shadow.unwrap_or_default(),
    };
    Ok(choice(chosen, shown))
}

#[derive(Clone, Copy, Default)]
struct Shown {
    layout: Layout,
    transparent: bool,
    shadow: bool,
}

// Windows puts the default command first, so the action Enter does leads and the rest keep order.
fn in_order(enter: Delivery) -> [Delivery; 3] {
    match enter {
        Delivery::COPY => [Delivery::COPY, Delivery::COPY_AND_SAVE, Delivery::SAVE],
        Delivery::SAVE => [Delivery::SAVE, Delivery::COPY_AND_SAVE, Delivery::COPY],
        _ => [Delivery::COPY_AND_SAVE, Delivery::COPY, Delivery::SAVE],
    }
}

pub fn choose_colour(
    owner: HWND,
    at: Point,
    texts: &MenuTexts,
    current: Swatch,
) -> Result<Option<Swatch>> {
    let menu = OwnedMenu::popup()?;
    for (index, swatch) in Swatch::ALL.into_iter().enumerate() {
        let label: Vec<u16> = texts
            .markup
            .swatch(swatch)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let flags = if swatch == current {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        unsafe { AppendMenuW(menu.0, flags, index + 1, PCWSTR(label.as_ptr())) }?;
    }
    Ok(swatch_for(menu.track(owner, at, texts.right_to_left)))
}

fn swatch_for(id: i32) -> Option<Swatch> {
    let index = usize::try_from(id).ok()?.checked_sub(1)?;
    Swatch::ALL.get(index).copied()
}

fn flags(right_to_left: bool) -> TRACK_POPUP_MENU_FLAGS {
    let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY;
    if right_to_left {
        flags | TPM_LAYOUTRTL | TPM_RIGHTALIGN
    } else {
        flags
    }
}

fn label(text: &str, key: &str) -> String {
    if key.is_empty() {
        text.to_owned()
    } else {
        format!("{text}\t{key}")
    }
}

fn item_for(delivery: Delivery) -> usize {
    match delivery {
        Delivery::COPY => COPY,
        Delivery::SAVE => SAVE,
        _ => COPY_AND_SAVE,
    }
}

fn choice(id: i32, shown: Shown) -> Option<Choice> {
    let layout = shown.layout;
    match usize::try_from(id).ok()? {
        COPY_AND_SAVE => Some(Choice::Deliver(Delivery::COPY_AND_SAVE)),
        COPY => Some(Choice::Deliver(Delivery::COPY)),
        SAVE => Some(Choice::Deliver(Delivery::SAVE)),
        SAVE_AS => Some(Choice::SaveAs),
        PIN => Some(Choice::Pin),
        READ_TEXT => Some(Choice::ReadText),
        COPY_WORDS => Some(Choice::CopyWords),
        JOIN_LINES => Some(Choice::Layout(Layout {
            join_lines: !layout.join_lines,
            ..layout
        })),
        KEEP_INDENTATION => Some(Choice::Layout(Layout {
            keep_indentation: !layout.keep_indentation,
            ..layout
        })),
        TRANSPARENT_BACKGROUND => Some(Choice::WindowTransparency(!shown.transparent)),
        WINDOW_SHADOW => Some(Choice::WindowShadow(!shown.shadow)),
        RECORD => Some(Choice::Record),
        SCROLL => Some(Choice::Scroll),
        COPY_COLOUR => Some(Choice::CopyColour),
        WHOLE_MONITOR => Some(Choice::WholeMonitor),
        LAST_REGION => Some(Choice::LastRegion),
        CANCEL => Some(Choice::Cancel),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_menu_chooses_nothing() {
        assert_eq!(choice(0, Shown::default()), None);
        assert_eq!(choice(-1, Shown::default()), None);
        assert_eq!(swatch_for(0), None);
        assert_eq!(swatch_for(-1), None);
    }

    #[test]
    fn every_colour_item_maps_to_its_swatch() {
        for (index, swatch) in Swatch::ALL.into_iter().enumerate() {
            assert_eq!(swatch_for(index as i32 + 1), Some(swatch));
        }
        assert_eq!(swatch_for(Swatch::ALL.len() as i32 + 1), None);
    }

    #[test]
    fn the_item_enter_does_is_the_default() {
        assert_eq!(item_for(Delivery::COPY_AND_SAVE), COPY_AND_SAVE);
        assert_eq!(item_for(Delivery::COPY), COPY);
        assert_eq!(item_for(Delivery::SAVE), SAVE);
    }

    #[test]
    fn the_action_enter_does_comes_first_and_the_others_keep_their_order() {
        let (both, copy, save) = (Delivery::COPY_AND_SAVE, Delivery::COPY, Delivery::SAVE);
        assert_eq!(in_order(both), [both, copy, save]);
        assert_eq!(in_order(copy), [copy, both, save]);
        assert_eq!(in_order(save), [save, both, copy]);
    }

    #[test]
    fn the_transparent_background_item_turns_the_setting_over() {
        let shown = |transparent: bool| Shown {
            transparent,
            ..Shown::default()
        };
        let item = TRANSPARENT_BACKGROUND as i32;
        assert_eq!(
            choice(item, shown(true)),
            Some(Choice::WindowTransparency(false))
        );
        assert_eq!(
            choice(item, shown(false)),
            Some(Choice::WindowTransparency(true))
        );
    }

    #[test]
    fn the_window_shadow_item_turns_its_own_setting_over() {
        let shown = |shadow: bool| Shown {
            transparent: true,
            shadow,
            ..Shown::default()
        };
        let item = WINDOW_SHADOW as i32;
        assert_eq!(choice(item, shown(true)), Some(Choice::WindowShadow(false)));
        assert_eq!(choice(item, shown(false)), Some(Choice::WindowShadow(true)));
    }

    #[test]
    fn an_item_without_a_key_shows_no_tab() {
        assert_eq!(label("Copy", "Ctrl+C"), "Copy\tCtrl+C");
        assert_eq!(label("Copy and save", ""), "Copy and save");
    }

    #[test]
    fn a_right_to_left_menu_is_mirrored_and_opens_to_the_left() {
        let mirrored = TPM_LAYOUTRTL | TPM_RIGHTALIGN;
        assert_eq!(flags(false).0 & mirrored.0, 0);
        assert_eq!(flags(true).0 & mirrored.0, mirrored.0);
        assert_eq!(flags(true).0 & !mirrored.0, flags(false).0);
    }

    #[test]
    fn every_item_maps_to_its_choice() {
        let chosen = |id: usize| choice(id as i32, Shown::default());
        assert_eq!(chosen(COPY), Some(Choice::Deliver(Delivery::COPY)));
        assert_eq!(chosen(LAST_REGION), Some(Choice::LastRegion));
        assert_eq!(chosen(CANCEL), Some(Choice::Cancel));
        assert_eq!(chosen(RECORD), Some(Choice::Record));
        assert_eq!(chosen(SCROLL), Some(Choice::Scroll));
        assert_eq!(chosen(PIN), Some(Choice::Pin));
        assert_eq!(chosen(READ_TEXT), Some(Choice::ReadText));
        assert_eq!(chosen(COPY_WORDS), Some(Choice::CopyWords));
    }

    #[test]
    fn a_line_switch_turns_its_own_setting_over_and_keeps_the_other() {
        let joined = Layout {
            join_lines: true,
            keep_indentation: true,
        };
        let shown = Shown {
            layout: joined,
            ..Shown::default()
        };
        assert_eq!(
            choice(JOIN_LINES as i32, shown),
            Some(Choice::Layout(Layout {
                join_lines: false,
                keep_indentation: true,
            }))
        );
        assert_eq!(
            choice(KEEP_INDENTATION as i32, Shown::default()),
            Some(Choice::Layout(Layout {
                join_lines: false,
                keep_indentation: true,
            }))
        );
    }
}
