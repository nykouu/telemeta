//! One show with its files, between matching and renaming.

use crate::{
    Episode, Group, Home, Match, Matcher, MediaFile, Move, Numbers, Outcome, Reason, Show, Slot, order, parse_file,
    scan,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Review {
    /// The show in the order in which files are named.
    pub show: Show,
    /// The show in the order that TMDB uses itself.
    pub base: Show,
    /// Whether the numbers that files have now are of the same order as `show`.
    same_numbers: bool,
    pub home: Home,
    pub files: Vec<MediaFile>,
    pub outcomes: Vec<Outcome>,
    /// Season folders that are there already, and keep their names.
    folders: HashMap<u32, PathBuf>,
}

/// A line of a season: an episode, and the file for it.
pub struct Row<'a> {
    pub episode: &'a Episode,
    pub file: Option<usize>,
    /// The file is on the line above too, because it holds several episodes.
    pub continued: bool,
}

/// A name that Linux, Windows and network shares accept.
pub fn safe_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            ':' => out.push_str(" -"),
            '/' | '\\' | '|' => out.push('-'),
            '?' | '*' | '"' | '<' | '>' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out.trim_end_matches(['.', ' ']).to_owned()
}

fn shorten(s: &str, bytes: usize) -> &str {
    let mut end = s.len().min(bytes);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end()
}

impl Review {
    /// Matches the files. This reads from the disk, so it does not belong on the thread of the interface.
    pub fn new(group: Group, show: Show) -> Self {
        Self::in_order(group, show.clone(), show, &Numbers::Target)
    }

    /// Matches the files and names them in the order of `show`, which is `base` or made from it.
    pub fn in_order(group: Group, base: Show, show: Show, numbers: &Numbers) -> Self {
        let Group { mut files, home, .. } = group;
        let (outcomes, same_numbers) = order::sort_out(&mut files, &base, &show, numbers);
        let mut review = Self { show, base, same_numbers, home, files, outcomes, folders: HashMap::new() };
        review.find_folders();
        review
    }

    /// The same files in another order. What the person placed by hand stays the same episode.
    pub fn reordered(&self, group: Group, show: Show, numbers: &Numbers) -> Self {
        let group = Group { files: self.files.clone(), home: self.home.clone(), ..group };
        // Files that were named in the order they are shown in are known to have its numbers.
        let known = match numbers {
            Numbers::Detect { .. } if self.same_numbers && self.show.order.is_some() => {
                &Numbers::Of(Box::new(self.show.clone()))
            }
            n => n,
        };
        let mut new = Self::in_order(group, self.base.clone(), show, known);
        let by_hand = |o: &Outcome| o.matched().is_some_and(|m| m.reason == Reason::Manual);
        for (file, old) in self.outcomes.iter().enumerate().filter(|(_, o)| by_hand(o)) {
            new.outcomes[file] = order::translate(old.clone(), &self.show, &self.base, &new.show);
        }
        // Another file may have got such an episode by itself, and is one too many now.
        let mut files: Vec<usize> = (0..new.files.len()).collect();
        files.sort_by_key(|&i| !by_hand(&new.outcomes[i]));
        let mut taken = HashSet::new();
        for i in files {
            let Some(m) = new.outcomes[i].matched() else { continue };
            match m.slots.iter().find(|s| taken.contains(*s)).copied() {
                Some(slot) => new.outcomes[i] = Outcome::Duplicate(slot),
                None => taken.extend(m.slots.iter().copied()),
            }
        }
        new
    }

    fn find_folders(&mut self) {
        self.folders.clear();
        let entries = fs::read_dir(self.show_folder()).into_iter().flatten().filter_map(Result::ok);
        let mut dirs: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if let Some(season) = crate::season_folder(&name) {
                self.folders.entry(season).or_insert(dir);
            }
        }
    }

    pub fn show_folder(&self) -> PathBuf {
        match &self.home {
            Home::Existing(dir) => dir.clone(),
            Home::New(parent) => parent.join(safe_name(&self.show.title())),
        }
    }

    fn season_dir(&self, season: u32) -> PathBuf {
        self.folders.get(&season).cloned().unwrap_or_else(|| {
            let name = if season == 0 { "Specials".to_owned() } else { format!("Season {season:02}") };
            self.show_folder().join(name)
        })
    }

    fn title_of(&self, slot: Slot) -> &str {
        let e = self.show.episodes.iter().find(|e| Slot::new(e.season, e.number) == slot);
        e.map_or("", |e| e.title.as_str())
    }

    /// The name for Plex, without an extension.
    fn stem(&self, slots: &[Slot]) -> String {
        let first = slots[0];
        let mut name = format!("{} - S{:02}E{:02}", self.show.title(), first.season, first.number);
        if let [_, .., last] = slots {
            name += &format!("-E{:02}", last.number);
        }
        let titles: Vec<&str> = slots.iter().map(|s| self.title_of(*s)).filter(|t| !t.is_empty()).collect();
        if !titles.is_empty() {
            name += &format!(" - {}", titles.join(" + "));
        }
        // Most file systems take 255 bytes, and subtitles add some of their own.
        safe_name(shorten(&safe_name(&name), 220))
    }

    pub fn destination(&self, file: usize) -> Option<PathBuf> {
        let m = self.outcomes[file].matched()?;
        let mut name = self.stem(&m.slots);
        if let Some(e) = self.files[file].path.extension() {
            name += &format!(".{}", e.to_string_lossy());
        }
        Some(self.season_dir(m.slots[0].season).join(name))
    }

    /// Whether Plex would show the file as another episode, or not find it.
    pub fn renumbered(&self, file: usize) -> bool {
        let Some(m) = self.outcomes[file].matched() else { return false };
        let f = &self.files[file];
        let numbers: Vec<u32> = m.slots.iter().map(|s| s.number).collect();
        f.parsed.season != Some(m.slots[0].season) || f.parsed.episodes != numbers
    }

    /// The folder the file leaves, when it leaves one.
    pub fn leaves(&self, file: usize) -> Option<&Path> {
        let m = self.outcomes[file].matched()?;
        let dir = self.files[file].path.parent()?;
        (dir != self.season_dir(m.slots[0].season)).then_some(dir)
    }

    /// Whether renaming does something to this file. With `tidy`, names that Plex understands already
    /// are made alike too.
    pub fn changes(&self, file: usize, tidy: bool) -> bool {
        self.renumbered(file)
            || self.leaves(file).is_some()
            || (tidy && self.destination(file).is_some_and(|d| d != self.files[file].path))
    }

    /// Files that are renamed now: those with changes that are sure.
    pub fn ready(&self, tidy: bool) -> Vec<usize> {
        let sure = |i: &usize| self.outcomes[*i].matched().is_some_and(|m| m.sure);
        (0..self.files.len()).filter(sure).filter(|&i| self.changes(i, tidy)).collect()
    }

    /// Files somebody should look at.
    pub fn doubtful(&self) -> Vec<usize> {
        (0..self.files.len()).filter(|&i| !self.outcomes[i].matched().is_some_and(|m| m.sure)).collect()
    }

    pub fn file_at(&self, slot: Slot) -> Option<usize> {
        self.outcomes.iter().position(|o| o.matched().is_some_and(|m| m.slots.contains(&slot)))
    }

    pub fn rows(&self, season: u32) -> Vec<Row<'_>> {
        self.show
            .season(season)
            .map(|episode| {
                let slot = Slot::new(season, episode.number);
                let file = self.file_at(slot);
                let first = file.and_then(|f| self.outcomes[f].matched()).map(|m| m.slots[0]);
                Row { episode, file, continued: first.is_some_and(|f| f != slot) }
            })
            .collect()
    }

    /// Files that are no episode, or one that another file already is.
    pub fn leftover(&self) -> Vec<usize> {
        (0..self.files.len()).filter(|&i| self.outcomes[i].matched().is_none()).collect()
    }

    pub fn confirm(&mut self, file: usize) {
        if let Outcome::Matched(m) = &mut self.outcomes[file] {
            m.sure = true;
        }
    }

    pub fn confirm_season(&mut self, season: u32) {
        for o in &mut self.outcomes {
            if let Outcome::Matched(m) = o
                && m.slots[0].season == season
            {
                m.sure = true;
            }
        }
    }

    /// Makes a file the episode at `slot`. A file that is there takes its place.
    pub fn place(&mut self, file: usize, slot: Slot) {
        let before = self.outcomes[file].clone();
        if before.matched().is_some_and(|m| m.slots == [slot]) {
            return self.confirm(file);
        }
        let manual = |slots| Outcome::Matched(Match { slots, reason: Reason::Manual, sure: true });
        if let Some(other) = self.file_at(slot).filter(|o| *o != file) {
            let one = |o: &Outcome| o.matched().is_some_and(|m| m.slots.len() == 1);
            self.outcomes[other] = if one(&before) && one(&self.outcomes[other]) {
                manual(before.matched().unwrap().slots.clone())
            } else {
                Outcome::Unmatched
            };
        }
        self.outcomes[file] = manual(vec![slot]);
    }

    /// Moves a file to the episode of a season that fits it best. `None` when all have a file.
    pub fn place_in_season(&mut self, file: usize, season: u32) -> Option<Slot> {
        let free = |s: Slot| self.file_at(s).is_none();
        let mut known = self.files[file].clone();
        if !self.same_numbers {
            // Its number is of another order, and would lead to a wrong episode.
            known.parsed.episodes.clear();
        }
        let slot = Matcher::new(&self.show.episodes).best_in(&known, season, free)?;
        self.place(file, slot);
        Some(slot)
    }

    pub fn remove(&mut self, file: usize) {
        self.outcomes[file] = Outcome::Unmatched;
    }

    /// The moves for some files, with the subtitles and pictures that belong to them.
    pub fn moves(&self, files: &[usize]) -> Vec<Move> {
        let mut out = vec![];
        for &i in files {
            let Some(to) = self.destination(i) else { continue };
            let f = &self.files[i];
            let old = f.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let new = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            for b in &f.beside {
                let name = b.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if let Some(rest) = name.strip_prefix(&old) {
                    out.push(Move { from: b.clone(), to: to.with_file_name(format!("{new}{rest}")) });
                }
            }
            out.push(Move { from: f.path.clone(), to });
        }
        out
    }

    /// Follows files to their new places, after they were moved.
    pub fn moved(&mut self, moves: &[Move]) {
        let to = |p: &PathBuf| moves.iter().find(|m| m.from == *p).map_or_else(|| p.clone(), |m| m.to.clone());
        let home = self.show_folder();
        for f in &mut self.files {
            let path = to(&f.path);
            if path != f.path {
                f.parsed = parse_file(&path.file_stem().unwrap_or_default().to_string_lossy());
                f.folder_season = path.parent().and_then(Path::file_name).and_then(scan::season_of);
                f.path = path;
            }
            f.beside = f.beside.iter().map(to).collect();
        }
        if home.is_dir() {
            self.home = Home::Existing(home);
        }
        self.find_folders();
        self.same_numbers |= (0..self.files.len()).all(|i| !self.renumbered(i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, History, Order, OrderKind};
    use std::collections::BTreeMap;

    fn show() -> Show {
        let e = |season, number, title: &str| Episode::new(season, number, title, Date::new(2020, 1, 1), None);
        Show {
            id: 1,
            name: "Harbor: Lights".into(),
            year: Some(2019),
            poster: None,
            episodes: vec![
                e(1, 1, "Arrivals"),
                e(2, 1, "Low Tide"),
                e(2, 2, "Slack Water"),
                e(2, 3, "Fog Signal"),
                e(2, 4, "Who Goes There?"),
                e(0, 1, "The Long Winter"),
            ],
            order: None,
            names: BTreeMap::new(),
        }
    }

    /// Season 2 with the special in third place, and without "Arrivals".
    fn dvd() -> Show {
        let base = show();
        let titles = ["Slack Water", "Low Tide", "The Long Winter", "Fog Signal", "Who Goes There?"];
        let place = |(title, number): (&str, u32)| {
            let e = base.episodes.iter().find(|e| e.title == title).unwrap();
            Episode { season: 2, number, ..e.clone() }
        };
        let order = Order {
            id: "dvd".into(),
            name: "DVD Order".into(),
            kind: OrderKind::Dvd,
            description: String::new(),
            seasons: 1,
            episodes: 5,
        };
        Show { episodes: titles.into_iter().zip(1..).map(place).collect(), order: Some(order), ..show() }
    }

    fn slots(r: &Review) -> Vec<String> {
        let one = |o: &Outcome| match o {
            Outcome::Matched(m) => m.slots.iter().map(Slot::to_string).collect::<Vec<_>>().join("+"),
            o => format!("{o:?}"),
        };
        r.outcomes.iter().map(one).collect()
    }

    const DETECT: Numbers = Numbers::Detect { otherwise_target: false };
    const REMEMBERED: Numbers = Numbers::Detect { otherwise_target: true };

    #[test]
    fn titles_lead_to_the_other_order() {
        let (_dir, groups) = open(&[
            "Harbor Lights/Season 1/s01e01 - Arrivals.mkv",
            "Harbor Lights/Season 2/s02e01 - Low Tide.mkv",
            "Harbor Lights/Season 2/s02e02 - Slack Water.mkv",
            "Harbor Lights/Season 2/s02e03.mkv",
            "Harbor Lights/Specials/s00e01 - The Long Winter.mkv",
        ]);
        let r = Review::in_order(groups[0].clone(), show(), dvd(), &DETECT);
        // "s02e03" is of the order that the titles beside it follow: Fog Signal, which is fourth now.
        assert_eq!(slots(&r), ["Outside(\"Arrivals\")", "S02E02", "S02E01", "S02E04", "S02E03"]);
        assert_eq!(names(&r)[4], "Season 2/Harbor - Lights (2019) - S02E03 - The Long Winter.mkv");
        assert_eq!(r.leftover(), [0]);
    }

    #[test]
    fn numbers_of_the_other_order() {
        let (_dir, groups) = open(&["Harbor Lights/s02e01.mkv", "Harbor Lights/s02e04.mkv"]);
        let run = |target, numbers| slots(&Review::in_order(groups[0].clone(), show(), target, &numbers));
        // Files of a DVD that are to be named as TMDB does, which is what Plex expects.
        assert_eq!(run(show(), Numbers::Of(Box::new(dvd()))), ["S02E02", "S02E03"]);
        assert_eq!(run(dvd(), Numbers::Target), ["S02E01", "S02E04"]);
        // Nothing but numbers: taken for those of TMDB, unless the other order was in use before.
        assert_eq!(run(dvd(), DETECT), ["S02E02", "S02E05"]);
        assert_eq!(run(dvd(), REMEMBERED), ["S02E01", "S02E04"]);
        // One title settles it for the others.
        let (_dir, titled) = open(&["Harbor Lights/s02e01 - Slack Water.mkv", "Harbor Lights/s02e04.mkv"]);
        assert_eq!(slots(&Review::in_order(titled[0].clone(), show(), dvd(), &DETECT)), ["S02E01", "S02E04"]);
    }

    #[test]
    fn there_and_back_again() {
        let (dir, groups) = open(&[
            "Harbor Lights/Season 2/s02e01 - Low Tide.mkv",
            "Harbor Lights/Season 2/s02e02 - Slack Water.mkv",
            "Harbor Lights/Season 2/bonus.mkv",
        ]);
        let mut r = Review::new(groups[0].clone(), show());
        let bonus = r.files.iter().position(|f| f.name() == "bonus.mkv").unwrap();
        r.place(bonus, Slot::new(0, 1));
        let mut d = r.reordered(groups[0].clone(), dvd(), &DETECT);
        assert_eq!(d.file_at(Slot::new(2, 3)), Some(bonus));
        let moves = d.moves(&d.ready(false));
        History::new(dir.path().join("h")).apply(&moves, 3, &[]).unwrap();
        d.moved(&moves);
        assert!(d.ready(true).is_empty());
        // Read again in the order that was remembered, nothing is left to do.
        let again = scan(&dir.path().join("TV")).unwrap().remove(0);
        let r = Review::in_order(again.clone(), show(), dvd(), &REMEMBERED);
        assert!(r.ready(true).is_empty() && r.doubtful().is_empty(), "{:?}", slots(&r));
        // And back to that of TMDB.
        assert_eq!(slots(&r.reordered(again, show(), &DETECT)), ["S02E02", "S02E01", "S00E01"]);
    }

    #[test]
    fn left_out_of_the_order_that_files_follow() {
        let (_dir, groups) = open(&["Harbor Lights/s01e01 - Arrivals.mkv", "Harbor Lights/s02e01 - Slack Water.mkv"]);
        for numbers in [Numbers::Target, REMEMBERED] {
            let r = Review::in_order(groups[0].clone(), show(), dvd(), &numbers);
            assert_eq!(slots(&r), ["Outside(\"Arrivals\")", "S02E01"]);
        }
    }

    #[test]
    fn several_episodes_in_a_file_can_come_apart() {
        let (_dir, groups) = open(&["Harbor Lights/s02e01e02.mkv", "Harbor Lights/s02e02e03.mkv"]);
        let run = |i: usize| {
            let group = Group { files: vec![groups[0].files[i].clone()], ..groups[0].clone() };
            slots(&Review::in_order(group, show(), dvd(), &Numbers::Of(Box::new(show())))).remove(0)
        };
        assert_eq!(run(0), "S02E01+S02E02");
        assert_eq!(run(1), "Outside(\"Slack Water + Fog Signal\")");
    }

    fn open(files: &[&str]) -> (tempfile::TempDir, Vec<Group>) {
        let dir = tempfile::tempdir().unwrap();
        for f in files {
            let p = dir.path().join("TV").join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, f).unwrap();
        }
        let groups = scan(&dir.path().join("TV")).unwrap();
        (dir, groups)
    }

    fn names(r: &Review) -> Vec<String> {
        let base = r.show_folder();
        let d = |i| r.destination(i).map_or("-".into(), |d| d.strip_prefix(&base).unwrap().display().to_string());
        (0..r.files.len()).map(d).collect()
    }

    #[test]
    fn from_a_messy_folder_to_plex_and_back() {
        let (dir, groups) = open(&[
            "Harbor Lights/Season 2/harbor.lights.s02e01.low.tide.mkv",
            "Harbor Lights/Season 2/harbor.lights.s02e02.fog.signal.mkv",
            "Harbor Lights/Season 2/harbor.lights.s02e02.fog.signal.en.forced.srt",
            "Harbor Lights/Season 2/harbor.lights.s02e03.slack.water.mkv",
            "Harbor Lights/Season 2/harbor.lights.s02e05.the.long.winter.mkv",
            "Harbor Lights/Season 2/notes.txt",
        ]);
        let [group] = &groups[..] else { panic!("{groups:?}") };
        let mut r = Review::new(group.clone(), show());
        assert_eq!(
            names(&r),
            [
                "Season 2/Harbor - Lights (2019) - S02E01 - Low Tide.mkv",
                "Season 2/Harbor - Lights (2019) - S02E03 - Fog Signal.mkv",
                "Season 2/Harbor - Lights (2019) - S02E02 - Slack Water.mkv",
                "Specials/Harbor - Lights (2019) - S00E01 - The Long Winter.mkv",
            ]
        );
        // The first is right already. It is only renamed when names should be alike.
        assert_eq!(r.ready(false), [1, 2, 3]);
        assert_eq!(r.ready(true), [0, 1, 2, 3]);

        let moves = r.moves(&r.ready(false));
        let history = History::new(dir.path().join("history"));
        let batch = history.apply(&moves, 3, &[dir.path().join("TV")]).unwrap();
        r.moved(&moves);
        assert!(r.files.iter().all(|f| f.path.exists()));
        assert_eq!(r.ready(false), [0usize; 0]);
        let season = r.show_folder().join("Season 2");
        assert!(season.join("Harbor - Lights (2019) - S02E03 - Fog Signal.en.forced.srt").exists());
        assert!(season.join("notes.txt").exists());
        assert_eq!(history.undo(&batch), 0);
        assert!(season.join("harbor.lights.s02e02.fog.signal.en.forced.srt").exists());
        assert!(!r.show_folder().join("Specials").exists());

        // What was renamed is understood when it is read again.
        history.apply(&moves, 3, &[dir.path().join("TV")]).unwrap();
        let again = Review::new(scan(&dir.path().join("TV")).unwrap().remove(0), show());
        assert_eq!((again.ready(false).len(), again.doubtful().len()), (0, 0));
    }

    #[test]
    fn shows_in_a_downloads_folder() {
        let (dir, groups) = open(&[
            "Harbor.Lights.S01E01.Arrivals.1080p/harbor.lights.s01e01.arrivals.mkv",
            "Harbor.Lights.S02.1080p.WEB/01 - Low Tide.mkv",
            "Harbor.Lights.S02.1080p.WEB/02 - Slack Water.mkv",
            "Harbor.Lights.S02.1080p.WEB/Sample/sample.mkv",
            "Night.Ferry.S01E01.mkv",
            "Night Ferry (2015)/Season 01/Night Ferry - S01E02.mkv",
            "Kettle/Season 1/Kettle - 1x01.mkv",
        ]);
        let tv = dir.path().join("TV");
        let got: Vec<_> = groups.iter().map(|g| (g.folder.show.as_str(), g.files.len(), g.home.clone())).collect();
        assert_eq!(
            got,
            [
                ("Harbor Lights", 3, Home::New(tv.clone())),
                ("Kettle", 1, Home::Existing(tv.join("Kettle"))),
                ("Night Ferry", 2, Home::Existing(tv.join("Night Ferry (2015)"))),
            ]
        );
        let r = Review::new(groups[0].clone(), show());
        assert_eq!(r.show_folder(), tv.join("Harbor - Lights (2019)"));
        assert_eq!(names(&r)[1], "Season 02/Harbor - Lights (2019) - S02E01 - Low Tide.mkv");
        assert_eq!(r.ready(false).len(), 3);
    }

    #[test]
    fn a_show_or_a_season_can_be_opened_itself() {
        let (dir, _) = open(&["Harbor Lights/Season 2/s02e01.mkv", "Harbor Lights/Season 2/s02e02.mkv"]);
        let show_dir = dir.path().join("TV/Harbor Lights");
        for root in [show_dir.clone(), show_dir.join("Season 2")] {
            let groups = scan(&root).unwrap();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].home, Home::Existing(show_dir.clone()));
            assert_eq!(groups[0].folder.show, "Harbor Lights");
        }
    }

    #[test]
    fn moving_by_hand() {
        let (_dir, groups) = open(&[
            "Harbor Lights/Season 2/s02e01 - Low Tide.mkv",
            "Harbor Lights/Season 2/s02e02 - Slack Water.mkv",
            "Harbor Lights/Season 2/bonus.mkv",
        ]);
        let mut r = Review::new(groups[0].clone(), show());
        let at = |r: &Review, n: &str| r.files.iter().position(|f| f.name().starts_with(n)).unwrap();
        let (one, two, bonus) = (at(&r, "s02e01"), at(&r, "s02e02"), at(&r, "bonus"));
        assert_eq!(r.leftover(), [bonus]);
        // Two files trade places.
        r.place(one, Slot::new(2, 2));
        assert_eq!(r.file_at(Slot::new(2, 1)), Some(two));
        // To another season, where only one episode is free.
        assert_eq!(r.place_in_season(bonus, 0), Some(Slot::new(0, 1)));
        assert_eq!(r.place_in_season(one, 0), None);
        assert_eq!(r.file_at(Slot::new(2, 2)), Some(one));
        // A file without a place pushes another one out.
        r.remove(bonus);
        r.place(bonus, Slot::new(2, 2));
        assert_eq!(r.leftover(), [one]);
        assert!(r.doubtful().contains(&one));
    }

    #[test]
    fn names_work_everywhere() {
        assert_eq!(safe_name("Who/What: Where?"), "Who-What - Where");
        assert_eq!(safe_name("To Be Continued..."), "To Be Continued");
        let (_dir, groups) = open(&["Harbor Lights/s02e03e04.mkv"]);
        let r = Review::new(groups[0].clone(), show());
        assert_eq!(names(&r), ["Season 02/Harbor - Lights (2019) - S02E03-E04 - Fog Signal + Who Goes There.mkv"]);
        assert!(r.rows(2)[3].continued);
        assert!(shorten(&"é".repeat(300), 221).len() <= 221);
    }
}
