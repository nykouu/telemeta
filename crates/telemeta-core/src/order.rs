//! Files whose numbers follow one order of a show, and episodes that are wanted in another.
//!
//! Files are always matched in the order that their own numbers follow. The episodes found in this way
//! are then looked up in the order that is wanted, by the place they have in TMDB's own.

use crate::{Episode, Match, Matcher, MediaFile, Outcome, Reason, Show, Slot, scan::read_runtimes};
use std::collections::HashSet;

/// The order that the numbers in the names of files follow.
pub enum Numbers {
    /// Found out from files that have a title or a date. Where none do, it is that of TMDB itself, or
    /// that of the target with `otherwise_target`.
    Detect {
        otherwise_target: bool,
    },
    /// The one that files are named in too.
    Target,
    Of(Box<Show>),
}

/// Added to the season of episodes that an order leaves out, so that they are still found by their titles.
const LEFT_OUT: u32 = 10_000;

/// Outcomes in the order of `target`, and whether the numbers in the names are of that order too.
pub(crate) fn sort_out(files: &mut [MediaFile], base: &Show, target: &Show, numbers: &Numbers) -> (Vec<Outcome>, bool) {
    let source = match numbers {
        Numbers::Of(show) => show,
        Numbers::Target => target,
        Numbers::Detect { otherwise_target } => detect(files, base, target, *otherwise_target),
    };
    let mut found = find(files, source, base);
    if read_unclear(files, &found) {
        found = find(files, source, base);
    }
    let same = same_order(source, target);
    (found.into_iter().map(|o| translate(o, source, base, target)).collect(), same)
}

fn same_order(a: &Show, b: &Show) -> bool {
    a.order.as_ref().map(|o| &o.id) == b.order.as_ref().map(|o| &o.id)
}

fn detect<'a>(files: &mut [MediaFile], base: &'a Show, target: &'a Show, otherwise_target: bool) -> &'a Show {
    if same_order(base, target) {
        return base;
    }
    let agree = |files: &[MediaFile], s: &Show| agreement(files, &find(files, s, base));
    let mut both = (agree(files, base), agree(files, target));
    if both.0 == both.1 {
        let found = find(files, base, base);
        read_unclear(files, &found);
        both = (agree(files, base), agree(files, target));
    }
    if both.1 > both.0 || (both.0 == both.1 && otherwise_target) { target } else { base }
}

/// Matches files by the numbers of `source`. The slots are those of `source` too.
fn find(files: &[MediaFile], source: &Show, base: &Show) -> Vec<Outcome> {
    Matcher::new(&with_left_out(source, base)).run(files)
}

fn with_left_out(source: &Show, base: &Show) -> Vec<Episode> {
    let mut all = source.episodes.clone();
    if source.order.is_some() {
        let there: HashSet<Slot> = all.iter().map(|e| e.origin).collect();
        let left = base.episodes.iter().filter(|e| !there.contains(&e.origin));
        all.extend(left.map(|e| Episode { season: LEFT_OUT + e.season, ..e.clone() }));
    }
    all
}

/// Reads the running times of files whose names say too little. Returns whether that found any.
fn read_unclear(files: &mut [MediaFile], outcomes: &[Outcome]) -> bool {
    // Opening a video takes long on a NAS, and most names say enough.
    let unclear: Vec<usize> = (0..files.len())
        .filter(|&i| files[i].minutes.is_none() && !outcomes[i].matched().is_some_and(|m| m.sure))
        .collect();
    read_runtimes(files, &unclear);
    unclear.iter().any(|&i| files[i].minutes.is_some())
}

/// How well the numbers in the names fit what else is known about the files.
fn agreement(files: &[MediaFile], outcomes: &[Outcome]) -> usize {
    let score = |(f, o): (&MediaFile, &Outcome)| {
        let Some(m) = o.matched().filter(|m| m.sure) else { return 0 };
        let given = f.season().zip(f.parsed.episodes.first()).map(|(s, e)| Slot::new(s, *e));
        match m.reason {
            Reason::Title | Reason::Date if given == Some(m.slots[0]) => 2,
            Reason::NumberAndRuntime => 1,
            _ => 0,
        }
    };
    files.iter().zip(outcomes).map(score).sum()
}

/// The same episodes in another order.
pub(crate) fn translate(outcome: Outcome, from: &Show, base: &Show, to: &Show) -> Outcome {
    let left_out = match &outcome {
        Outcome::Matched(m) => m.slots.iter().any(|s| s.season >= LEFT_OUT),
        Outcome::Duplicate(s) => s.season >= LEFT_OUT,
        _ => false,
    };
    if same_order(from, to) && !left_out {
        return outcome;
    }
    let all = with_left_out(from, base);
    let episode = |s: &Slot| all.iter().find(|e| e.slot() == *s);
    let new = |s: &Slot| {
        let origin = episode(s)?.origin;
        to.episodes.iter().find(|e| e.origin == origin).map(Episode::slot)
    };
    let title = |s: &Slot| episode(s).map(|e| e.title.clone()).unwrap_or_default();
    match outcome {
        Outcome::Matched(m) => {
            let mut slots: Vec<Slot> = m.slots.iter().filter_map(new).collect();
            slots.sort_unstable();
            // Plex takes several episodes in one file only when they follow each other.
            let in_a_row = slots.windows(2).all(|w| w[0].season == w[1].season && w[0].number + 1 == w[1].number);
            if slots.len() == m.slots.len() && in_a_row {
                Outcome::Matched(Match { slots, ..m })
            } else {
                Outcome::Outside(m.slots.iter().map(title).collect::<Vec<_>>().join(" + "))
            }
        }
        Outcome::Duplicate(s) => new(&s).map_or_else(|| Outcome::Outside(title(&s)), Outcome::Duplicate),
        o => o,
    }
}
