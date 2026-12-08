//! Starts a scrolling capture from the selection, follows it on its timer and the pointer over its
//! preview, and ends it with a copy, a save or nothing, as its bar, the shortcut or a stop asks.

use std::sync::Arc;
use std::time::Duration;

use bediz_core::delivery::{Delivery, DeliveryError};
use bediz_core::notice::Notice;
use bediz_core::picture::MOST_PIXELS;
use bediz_core::recording;
use bediz_core::scroll::ScrollStop;
use windows::Win32::Foundation::HWND;

use super::Runtime;
use super::delivery::Origin;
use crate::windows::recording::controls::{Button, Request as BarRequest};
use crate::windows::scrolling::preview::Pointer;
use crate::windows::scrolling::{Next, Request, Scrolling};
use crate::windows::session::Purpose;
use crate::windows::worker::{Pixels, Target};
use crate::windows::{clock, memory};

impl Runtime {
    pub(super) fn capture_scrolling(&mut self, first_capture: Duration) {
        if self.closing() || self.scrolling.is_some() {
            return;
        }
        let (Some(scene), Some(session), Some(texts)) = (
            self.scene.as_mut(),
            self.session.as_ref(),
            self.menu_texts.as_ref(),
        ) else {
            return;
        };
        // Marks stay on the frozen image and would not cover the live page they were drawn over.
        let Some(selection) = session.selected().filter(|_| {
            session.purpose() == Purpose::Screenshot && session.marking().markup().is_empty()
        }) else {
            return;
        };
        let monitors = scene.monitor_rects();
        let Some((monitor, area)) = recording::area_on_one_monitor(selection, monitors) else {
            return;
        };
        let Some(monitor_rect) = monitors.get(monitor).copied() else {
            return;
        };
        let request = Request {
            instance: self.instance,
            previous: session.previous(),
            monitor,
            monitor_rect,
            area,
            texts,
            first_capture,
            most_pixels: most_pixels(),
        };
        let mut notes = Vec::new();
        let started = Scrolling::start(scene, &request, &mut notes);
        self.hide();
        self.emit_notes(notes);
        let scrolling = match started {
            Ok(scrolling) => scrolling,
            Err(error) => {
                self.notify(vec![Notice::CaptureFailed(error.to_string())], area);
                return;
            }
        };
        self.emit_notes(vec![format!(
            "a scrolling capture of a {}x{} area began",
            area.width(),
            area.height()
        )]);
        self.scrolling = Some(scrolling);
    }

    pub(super) fn on_preview_pointer(&mut self, window: HWND, pointer: Pointer) {
        let Some(scrolling) = self.scrolling.as_mut() else {
            return;
        };
        let mut notes = Vec::new();
        scrolling.point(window, pointer, &mut notes);
        self.emit_notes(notes);
    }

    pub(super) fn on_scrolling_bar(&mut self, request: BarRequest) {
        match request {
            BarRequest::Press(Button::Copy) => self.end_scrolling(Some(Delivery::COPY), None),
            BarRequest::Press(Button::Save) => self.end_scrolling(Some(Delivery::SAVE), None),
            BarRequest::Press(Button::Cancel) | BarRequest::Close => self.end_scrolling(None, None),
            BarRequest::Press(_) => {}
        }
    }

    pub(super) fn on_scrolling_tick(&mut self) {
        let (Some(scrolling), Some(scene)) = (self.scrolling.as_mut(), self.scene.as_mut()) else {
            self.end_scrolling(Some(self.enter), Some(ScrollStop::Display));
            return;
        };
        let mut notes = Vec::new();
        let area = scrolling.area();
        let next = scrolling.tick(scene, &mut notes);
        self.emit_notes(notes);
        match next {
            Next::Going => {}
            Next::Stop(stop) => self.end_scrolling(Some(self.enter), Some(stop)),
            Next::Failed(error) => {
                self.end_scrolling(None, None);
                self.notify(vec![Notice::CaptureFailed(error.to_string())], area);
            }
        }
    }

    // A stop keeps what was joined and gives it what Enter does, since the user chose nothing.
    pub(super) fn end_scrolling(&mut self, delivery: Option<Delivery>, stop: Option<ScrollStop>) {
        let Some(scrolling) = self.scrolling.take() else {
            return;
        };
        let mut notes = Vec::new();
        let (image, area, ended) =
            scrolling.finish(self.scene.as_mut(), delivery.is_some(), &mut notes);
        self.emit_notes(notes);
        let told: Vec<Notice> = stop
            .or(ended)
            .map(Notice::ScrollingStopped)
            .into_iter()
            .collect();
        let Some(delivery) = delivery else {
            self.notify(told, area);
            return;
        };
        let read = image.ok_or_else(|| {
            DeliveryError::Unexpected("the scrolling capture could not be put together".to_owned())
        });
        let (width, height) = read
            .as_ref()
            .map_or((area.width(), area.height()), |image| {
                (image.width(), image.height())
            });
        let time = clock::local_time();
        let target = delivery.save.then(|| Target::Folder {
            folder: self.save_folder.clone(),
            stem: self.file_name.stem(&time, width, height),
        });
        let read = read.map(|image| Pixels::Image(Arc::new(image)));
        self.send_job((area, Origin::Region), read, delivery, target, time, told);
    }
}

// Held whole, the joined image keeps to an opened image's pixels and a recording's memory budget.
fn most_pixels() -> u64 {
    let budget = recording::budget(memory::available_physical());
    MOST_PIXELS.min(u64::try_from(budget / 4).unwrap_or(u64::MAX))
}
