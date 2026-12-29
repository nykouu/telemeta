//! Decides which episode each file holds, for all files of a show together.
//!
//! The number in a name is only a hint: it may count in the order of a disc, a streaming service or
//! another database. Titles and dates come first, then running times and what the neighbors say.

use crate::{
    Date, Episode, MediaFile,
    text::{is_generic, normalize, similarity},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Season and episode number on TMDB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Slot {
    pub season: u32,
    pub number: u32,
}

impl Slot {
    pub fn new(season: u32, number: u32) -> Self {
        Self { season, number }
    }
}

impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "S{:02}E{:02}", self.season, self.number)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Title,
    Date,
    /// Number and running time agree, and the running time is not one that all episodes have.
    NumberAndRuntime,
    /// The files before and after are off by the same amount.
    Neighbors,
    NumberOnly,
    RuntimeOnly,
    /// The person said so.
    Manual,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// More than one for a file with several episodes.
    pub slots: Vec<Slot>,
    pub reason: Reason,
    /// Whether it can be applied without being looked at.
    pub sure: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Matched(Match),
    /// Another file already has the episode that this one is.
    Duplicate(Slot),
    /// It is the episode with this title, for which the chosen order has no place.
    Outside(String),
    Unmatched,
}

impl Outcome {
    pub fn matched(&self) -> Option<&Match> {
        match self {
            Self::Matched(m) => Some(m),
            _ => None,
        }
    }
}

/// What is known about a file.
struct Clue {
    title: String,
    date: Option<Date>,
    minutes: Option<f64>,
    /// Season and number in the name, translated to a slot if it counts through all seasons.
    number: Option<Slot>,
    season: Option<u32>,
}

/// What is known about an episode.
struct Target<'a> {
    e: &'a Episode,
    slot: Slot,
    title: String,
}

const ENOUGH: f64 = 1.5;

pub struct Matcher<'a> {
    targets: Vec<Target<'a>>,
    regular: Vec<Slot>,
}

impl<'a> Matcher<'a> {
    pub fn new(episodes: &'a [Episode]) -> Self {
        let targets: Vec<Target> = episodes
            .iter()
            .map(|e| {
                let title = normalize(&e.title);
                Target {
                    e,
                    slot: Slot::new(e.season, e.number),
                    title: if is_generic(&title) { String::new() } else { title },
                }
            })
            .collect();
        let mut regular: Vec<Slot> = targets.iter().map(|t| t.slot).filter(|s| s.season > 0).collect();
        regular.sort_unstable();
        Self { targets, regular }
    }

    fn clue(&self, f: &MediaFile) -> Clue {
        let title = normalize(&f.parsed.title);
        let season = f.season();
        let number = f.parsed.episodes.first().and_then(|&n| {
            let given = Slot::new(season.unwrap_or(1), n);
            let known = self.targets.iter().any(|t| t.slot == given);
            // Without a season, or in a "season 1" that goes on for too long, numbers count through all of them.
            let through = (season.is_none() && self.regular.last().is_some_and(|s| s.season > 1))
                || (season == Some(1) && !known);
            if through { self.regular.get(n.checked_sub(1)? as usize).copied().or(Some(given)) } else { Some(given) }
        });
        Clue {
            title: if is_generic(&title) { String::new() } else { title },
            date: f.parsed.date,
            minutes: f.minutes,
            number,
            season,
        }
    }

    fn score(c: &Clue, t: &Target) -> f64 {
        let mut score = 0.0;
        if !c.title.is_empty() && !t.title.is_empty() {
            let like = similarity(&c.title, &t.title);
            score += if like >= 0.6 { 12.0 * (like - 0.5) } else { -0.4 };
        }
        if let (Some(a), Some(b)) = (c.date, t.e.date) {
            // Time zones move a date by one day.
            score += match (a.days() - b.days()).abs() {
                0 => 5.0,
                1 => 3.0,
                _ => -1.0,
            };
        }
        if c.number == Some(t.slot) {
            score += 2.0;
        }
        if c.season == Some(t.slot.season) {
            score += 0.3;
        }
        score + runtime(c.minutes, t.e.minutes.map(f64::from))
    }

    /// Whether few enough episodes of the season last this long for that to mean something.
    fn telling(&self, minutes: Option<f64>, slot: Slot) -> bool {
        let season: Vec<_> = self.targets.iter().filter(|t| t.slot.season == slot.season).collect();
        let close = |t: &&&Target| close(minutes, t.e.minutes.map(f64::from));
        let here = season.iter().find(|t| t.slot == slot);
        here.as_ref().is_some_and(&close) && season.iter().filter(close).count() * 3 <= season.len()
    }

    pub fn run(&self, files: &[MediaFile]) -> Vec<Outcome> {
        let mut clues: Vec<Clue> = files.iter().map(|f| self.clue(f)).collect();
        let mut out = vec![Outcome::Unmatched; files.len()];
        let mut used = HashSet::new();
        for (i, f) in files.iter().enumerate().filter(|(_, f)| f.parsed.episodes.len() > 1) {
            if let Some(m) = self.span(&clues[i], f.parsed.episodes.len(), &used) {
                used.extend(m.slots.iter().copied());
                out[i] = Outcome::Matched(m);
            }
        }
        let single: Vec<usize> = (0..files.len()).filter(|&i| files[i].parsed.episodes.len() <= 1).collect();
        self.assign(&clues, &single, &used, &mut out);

        // Where the files around one are all off by the same amount, it is too.
        let moved = Self::neighbors(&clues, &single, &out);
        let changes = moved.iter().any(|(i, (slot, _))| clues[*i].number != Some(*slot));
        if changes {
            for (i, (slot, _)) in &moved {
                clues[*i].number = Some(*slot);
            }
            for &i in &single {
                out[i] = Outcome::Unmatched;
            }
            self.assign(&clues, &single, &used, &mut out);
        }
        for (i, (slot, both)) in moved {
            if let Outcome::Matched(m) = &mut out[i]
                && matches!(m.reason, Reason::NumberOnly | Reason::NumberAndRuntime)
                && m.slots == [slot]
            {
                m.reason = Reason::Neighbors;
                m.sure = m.sure || both;
            }
        }
        for o in &out {
            if let Outcome::Matched(m) = o {
                used.extend(m.slots.iter().copied());
            }
        }
        for &i in &single {
            if out[i] == Outcome::Unmatched {
                out[i] = self.last_chance(&clues[i], &mut used);
            }
        }
        out
    }

    /// For files without a title: the same distance as the nearest files before and after that have one.
    fn neighbors(clues: &[Clue], single: &[usize], out: &[Outcome]) -> HashMap<usize, (Slot, bool)> {
        let mut anchors: Vec<(Slot, Slot)> = single
            .iter()
            .filter_map(|&i| {
                let m = out[i].matched()?;
                (m.sure && matches!(m.reason, Reason::Title | Reason::Date)).then_some((clues[i].number?, m.slots[0]))
            })
            .collect();
        anchors.sort_unstable();
        let mut found = HashMap::new();
        for &i in single {
            let Some(n) = clues[i].number.filter(|_| clues[i].title.is_empty() && clues[i].date.is_none()) else {
                continue;
            };
            let near = anchors.iter().filter(|(from, _)| from.season == n.season);
            let before = near.clone().rfind(|(from, _)| from.number < n.number);
            let after = near.clone().find(|(from, _)| from.number > n.number);
            let by = |a: Option<&(Slot, Slot)>| {
                a.map(|(from, to)| (to.season, i64::from(to.number) - i64::from(from.number)))
            };
            let (shift, both) = match (by(before), by(after)) {
                (Some(a), Some(b)) if a == b => (a, true),
                (Some(a), None) | (None, Some(a)) => (a, false),
                _ => continue,
            };
            if let Ok(number) = u32::try_from(i64::from(n.number) + shift.1) {
                found.insert(i, (Slot::new(shift.0, number), both));
            }
        }
        found
    }

    fn describe(&self, c: &Clue, t: &Target) -> Match {
        let like = if c.title.is_empty() { 0.0 } else { similarity(&c.title, &t.title) };
        let same_number = c.number == Some(t.slot);
        let (reason, sure) = if like >= 0.6 {
            let rival = self
                .targets
                .iter()
                .filter(|o| o.slot != t.slot && !o.title.is_empty())
                .map(|o| similarity(&c.title, &o.title))
                .fold(0.0, f64::max);
            (Reason::Title, same_number || (like >= 0.8 && like - rival >= 0.08))
        } else if c.date.is_some() && c.date == t.e.date {
            let same_day = self.targets.iter().filter(|o| o.e.date == c.date).count();
            (Reason::Date, same_day == 1 || same_number)
        } else if c.date.is_some() && !same_number {
            (Reason::Date, false)
        } else if same_number && self.telling(c.minutes, t.slot) {
            // A title that is on no episode is a reason to look twice.
            (Reason::NumberAndRuntime, c.title.is_empty() || t.title.is_empty())
        } else if same_number {
            (Reason::NumberOnly, false)
        } else {
            (Reason::RuntimeOnly, false)
        };
        Match { slots: vec![t.slot], reason, sure }
    }

    /// The best episodes for all files at once: no two files get the same one.
    fn assign(&self, clues: &[Clue], files: &[usize], used: &HashSet<Slot>, out: &mut [Outcome]) {
        let mut edges: Vec<Vec<(usize, f64)>> = Vec::with_capacity(files.len());
        for &i in files {
            let near = self.targets.iter().enumerate().filter(|(_, t)| !used.contains(&t.slot));
            edges.push(near.map(|(j, t)| (j, Self::score(&clues[i], t))).filter(|(_, s)| *s >= ENOUGH).collect());
        }
        let chosen = best_assignment(&edges, self.targets.len());
        for (k, &i) in files.iter().enumerate() {
            let best = edges[k].iter().max_by(|a, b| a.1.total_cmp(&b.1));
            out[i] = match (chosen[k], best) {
                (Some(j), _) => Outcome::Matched(self.describe(&clues[i], &self.targets[j])),
                (None, Some((j, _))) => Outcome::Duplicate(self.targets[*j].slot),
                (None, None) => Outcome::Unmatched,
            };
        }
    }

    /// A file for which nothing speaks but its length, when only one free episode is that long.
    fn last_chance(&self, c: &Clue, used: &mut HashSet<Slot>) -> Outcome {
        let Some(season) = c.season else { return Outcome::Unmatched };
        let free: Vec<&Target> = self
            .targets
            .iter()
            .filter(|t| t.slot.season == season && !used.contains(&t.slot))
            .filter(|t| close(c.minutes, t.e.minutes.map(f64::from)))
            .collect();
        let [one] = free[..] else { return Outcome::Unmatched };
        used.insert(one.slot);
        Outcome::Matched(Match { slots: vec![one.slot], reason: Reason::RuntimeOnly, sure: false })
    }

    /// Several episodes in a row for a file that has them all.
    fn span(&self, c: &Clue, count: usize, used: &HashSet<Slot>) -> Option<Match> {
        let mut best: Option<(f64, Match)> = None;
        for run in self.targets.windows(count) {
            let first = run[0].slot;
            let in_order = run
                .iter()
                .zip(first.number..)
                .all(|(t, n)| t.slot == Slot::new(first.season, n) && !used.contains(&t.slot));
            if !in_order {
                continue;
            }
            let all = run.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(" ");
            let like = if c.title.is_empty() {
                0.0
            } else {
                run.iter().map(|t| similarity(&c.title, &t.title)).fold(similarity(&c.title, &all), f64::max)
            };
            let total = run.iter().map(|t| t.e.minutes.map(f64::from)).sum::<Option<f64>>();
            let same = c.number == Some(first);
            let score = if like >= 0.6 { 12.0 * (like - 0.5) } else { 0.0 }
                + if same { 2.0 } else { 0.0 }
                + runtime(c.minutes, total);
            if score >= ENOUGH && best.as_ref().is_none_or(|(s, _)| score > *s) {
                let (reason, sure) = if like >= 0.6 {
                    (Reason::Title, same || like >= 0.8)
                } else if close(c.minutes, total) {
                    (Reason::NumberAndRuntime, same)
                } else {
                    (Reason::NumberOnly, false)
                };
                best = Some((score, Match { slots: run.iter().map(|t| t.slot).collect(), reason, sure }));
            }
        }
        best.map(|(_, m)| m)
    }

    /// The free episode of a season that fits a file best, else the first free one.
    pub fn best_in(&self, file: &MediaFile, season: u32, free: impl Fn(Slot) -> bool) -> Option<Slot> {
        let clue = self.clue(file);
        let open: Vec<&Target> = self.targets.iter().filter(|t| t.slot.season == season && free(t.slot)).collect();
        let fits = open.iter().map(|t| (Self::score(&clue, t), t.slot)).filter(|(s, _)| *s > 0.5);
        fits.max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, slot)| slot)
            .or_else(|| open.iter().map(|t| t.slot).min())
    }
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if (a - b).abs() <= (b * 0.04).max(1.6))
}

fn runtime(file: Option<f64>, episode: Option<f64>) -> f64 {
    let (Some(a), Some(b)) = (file, episode) else { return 0.0 };
    if close(file, episode) {
        0.8
    } else if (a - b).abs() <= b * 0.1 {
        0.4
    } else if (a - b).abs() > b * 0.25 {
        -0.4
    } else {
        0.0
    }
}

/// For each row the column it gets, so that the sum of the scores is highest. Rows may stay without one.
fn best_assignment(edges: &[Vec<(usize, f64)>], columns: usize) -> Vec<Option<usize>> {
    // Most files have one or two candidates, so the problem falls apart into many small ones.
    let mut parent: Vec<usize> = (0..edges.len() + columns).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (r, list) in edges.iter().enumerate() {
        for (c, _) in list {
            let (a, b) = (root(&mut parent, r), root(&mut parent, edges.len() + c));
            parent[a] = b;
        }
    }
    let mut parts: HashMap<usize, Vec<usize>> = HashMap::new();
    for r in 0..edges.len() {
        parts.entry(root(&mut parent, r)).or_default().push(r);
    }
    let mut out = vec![None; edges.len()];
    for rows in parts.into_values() {
        let mut names: Vec<usize> = rows.iter().flat_map(|&r| edges[r].iter().map(|e| e.0)).collect();
        names.sort_unstable();
        names.dedup();
        let width = names.len();
        // One more column for each row, which means "no episode" and costs nothing.
        let mut cost = vec![vec![0.0; width + rows.len()]; rows.len()];
        for (k, &r) in rows.iter().enumerate() {
            cost[k][..width].fill(1e6);
            for (c, score) in &edges[r] {
                cost[k][names.binary_search(c).unwrap()] = -score;
            }
        }
        for (k, c) in hungarian(&cost).into_iter().enumerate() {
            out[rows[k]] = names.get(c).copied();
        }
    }
    out
}

/// The Hungarian algorithm: the cheapest column for each row. Needs as many columns as rows.
fn hungarian(cost: &[Vec<f64>]) -> Vec<usize> {
    let (n, m) = (cost.len(), cost.first().map_or(0, Vec::len));
    let (mut u, mut v) = (vec![0.0; n + 1], vec![0.0; m + 1]);
    let (mut row_of, mut way) = (vec![0usize; m + 1], vec![0usize; m + 1]);
    for i in 1..=n {
        row_of[0] = i;
        let mut j0 = 0;
        let mut min = vec![f64::INFINITY; m + 1];
        let mut done = vec![false; m + 1];
        loop {
            done[j0] = true;
            let (i0, mut delta, mut j1) = (row_of[j0], f64::INFINITY, 0);
            for j in 1..=m {
                if done[j] {
                    continue;
                }
                let current = cost[i0 - 1][j - 1] - u[i0] - v[j];
                if current < min[j] {
                    (min[j], way[j]) = (current, j0);
                }
                if min[j] < delta {
                    (delta, j1) = (min[j], j);
                }
            }
            for j in 0..=m {
                if done[j] {
                    u[row_of[j]] += delta;
                    v[j] -= delta;
                } else {
                    min[j] -= delta;
                }
            }
            j0 = j1;
            if row_of[j0] == 0 {
                break;
            }
        }
        while j0 != 0 {
            row_of[j0] = row_of[way[j0]];
            j0 = way[j0];
        }
    }
    let mut out = vec![0; n];
    for (j, &r) in row_of.iter().enumerate().skip(1) {
        if r > 0 {
            out[r - 1] = j - 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_file;

    fn ep(season: u32, number: u32, title: &str, minutes: u32) -> Episode {
        Episode::new(season, number, title, Date::new(2019 + season as u16, 1, number as u8), Some(minutes))
    }

    fn harbor() -> Vec<Episode> {
        let two = [
            ("Low Tide", 51),
            ("Slack Water", 48),
            ("The Pilot Boat", 50),
            ("Fog Signal", 46),
            ("Undertow", 49),
            ("Salvage Rights", 57),
            ("Breakwater", 47),
            ("Home Port", 61),
        ];
        let one = [("Arrivals", 52), ("Spring Tide", 49), ("The Keeper", 50)];
        let list =
            |s: u32, l: &[(&str, u32)]| -> Vec<_> { l.iter().zip(1..).map(|((t, m), n)| ep(s, n, t, *m)).collect() };
        let mut all = list(1, &one);
        all.extend(list(2, &two));
        all.push(ep(0, 1, "The Long Winter", 71));
        all
    }

    fn file(stem: &str, minutes: Option<f64>) -> MediaFile {
        MediaFile { path: stem.into(), parsed: parse_file(stem), folder_season: None, minutes, beside: vec![] }
    }

    fn run(episodes: &[Episode], names: &[(&str, Option<f64>)]) -> Vec<Outcome> {
        let files: Vec<_> = names.iter().map(|(n, m)| file(n, *m)).collect();
        Matcher::new(episodes).run(&files)
    }

    fn slot(o: &Outcome) -> (String, bool) {
        let m = o.matched().unwrap_or_else(|| panic!("{o:?}"));
        (m.slots[0].to_string(), m.sure)
    }

    #[test]
    fn titles_win_over_numbers_of_another_order() {
        let out = run(
            &harbor(),
            &[
                ("harbor.lights.s02e01.low.tide", None),
                ("harbor.lights.s02e02.fog.signal", None),
                ("harbor.lights.s02e03.slack.water", None),
                ("harbor.lights.s02e04.the.pilot.boat", None),
                ("harbor.lights.s02e08.the.long.winter", None),
                ("harbor.lights.s02e09", Some(57.2)),
            ],
        );
        let got: Vec<_> = out.iter().map(slot).collect();
        let want = ["S02E01", "S02E04", "S02E02", "S02E03", "S00E01"].map(|s| (s.to_owned(), true));
        assert_eq!(got[..5], want);
        assert_eq!(got[5], ("S02E06".into(), false));
        assert_eq!(out[5].matched().unwrap().reason, Reason::RuntimeOnly);
    }

    #[test]
    fn only_a_number_is_not_sure() {
        let out = run(&harbor(), &[("show.s02e02", None), ("show.s02e06", Some(56.8))]);
        assert_eq!(slot(&out[0]), ("S02E02".into(), false));
        assert_eq!(slot(&out[1]), ("S02E06".into(), true));
        assert_eq!(out[1].matched().unwrap().reason, Reason::NumberAndRuntime);
    }

    #[test]
    fn neighbors_carry_a_shift() {
        // A double first episode counts as two on the disc.
        let out = run(
            &harbor(),
            &[
                ("s02e03 - Slack Water", None),
                ("s02e04", None),
                ("s02e05 - Fog Signal", None),
                ("s02e06", None),
                ("s02e08 - Breakwater", None),
            ],
        );
        // Off by one in the same way before and after the first gap, and by the same after the second.
        assert_eq!(slot(&out[1]), ("S02E03".into(), true));
        assert_eq!(out[1].matched().unwrap().reason, Reason::Neighbors);
        assert_eq!(slot(&out[3]), ("S02E05".into(), true));
    }

    #[test]
    fn duplicates_do_not_take_another_episode() {
        let out = run(&harbor(), &[("s02e02 - Slack Water", None), ("s02e02 - Slack Water 2160p", None)]);
        let double = out.iter().filter(|o| matches!(o, Outcome::Duplicate(s) if s.to_string() == "S02E02")).count();
        assert_eq!(double, 1);
        assert_eq!(out.iter().filter(|o| o.matched().is_some()).count(), 1);
    }

    #[test]
    fn dates_and_numbers_through_all_seasons() {
        let out = run(&harbor(), &[("Harbor Lights - 2021-01-05", None), ("[G] Harbor Lights - 05 [1080p]", None)]);
        assert_eq!(slot(&out[0]), ("S02E05".into(), true));
        // The fifth of all is the second of season 2.
        assert_eq!(slot(&out[1]), ("S02E02".into(), false));
    }

    #[test]
    fn two_episodes_in_one_file() {
        let out = run(&harbor(), &[("s02e02e03", Some(98.0)), ("s02e04 - Fog Signal", None)]);
        let m = out[0].matched().unwrap();
        assert_eq!(m.slots, [Slot::new(2, 2), Slot::new(2, 3)]);
        assert!(m.sure);
        assert_eq!(slot(&out[1]).0, "S02E04");
    }

    #[test]
    fn two_parters_stay_apart() {
        let episodes = [ep(1, 1, "Landfall (1)", 45), ep(1, 2, "Landfall (2)", 45)];
        let out = run(&episodes, &[("s01e02 - Landfall Part 1", None), ("s01e03 - Landfall Part II", None)]);
        assert_eq!(slot(&out[0]), ("S01E01".into(), true));
        assert_eq!(slot(&out[1]), ("S01E02".into(), true));
    }

    #[test]
    fn unknown_files_stay_unmatched() {
        assert_eq!(run(&harbor(), &[("Making of", None)]), [Outcome::Unmatched]);
    }

    #[test]
    fn long_shows_are_quick() {
        let episodes: Vec<_> = (1..=1200).map(|n| ep(1, n, "", 24)).collect();
        let files: Vec<_> = (1..=1200).map(|n| file(&format!("Show - {n:04}"), Some(24.0))).collect();
        let start = std::time::Instant::now();
        let out = Matcher::new(&episodes).run(&files);
        assert!(out.iter().zip(1..).all(|(o, n)| o.matched().is_some_and(|m| m.slots[0].number == n)));
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}
