//! Finds out which show on TMDB a group of files is.

use crate::{
    Candidate, Error, Group, Matcher, Outcome, Reason, Show, Tmdb, obvious,
    text::{is_generic, normalize, similarity},
};

pub struct Choice {
    pub candidate: Candidate,
    /// How many files have the title of an episode, and how many have a title at all.
    pub titles: Option<(usize, usize)>,
}

pub enum Lookup {
    Found(Show),
    /// The person decides. The best one is first.
    Unclear(Vec<Choice>),
}

fn has_title(name: &str) -> bool {
    !is_generic(&normalize(name))
}

/// How many files have titles that fit this show.
pub fn fitting(group: &Group, show: &Show) -> (usize, usize) {
    let titled = group.files.iter().filter(|f| has_title(&f.parsed.title)).count();
    let out = Matcher::new(&show.episodes).run(&group.files);
    let by_title = |o: &&Outcome| match o {
        Outcome::Matched(m) => m.reason == Reason::Title,
        Outcome::Duplicate(_) => true,
        Outcome::Outside(_) | Outcome::Unmatched => false,
    };
    (out.iter().filter(by_title).count().min(titled), titled)
}

/// Compares the episodes of the likeliest shows with the files.
pub fn compare(tmdb: &Tmdb, group: &Group, mut found: Vec<Candidate>) -> Result<Vec<Choice>, Error> {
    let name = normalize(&group.folder.show);
    let like = |c: &Candidate| {
        similarity(&normalize(&c.name), &name).max(similarity(&normalize(&c.original_name), &name))
            + if group.folder.year.is_some() && c.year == group.folder.year { 0.5 } else { 0.0 }
    };
    // Stable, so that among equals the order of TMDB stays, which puts popular shows first.
    found.sort_by(|a, b| like(b).total_cmp(&like(a)));
    found.truncate(8);
    let mut choices = vec![];
    for (i, candidate) in found.into_iter().enumerate() {
        let titles = if i < 4 { Some(fitting(group, &tmdb.show(candidate.id)?)) } else { None };
        choices.push(Choice { candidate, titles: titles.filter(|(_, all)| *all > 0) });
    }
    choices.sort_by_key(|c| std::cmp::Reverse(c.titles.map_or(0, |t| t.0)));
    Ok(choices)
}

pub fn lookup(tmdb: &Tmdb, group: &Group) -> Result<Lookup, Error> {
    if let Some(id) = &group.folder.id {
        match tmdb.resolve(id).and_then(|id| tmdb.show(id)) {
            Ok(show) => return Ok(Lookup::Found(show)),
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    let found = tmdb.search(&group.folder.show, group.folder.year)?;
    if let Some(c) = obvious(&group.folder.show, group.folder.year, &found) {
        return Ok(Lookup::Found(tmdb.show(c.id)?));
    }
    let choices = compare(tmdb, group, found)?;
    // Titles settle it when most fit one show and hardly any fit another.
    if let Some((best, all)) = choices.first().and_then(|c| c.titles) {
        let second = choices.get(1).and_then(|c| c.titles).map_or(0, |t| t.0);
        if best >= 2 && best * 10 >= all * 6 && second * 4 <= best {
            return Ok(Lookup::Found(tmdb.show(choices[0].candidate.id)?));
        }
    }
    Ok(Lookup::Unclear(choices))
}
