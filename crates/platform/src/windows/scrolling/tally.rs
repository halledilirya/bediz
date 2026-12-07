//! The count of a scrolling capture's steps and its first misses, written as one log line at the
//! end.

use std::time::Duration;

use bediz_core::geometry::Rect;
use bediz_core::image::Image;
use bediz_core::scroll::{Fit, Step};

const LOST_NOTES: usize = 5;

#[derive(Default)]
pub(super) struct Tally {
    joined: u32,
    grew: u32,
    still: u32,
    back: u32,
    unsure: u32,
    lost: u32,
    no_seam: u32,
    longest: Duration,
    total: Duration,
    weakest: Option<Fit>,
    missed: Vec<String>,
}

impl Tally {
    pub(super) fn count(&mut self, step: Step, took: Duration) {
        self.joined += 1;
        self.longest = self.longest.max(took);
        self.total += took;
        match step {
            Step::Grew { fit, .. } => {
                self.grew += 1;
                if self
                    .weakest
                    .is_none_or(|weakest| fit.share() < weakest.share())
                {
                    self.weakest = Some(fit);
                }
            }
            Step::Still => self.still += 1,
            Step::Back { .. } => self.back += 1,
            Step::Unsure { best, second } => {
                self.unsure += 1;
                self.note(format!(
                    "unsure between {} and {}",
                    fit(&best),
                    fit(&second)
                ));
            }
            Step::Lost {
                best,
                changed,
                moving: (top, bottom),
            } => {
                self.lost += 1;
                let best = best.map_or_else(|| "no shift found".to_owned(), |best| fit(&best));
                self.note(format!(
                    "lost with {changed} rows changed in place and rows {top} to {bottom} \
                     moving, best {best}"
                ));
            }
            Step::NoSeam { fit: found } => {
                self.no_seam += 1;
                self.note(format!("no rows alike for a seam at {}", fit(&found)));
            }
            Step::Full | Step::NoMemory | Step::Unfit => {}
        }
    }

    fn note(&mut self, note: String) {
        if self.missed.len() < LOST_NOTES {
            self.missed.push(note);
        }
    }

    pub(super) fn summary(&self, area: Rect, image: Option<&Image>) -> String {
        let size = image.map_or_else(
            || "nothing".to_owned(),
            |image| format!("{}x{}", image.width(), image.height()),
        );
        let average = self
            .total
            .checked_div(self.joined.max(1))
            .unwrap_or_default();
        let mut summary = format!(
            "a scrolling capture of a {}x{} area made {size}: {} frames compared, {} grew, {} \
             still, {} back, {} unsure, {} lost, {} without a seam; joining took {:.1} ms on \
             average, at most {:.1}",
            area.width(),
            area.height(),
            self.joined,
            self.grew,
            self.still,
            self.back,
            self.unsure,
            self.lost,
            self.no_seam,
            average.as_secs_f64() * 1000.0,
            self.longest.as_secs_f64() * 1000.0,
        );
        if let Some(weakest) = &self.weakest {
            summary.push_str(&format!("; the weakest join {}", fit(weakest)));
        }
        if !self.missed.is_empty() {
            summary.push_str(&format!("; the first misses: {}", self.missed.join(", ")));
        }
        summary
    }
}

fn fit(fit: &Fit) -> String {
    format!(
        "{} px ({} of {} rows agreeing)",
        fit.shift, fit.agreeing, fit.rows
    )
}
