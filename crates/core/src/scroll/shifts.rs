//! Where a frame sits against an earlier one: the shifts its rows vote for, how well each fits,
//! and the one taken near where the page was expected, or why none was.

use std::collections::HashMap;
use std::ops::Range;

use super::Fit;
use super::rows::{Frame, MOST_REPEATS, Row, changed_rows, content_outside, moving};

const LEAST_EVIDENCE: u32 = 24;
// A video or a highlighted post changes in place while the page scrolls, so its rows cast no vote.
const LEAST_SHARE: f64 = 0.25;
// Away from where the page was expected, a fit is believed only when nearly all its rows agree.
const SURE: f64 = 0.9;
// With no shift found, this much of the page changed means it moved out of reach.
const MOVED: f64 = 0.75;
const LOCAL_CHANGE: f64 = 0.25;
// A fit leaving more of its own overlap unexplained is other content, not the same again.
const LEAD: f64 = 0.05;
const SLACK: u32 = 8;
// A place the page was followed to is known to the row, but for rows alike a pixel apart.
const EXACT: u32 = 2;
const MOST_CANDIDATES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Expect {
    low: i32,
    high: i32,
    reach: u32,
    close: u32,
}

pub(super) enum Located {
    Moved(Fit),
    Stayed,
    Unsure { best: Fit, second: Fit },
    Lost { best: Option<Fit>, changed: u32 },
}

#[derive(Debug, PartialEq)]
enum Choice {
    One(Fit),
    Two(Fit, Fit),
    None,
}

impl Expect {
    // From rest the page moves under a quarter of the area per frame; a weak fit gets half that.
    pub(super) fn guessed(one: i32, other: i32, height: u32) -> Self {
        let pace = one.unsigned_abs().max(other.unsigned_abs());
        Self {
            low: one.min(other),
            high: one.max(other),
            reach: (height / 4).saturating_add(pace),
            close: (height / 8).saturating_add(pace / 2),
        }
    }

    pub(super) fn exact(shift: i32) -> Self {
        Self {
            low: shift,
            high: shift,
            reach: EXACT,
            close: EXACT,
        }
    }

    pub(super) fn after(self, place: i32) -> Self {
        Self {
            low: self.low.saturating_add(place),
            high: self.high.saturating_add(place),
            ..self
        }
    }

    pub(super) fn meets(&self, shift: i32) -> bool {
        self.distance(shift) <= self.reach
    }

    fn distance(&self, shift: i32) -> u32 {
        shift.abs_diff(shift.max(self.low).min(self.high))
    }
}

impl Located {
    pub(super) fn shift(&self) -> Option<i32> {
        match self {
            Self::Moved(fit) => Some(fit.shift),
            Self::Stayed => Some(0),
            Self::Unsure { .. } | Self::Lost { .. } => None,
        }
    }

    pub(super) fn fit(&self) -> Option<Fit> {
        match self {
            Self::Moved(fit) => Some(*fit),
            Self::Stayed | Self::Unsure { .. } | Self::Lost { .. } => None,
        }
    }
}

pub(super) fn locate(
    before: &[Row],
    after: &Frame,
    expect: Option<Expect>,
    page: &Range<usize>,
    missing: bool,
) -> (Located, (usize, usize)) {
    let (top, bottom) = moving(before, &after.rows);
    let rows = (before, after.rows.as_slice(), after.telling.as_slice());
    let in_place = fit(rows, (top, bottom), 0).map_or(0, |fit| fit.agreeing);
    // Rows the last scroll left in place, as a browser's bars, are no sign of a still page.
    let staying = content_outside(&after.telling, top, bottom, page).max(in_place);
    let mut shifts = candidates(before, &after.rows, top, bottom);
    for shift in expect.iter().flat_map(|expect| [expect.low, expect.high]) {
        if shift != 0 && !shifts.contains(&shift) {
            shifts.push(shift);
        }
    }
    let mut fits: Vec<Fit> = shifts
        .into_iter()
        .filter_map(|shift| fit(rows, (top, bottom), shift))
        .collect();
    fits.sort_by(|one, other| {
        other
            .agreeing
            .cmp(&one.agreeing)
            .then(one.shift.unsigned_abs().cmp(&other.shift.unsigned_abs()))
            .then(one.shift.cmp(&other.shift))
    });
    let height = u32::try_from(after.rows.len()).unwrap_or(u32::MAX);
    let located = match choose(&fits, staying, expect, height) {
        Choice::One(fit) => Located::Moved(fit),
        Choice::Two(best, second) => Located::Unsure { best, second },
        Choice::None => {
            let changed = changed_rows(before, &after.rows, page);
            let stretch = u32::try_from(bottom.saturating_sub(top)).unwrap_or(u32::MAX);
            let page = u32::try_from(page.len()).unwrap_or(u32::MAX);
            // After a miss, a header back over far content changes too few rows for the count.
            let settled = if missing {
                f64::from(stretch) < LOCAL_CHANGE * f64::from(height)
            } else {
                f64::from(changed) < MOVED * f64::from(page)
            };
            if settled {
                Located::Stayed
            } else {
                Located::Lost {
                    best: fits.first().copied().filter(|fit| fit.agreeing > 0),
                    changed,
                }
            }
        }
    };
    (located, (top, bottom))
}

fn choose(fits: &[Fit], staying: u32, expect: Option<Expect>, height: u32) -> Choice {
    // Staying put must be beaten, as near rows look alike and a panned picture moves few rows.
    let good: Vec<Fit> = fits
        .iter()
        .copied()
        .filter(|fit| {
            fit.agreeing >= LEAST_EVIDENCE && fit.agreeing > staying && fit.share() >= LEAST_SHARE
        })
        .collect();
    let sure = |fit: &Fit| fit.share() >= SURE;
    let apart = |one: &Fit, other: &Fit| one.shift.abs_diff(other.shift) > 1;
    if let Some(expect) = expect {
        let near: Vec<Fit> = good
            .iter()
            .copied()
            .filter(|fit| {
                let within = if sure(fit) {
                    expect.reach
                } else {
                    expect.close
                };
                expect.distance(fit.shift) <= within
            })
            .collect();
        let best = near.iter().map(Fit::share).fold(0.0, f64::max);
        let alike: Vec<Fit> = near
            .into_iter()
            .filter(|fit| fit.share() >= best - LEAD)
            .collect();
        // A card away fits as well on a repeating page, so the one nearest the expected shift wins.
        if let Some(chosen) = alike
            .iter()
            .copied()
            .min_by_key(|fit| expect.distance(fit.shift))
        {
            let doubt = expect
                .distance(chosen.shift)
                .saturating_mul(2)
                .saturating_add(SLACK);
            let twin = alike.iter().copied().find(|other| {
                apart(other, &chosen)
                    && other.agreeing.saturating_mul(2) > chosen.agreeing
                    && expect.distance(other.shift) <= doubt
            });
            // A weak fit is believed only alone, as a page of cards alike fits a card away too.
            let rival = good
                .iter()
                .copied()
                .find(|other| !sure(&chosen) && apart(other, &chosen));
            // A fit that clearly explains more is the page, gone on further than was expected.
            let stronger = good
                .iter()
                .copied()
                .find(|other| apart(other, &chosen) && other.share() > chosen.share() + LEAD);
            return match twin.or(rival).or(stronger) {
                Some(second) => Choice::Two(chosen, second),
                None => Choice::One(chosen),
            };
        }
    }
    // Lost or far off, only a sure fit within half a frame counts; a twin fits small overlaps.
    let mut sure_fits = good
        .iter()
        .copied()
        .filter(|fit| sure(fit) && fit.shift.unsigned_abs() <= height / 2);
    let Some(best) = sure_fits.next() else {
        return Choice::None;
    };
    match sure_fits.find(|other| apart(other, &best)) {
        Some(second) => Choice::Two(best, second),
        None => Choice::One(best),
    }
}

fn candidates(before: &[Row], after: &[Row], top: usize, bottom: usize) -> Vec<i32> {
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, row) in before.iter().enumerate().take(bottom).skip(top) {
        if !row.flat {
            places.entry(row.whole).or_default().push(index);
        }
    }
    let mut votes: HashMap<i32, u32> = HashMap::new();
    for (index, row) in after.iter().enumerate().take(bottom).skip(top) {
        let Some(found) = places
            .get(&row.whole)
            .filter(|found| !row.flat && found.len() <= MOST_REPEATS)
        else {
            continue;
        };
        for &place in found {
            let shift = i32::try_from(place)
                .ok()
                .zip(i32::try_from(index).ok())
                .map(|(place, index)| place - index);
            if let Some(shift) = shift.filter(|shift| *shift != 0) {
                *votes.entry(shift).or_default() += 1;
            }
        }
    }
    let mut ranked: Vec<(i32, u32)> = votes.into_iter().collect();
    ranked.sort_by(|one, other| {
        other
            .1
            .cmp(&one.1)
            .then(one.0.unsigned_abs().cmp(&other.0.unsigned_abs()))
            .then(one.0.cmp(&other.0))
    });
    ranked
        .into_iter()
        .take(MOST_CANDIDATES)
        .map(|(shift, _)| shift)
        .collect()
}

fn fit(
    (before, after, telling): (&[Row], &[Row], &[bool]),
    (top, bottom): (usize, usize),
    shift: i32,
) -> Option<Fit> {
    let mut agreeing = 0;
    let mut rows = 0;
    for (index, row) in after.iter().enumerate().take(bottom).skip(top) {
        let other = isize::try_from(shift)
            .ok()
            .and_then(|shift| index.checked_add_signed(shift))
            .filter(|place| (top..bottom).contains(place))
            .and_then(|place| before.get(place));
        let tells = telling.get(index).copied().unwrap_or(false);
        let Some(other) = other.filter(|_| tells) else {
            continue;
        };
        rows += 1;
        if row.agrees(other) {
            agreeing += 1;
        }
    }
    (rows >= LEAST_EVIDENCE).then_some(Fit {
        shift,
        agreeing,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(shift: i32, agreeing: u32, rows: u32) -> Fit {
        Fit {
            shift,
            agreeing,
            rows,
        }
    }

    fn followed(moved: i32, height: u32) -> Option<Expect> {
        Some(Expect::guessed(moved, moved, height))
    }

    #[test]
    fn with_the_page_not_followed_only_a_sure_fit_alone_is_taken() {
        let weak = fit(10, 30, 90);
        assert_eq!(choose(&[weak], 0, None, 100), Choice::None);
        let sure = fit(30, 70, 70);
        assert_eq!(choose(&[sure], 0, None, 100), Choice::One(sure));
        let twin = fit(-10, 88, 94);
        assert_eq!(choose(&[twin, sure], 0, None, 100), Choice::Two(twin, sure));
    }

    #[test]
    fn the_fit_nearest_the_expected_shift_wins_over_its_twin_a_card_away() {
        let near = fit(60, 140, 140);
        let twin = fit(-30, 170, 170);
        let expect = followed(60, 200);
        assert_eq!(choose(&[twin, near], 0, expect, 200), Choice::One(near));
    }

    #[test]
    fn twins_as_near_the_expected_shift_leave_it_unsure() {
        let one = fit(-20, 80, 80);
        let other = fit(20, 80, 80);
        let expect = followed(0, 100);
        assert_eq!(
            choose(&[one, other], 0, expect, 100),
            Choice::Two(one, other)
        );
    }

    #[test]
    fn away_from_the_expected_shift_only_a_sure_fit_alone_within_half_a_frame_is_taken() {
        let expect = followed(0, 200);
        let weak = fit(70, 30, 60);
        assert_eq!(choose(&[weak], 0, expect, 200), Choice::None);
        let sure = fit(70, 58, 60);
        assert_eq!(choose(&[sure], 0, expect, 200), Choice::One(sure));
        let other = fit(-70, 50, 50);
        assert_eq!(
            choose(&[sure, other], 0, expect, 200),
            Choice::Two(sure, other)
        );
        let body = fit(-160, 40, 40);
        assert_eq!(choose(&[body], 0, expect, 200), Choice::None);
        assert_eq!(choose(&[sure, body], 0, expect, 200), Choice::One(sure));
    }

    #[test]
    fn a_weak_fit_alone_near_where_the_page_rested_is_taken() {
        let playing = fit(24, 50, 80);
        let expect = followed(0, 738);
        assert_eq!(choose(&[playing], 0, expect, 738), Choice::One(playing));
    }

    #[test]
    fn a_weak_fit_is_doubted_by_any_other_fit_elsewhere() {
        let far = fit(110, 70, 70);
        let weak = fit(-10, 50, 170);
        let expect = followed(-10, 180);
        assert_eq!(choose(&[far, weak], 0, expect, 180), Choice::Two(weak, far));
        let playing = fit(20, 50, 80);
        let twin = fit(-70, 30, 100);
        let expect = followed(20, 100);
        assert_eq!(
            choose(&[playing, twin], 0, expect, 100),
            Choice::Two(playing, twin)
        );
    }

    #[test]
    fn a_weak_fit_off_the_expected_shift_is_not_taken() {
        let weak = fit(20, 50, 80);
        let expect = followed(0, 100);
        assert_eq!(choose(&[weak], 0, expect, 100), Choice::None);
    }

    #[test]
    fn a_sure_fit_near_the_expected_shift_is_doubted_only_by_a_clearly_better_one_away() {
        let alike = fit(1, 93, 99);
        let better = fit(41, 59, 59);
        let expect = followed(0, 100);
        assert_eq!(
            choose(&[alike, better], 0, expect, 100),
            Choice::Two(alike, better)
        );
        let near = fit(20, 80, 80);
        let far = fit(-70, 30, 30);
        let expect = followed(15, 160);
        assert_eq!(choose(&[near, far], 0, expect, 160), Choice::One(near));
    }

    #[test]
    fn between_where_the_page_rested_and_where_it_would_have_gone_the_rows_decide() {
        let expect = Some(Expect::guessed(0, 56, 100));
        let alike = fit(1, 93, 99);
        let gone = fit(41, 59, 59);
        assert_eq!(choose(&[alike, gone], 0, expect, 100), Choice::One(gone));
        let closer = fit(1, 96, 99);
        assert_eq!(
            choose(&[closer, gone], 0, expect, 100),
            Choice::Two(closer, gone)
        );
    }

    #[test]
    fn a_fit_no_better_than_staying_put_is_no_move() {
        let panned = fit(5, 30, 30);
        let expect = followed(0, 100);
        assert_eq!(choose(&[panned], 70, expect, 100), Choice::None);
    }

    #[test]
    fn a_place_the_page_was_followed_to_is_met_only_within_two_rows() {
        let followed = Expect::exact(-60);
        assert!(followed.meets(-62) && followed.meets(-58));
        assert!(!followed.meets(-63) && !followed.meets(30));
    }
}
