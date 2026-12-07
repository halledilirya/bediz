//! Copies and saves a selection, a pin or a scrolling capture through the worker thread, keeps a
//! report for each until both have ended, and saves what was accepted before a quit.

use std::sync::Arc;

use bediz_core::delivery::{Delivery, DeliveryError, Report, SaveError};
use bediz_core::file_name::LocalTime;
use bediz_core::geometry::Rect;
use bediz_core::image::Image;
use bediz_core::notice::Notice;

use super::Runtime;
use super::copies::Copied;
use crate::event::Event;
use crate::windows::clock;
use crate::windows::marking::Cut;
use crate::windows::save;
use crate::windows::session::Purpose;
use crate::windows::worker::{self, Job, Outcome, Pixels, Target, Worker};

pub(super) struct Tracked {
    job: u64,
    near: Rect,
    origin: Origin,
    ticket: Option<u64>,
    report: Report,
    told: Vec<Notice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Region,
    Picture,
    Pin(u64),
}

impl Runtime {
    pub(super) fn deliver(&mut self, delivery: Delivery) {
        let Some((rect, read)) = self.read_output() else {
            return;
        };
        let (origin, shadow) = (self.origin(), self.shadow(rect));
        let time = clock::local_time();
        // A large window's shadow takes a while to draw, so the overlay goes first.
        self.hide();
        let read = read.map(|image| self.cast_shadow(image, shadow));
        let (width, height) = size_of(&read, rect);
        let target = delivery.save.then(|| Target::Folder {
            folder: self.save_folder.clone(),
            stem: self.file_name.stem(&time, width, height),
        });
        let read = read.map(|image| Pixels::Image(Arc::new(image)));
        self.send_job((rect, origin), read, delivery, target, time, Vec::new());
    }

    pub(super) fn deliver_pixels(
        &mut self,
        pin: u64,
        near: Rect,
        pixels: Pixels,
        (width, height): (u32, u32),
        delivery: Delivery,
    ) {
        let time = clock::local_time();
        let target = delivery.save.then(|| Target::Folder {
            folder: self.save_folder.clone(),
            stem: self.file_name.stem(&time, width, height),
        });
        self.send_job(
            (near, Origin::Pin(pin)),
            Ok(pixels),
            delivery,
            target,
            time,
            Vec::new(),
        );
    }

    // An opened picture is shown wherever it fits, so where it lay is no region to select again.
    pub(super) fn origin(&self) -> Origin {
        let region = self
            .session
            .as_ref()
            .is_some_and(|session| session.purpose() != Purpose::Picture);
        if region {
            Origin::Region
        } else {
            Origin::Picture
        }
    }

    pub(super) fn forget(&mut self, job: u64) {
        self.reports.retain(|tracked| tracked.job != job);
    }

    pub(super) fn origin_of(&self, job: u64) -> Option<(Rect, Origin)> {
        self.reports
            .iter()
            .find(|tracked| tracked.job == job)
            .map(|tracked| (tracked.near, tracked.origin))
    }

    pub(super) fn read_selection(&self) -> Option<(Rect, Result<Image, DeliveryError>)> {
        self.read_selection_as(false)
    }

    // Reading text needs no outline, so only what is copied, saved or pinned waits for the frame.
    pub(super) fn read_output(&mut self) -> Option<(Rect, Result<Image, DeliveryError>)> {
        self.settle_window_frame();
        self.read_selection_as(true)
    }

    fn read_selection_as(&self, shaped: bool) -> Option<(Rect, Result<Image, DeliveryError>)> {
        let session = self.session.as_ref()?;
        let rect = session.selected()?;
        let Some(scene) = self.scene.as_ref() else {
            let error = DeliveryError::Unexpected("no display is ready".to_owned());
            return Some((rect, Err(error)));
        };
        let read = match session.picture() {
            Some(picture) => {
                session
                    .marking()
                    .compose(picture.image.clone(), picture.shown, scene, None)
            }
            None => scene.read(rect).and_then(|image| {
                if !(shaped && self.shapes_window()) {
                    return session.marking().compose(image, rect, scene, None);
                }
                let shape = |image, area| self.shape_window(image, area);
                let leaves_alone = |area| self.window_leaves_alone(area);
                let cut = Cut {
                    shape: &shape,
                    leaves_alone: &leaves_alone,
                };
                session
                    .marking()
                    .compose(shape(image, rect), rect, scene, Some(&cut))
            }),
        };
        Some((
            rect,
            read.map_err(|error| DeliveryError::Unexpected(error.to_string())),
        ))
    }

    pub(super) fn send_job(
        &mut self,
        (rect, origin): (Rect, Origin),
        read: Result<Pixels, DeliveryError>,
        delivery: Delivery,
        save: Option<Target>,
        time: LocalTime,
        told: Vec<Notice>,
    ) {
        self.deliveries = self.deliveries.wrapping_add(1);
        let job = self.deliveries;
        let ticket = delivery.copy.then(|| self.copies.upcoming());
        self.reports.push(Tracked {
            job,
            near: rect,
            origin,
            ticket,
            report: Report::new(delivery),
            told,
        });
        let pixels = match read {
            Ok(pixels) => pixels,
            Err(error) => {
                self.update(job, |report| report.failed(error));
                return;
            }
        };
        let sent = match &self.worker {
            Some(worker) => worker.send(Job {
                id: job,
                pixels,
                copy: ticket,
                save,
                time,
            }),
            None => Err(worker::stopped()),
        };
        match (sent, ticket) {
            (Ok(()), Some(ticket)) => self.copies.accept(ticket),
            (Ok(()), None) => {}
            (Err(error), _) => self.update(job, |report| report.failed(error)),
        }
    }

    pub(super) fn on_outcomes(&mut self) {
        let outcomes = self
            .worker
            .as_ref()
            .map(Worker::take_outcomes)
            .unwrap_or_default();
        self.handle_outcomes(outcomes);
    }

    pub(super) fn handle_outcomes(&mut self, outcomes: Vec<Outcome>) {
        for outcome in outcomes {
            match outcome {
                Outcome::Encoded {
                    job,
                    ticket,
                    contents,
                } => self.place_on_clipboard(ticket, contents, Copied::Image { job }, None),
                Outcome::Saved { job, result } => self.save_settled(job, result),
                Outcome::Appeared {
                    job,
                    png,
                    path,
                    time,
                } => self.ask_again(job, png, path, time),
                Outcome::Failed { job, error } => self.update(job, |report| report.failed(error)),
            }
        }
    }

    pub(super) fn start_worker(&mut self, notes: &mut Vec<String>) {
        match Worker::start(self.window.0) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => notes.push(format!(
                "the thread that encodes and saves could not start: {error}"
            )),
        }
    }

    pub(super) fn on_finish_saves(&mut self) {
        self.finish_saves();
        let _ = self.saves_finished.send(true);
    }

    // On quit, copies not yet on the clipboard are dropped, but every accepted save still ends.
    pub(super) fn finish_saves(&mut self) {
        let outcomes = self.worker.take().map(Worker::finish).unwrap_or_default();
        let mut taken = Vec::new();
        for outcome in outcomes {
            match outcome {
                Outcome::Saved { job, result } => self.save_settled(job, result),
                Outcome::Appeared { job, png, path, .. } => taken.push((job, png, path)),
                Outcome::Encoded { .. } | Outcome::Failed { .. } => {}
            }
        }
        taken.extend(self.take_accepted_saves());
        for (job, png, path) in taken {
            let result = save::save_beside(&path, &png).map(drop);
            self.save_settled(job, result);
        }
        self.finish_recordings();
    }

    fn save_settled(&mut self, job: u64, result: Result<(), SaveError>) {
        if result.is_ok() {
            self.remember(job);
        }
        self.update(job, |report| report.saved(result));
    }

    pub(super) fn remember(&mut self, job: u64) {
        let Some(region) = self
            .reports
            .iter()
            .find(|tracked| tracked.job == job && tracked.origin == Origin::Region)
            .map(|tracked| tracked.near)
        else {
            return;
        };
        self.last_region = Some(region);
        (self.sink)(Event::LastRegion(region));
    }

    pub(super) fn update(&mut self, job: u64, change: impl FnOnce(&mut Report)) {
        let Some(index) = self.reports.iter().position(|tracked| tracked.job == job) else {
            return;
        };
        let complete = self.reports.get_mut(index).is_some_and(|tracked| {
            change(&mut tracked.report);
            tracked.report.is_complete()
        });
        if complete {
            let mut tracked = self.reports.swap_remove(index);
            let mut notices = std::mem::take(&mut tracked.told);
            notices.extend(tracked.report.notices());
            self.notify(notices, tracked.near);
            if tracked.report.any_failed() {
                self.quit_failed();
            }
            if let Origin::Pin(pin) = tracked.origin {
                self.pin_delivered(pin, tracked.report.done());
            }
        }
    }

    pub(super) fn saving(&self, origin: Origin) -> bool {
        self.reports
            .iter()
            .any(|tracked| tracked.origin == origin && tracked.report.waiting().save)
    }

    pub(super) fn deliveries_waiting(&self) -> bool {
        self.reports
            .iter()
            .any(|tracked| holds_quit(tracked.report.waiting(), self.asks_where(tracked.job)))
    }

    pub(super) fn copying(&self, origin: Origin) -> impl Iterator<Item = u64> + '_ {
        self.reports
            .iter()
            .filter(move |tracked| tracked.origin == origin && tracked.report.waiting().copy)
            .filter_map(|tracked| tracked.ticket)
    }

    pub(super) fn notify(&self, notices: Vec<Notice>, near: Rect) {
        self.tell(notices, near, false);
    }

    pub(super) fn notify_at_once(&self, notices: Vec<Notice>, near: Rect) {
        self.tell(notices, near, true);
    }

    fn tell(&self, notices: Vec<Notice>, near: Rect, at_once: bool) {
        if !notices.is_empty() {
            (self.sink)(Event::Notice {
                notices,
                near,
                at_once,
            });
        }
    }
}

fn size_of(read: &Result<Image, DeliveryError>, rect: Rect) -> (u32, u32) {
    match read {
        Ok(image) => (image.width(), image.height()),
        Err(_) => (rect.width(), rect.height()),
    }
}

// A save waiting on the user's Save as answer is left out, or it would hold a quit forever.
fn holds_quit(waiting: Delivery, asks_where: bool) -> bool {
    waiting.copy || (waiting.save && !asks_where)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_back_in_the_save_as_dialog_does_not_hold_a_quit_but_a_copy_beside_it_does() {
        assert!(holds_quit(Delivery::SAVE, false));
        assert!(!holds_quit(Delivery::SAVE, true));
        assert!(holds_quit(Delivery::COPY_AND_SAVE, true));
        assert!(!holds_quit(
            Delivery {
                copy: false,
                save: false
            },
            false
        ));
    }
}
