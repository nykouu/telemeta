//! What the name of a file or folder says about the episode in it.

use crate::Date;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub show: String,
    pub year: Option<u16>,
    pub season: Option<u32>,
    /// More than one for a file that holds several episodes.
    pub episodes: Vec<u32>,
    pub date: Option<Date>,
    pub title: String,
}

/// An ID that people and tools put into folder names, such as `{tmdb-1234}`.
#[derive(Clone, Debug, PartialEq)]
pub enum ExternalId {
    Tmdb(u64),
    Tvdb(String),
    Imdb(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folder {
    pub show: String,
    pub year: Option<u16>,
    pub id: Option<ExternalId>,
    /// Set for folders such as `Show.S02.1080p`, that hold a download and are no show folder.
    pub release: bool,
    pub season: Option<u32>,
}

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).unwrap());
    };
}

pattern!(SXXEXX, r"(?i)(?:^|[^a-z0-9])s(\d{1,4})[ ._-]{0,3}e(\d{1,4})((?:-?e\d{1,4})+|-\d{1,3}(?:$|[^0-9pi]))?");
pattern!(CROSS, r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})(?:$|[^0-9])");
pattern!(WORDS, r"(?i)(?:season|series)[ ._-]*(\d{1,3})[ ._,-]*(?:episode|ep)[ ._-]*(\d{1,4})");
pattern!(DATE, r"(?:^|[^0-9])((?:19|20)\d\d)[ ._-](\d\d)[ ._-](\d\d)(?:$|[^0-9])");
pattern!(EPISODE, r"(?i)(?:^|[^a-z0-9])(?:episode|ep|e)[ ._-]?(\d{1,4})(?:$|[^0-9a-z])");
pattern!(DASHED, r"(?i) - (\d{1,4})(?:v\d)?(?:$|[ \[(])");
pattern!(LEADING, r"^(\d{1,3})(?:[ ._-]+|$)");
pattern!(NUMBER, r"\d+");
pattern!(GROUP, r"^\s*\[[^\]]*\]\s*");
pattern!(ID, r"(?i)[\{\[](tmdb|tvdb|imdb)(?:id)?[-= ]((?:tt)?\d+)[\}\]]");
pattern!(YEAR, r"^(.+?)[ (\[]+((?:19|20)\d\d)[)\]]?$");
pattern!(
    SEASON_FOLDER,
    r"(?i)^(?:season|series|staffel|saison|temporada|stagione)[ ._-]*(\d{1,4})(?:[^0-9].*)?$|^s(\d{1,2})$"
);
pattern!(SEASON_RELEASE, r"(?i)^(.+?)[ ._-]+(?:s|season[ ._-]*)(\d{1,2})(?:[ ._-]|$)");

/// Words that begin the technical part of a release name wherever they are.
const HARD: &[&str] = &[
    "2160p", "1440p", "1080p", "1080i", "720p", "576p", "540p", "480p", "480i", "uhd", "webrip", "webdl", "web-dl",
    "bluray", "blu-ray", "bdrip", "brrip", "bdremux", "remux", "hdtv", "pdtv", "dvdrip", "hdrip", "dvdscr", "amzn",
    "dsnp", "hmax", "atvp", "pcok", "x264", "x265", "h264", "h265", "hevc", "avc", "xvid", "divx", "10bit", "8bit",
    "hdr10", "aac", "ac3", "eac3", "ddp5", "dd5", "dts", "truehd", "atmos", "vostfr",
];
/// Words that can also be part of a title, and only count beside others.
const SOFT: &[&str] = &[
    "web",
    "nf",
    "hulu",
    "max",
    "dv",
    "hdr",
    "proper",
    "repack",
    "internal",
    "extended",
    "uncut",
    "multi",
    "dual",
    "audio",
    "complete",
    "dvd",
    "4k",
    "av1",
    "flac",
    "opus",
    "h",
    "remastered",
    "subbed",
    "dubbed",
    "german",
    "french",
];

/// A title without dots and without release information.
fn clean(s: &str) -> String {
    let spaced: String =
        s.chars().map(|c| if matches!(c, '.' | '_' | '[' | ']' | '{' | '}') { ' ' } else { c }).collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // `x264-GROUP` and `WEB-DL`: what is before the dash decides.
    let is = |list: &[&str], w: &str| {
        let w = bare(w);
        list.contains(&w.as_str()) || w.split_once('-').is_some_and(|(first, _)| list.contains(&first))
    };
    let end = (0..words.len()).find(|&i| {
        is(HARD, words[i]) || (is(SOFT, words[i]) && words.get(i + 1).is_some_and(|w| is(HARD, w) || is(SOFT, w)))
    });
    let kept = words[..end.unwrap_or(words.len())].join(" ");
    kept.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '(' | ',' | '~')).to_owned()
}

fn split_year(name: &str) -> (String, Option<u16>) {
    match YEAR.captures(name) {
        Some(c) => (c[1].trim_end_matches([' ', '-', '(']).to_owned(), c[2].parse().ok()),
        None => (name.to_owned(), None),
    }
}

/// Reads the name of a file, without its extension.
pub fn parse_file(stem: &str) -> Parsed {
    let stem = GROUP.replace(stem, "");
    let stem: &str = &stem;
    let number = |s: &str| s.parse::<u32>().ok();
    let mut p = Parsed::default();
    // Where the number begins and ends: the show is before it, the title after it.
    let (from, to);
    if let Some(c) = SXXEXX.captures(stem) {
        p.season = number(&c[1]);
        let first = number(&c[2]).unwrap_or(0);
        p.episodes = vec![first];
        (from, to) = (c.get(0).unwrap().start(), c.get(2).unwrap().end());
        let mut end = to;
        if let Some(rest) = c.get(3) {
            let last = NUMBER.find_iter(rest.as_str()).last();
            let value = last.and_then(|m| number(m.as_str())).unwrap_or(0);
            if value > first && value - first <= 9 {
                p.episodes = (first..=value).collect();
                end = rest.start() + last.unwrap().end();
            }
        }
        p.title = clean(&stem[end..]);
    } else if let Some(c) = CROSS.captures(stem).or_else(|| WORDS.captures(stem)) {
        p.season = number(&c[1]);
        p.episodes = number(&c[2]).into_iter().collect();
        (from, to) = (c.get(0).unwrap().start(), c.get(2).unwrap().end());
        p.title = clean(&stem[to..]);
    } else if let Some((c, date)) = DATE.captures(stem).and_then(|c| {
        let date = Date::new(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)?;
        Some((c, date))
    }) {
        p.date = Some(date);
        (from, to) = (c.get(1).unwrap().start(), c.get(3).unwrap().end());
        p.title = clean(&stem[to..]);
    } else if let Some(c) = LEADING.captures(stem).or_else(|| EPISODE.captures(stem)).or_else(|| DASHED.captures(stem))
    {
        p.episodes = number(&c[1]).into_iter().collect();
        (from, to) = (c.get(0).unwrap().start(), c.get(1).unwrap().end());
        p.title = clean(&stem[to..]);
    } else {
        // No number at all: the whole name may be the title.
        p.title = clean(stem);
        return p;
    }
    (p.show, p.year) = split_year(&clean(&stem[..from]));
    p
}

/// The season of a folder that holds one season of a show.
pub fn season_folder(name: &str) -> Option<u32> {
    let name = name.trim();
    if name.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    let c = SEASON_FOLDER.captures(name)?;
    c.get(1).or_else(|| c.get(2))?.as_str().parse().ok()
}

/// Reads the name of a folder that is not a season folder.
pub fn parse_folder(name: &str) -> Folder {
    let id = ID.captures(name).and_then(|c| {
        Some(match c[1].to_lowercase().as_str() {
            "tmdb" => ExternalId::Tmdb(c[2].parse().ok()?),
            "tvdb" => ExternalId::Tvdb(c[2].to_owned()),
            _ => ExternalId::Imdb(c[2].to_owned()),
        })
    });
    let name = ID.replace_all(name, "");
    let name = name.trim();
    if SXXEXX.is_match(name) || CROSS.is_match(name) {
        let p = parse_file(name);
        return Folder { show: p.show, year: p.year, id, release: true, season: p.season };
    }
    if let Some(c) = SEASON_RELEASE.captures(name) {
        let (show, year) = split_year(&clean(&c[1]));
        return Folder { show, year, id, release: true, season: c[2].parse().ok() };
    }
    // Dots are part of a name such as `S.W.A.T. (2017)`, and separators in `Show.Name.2017`.
    let text = if name.contains(' ') { name.to_owned() } else { clean(name) };
    let (show, year) = split_year(&text);
    Folder { show, year, id, release: false, season: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(stem: &str) -> (Option<u32>, Vec<u32>, String) {
        let p = parse_file(stem);
        (p.season, p.episodes, p.title)
    }

    #[test]
    fn common_names() {
        let p = parse_file("Harbor.Lights.2019.S02E03.Slack.Water.1080p.WEB-DL.x264-GRP");
        assert_eq!((p.show.as_str(), p.year), ("Harbor Lights", Some(2019)));
        assert_eq!((p.season, p.episodes, p.title.as_str()), (Some(2), vec![3], "Slack Water"));
        assert_eq!(numbers("Harbor Lights - 2x04 - Fog Signal"), (Some(2), vec![4], "Fog Signal".into()));
        assert_eq!(numbers("harbor lights season 1 episode 7"), (Some(1), vec![7], String::new()));
        assert_eq!(numbers("Harbor Lights (2019) - s02e02 - Slack Water"), (Some(2), vec![2], "Slack Water".into()));
        assert_eq!(numbers("04 - Fog Signal"), (None, vec![4], "Fog Signal".into()));
        assert_eq!(numbers("Fog Signal"), (None, vec![], "Fog Signal".into()));
    }

    #[test]
    fn several_episodes() {
        assert_eq!(numbers("Show.S01E01E02.Pilot.720p").1, [1, 2]);
        assert_eq!(numbers("Show - s02e17-e18 - Title").1, [17, 18]);
        assert_eq!(numbers("Show - s02e17-18 - Title"), (Some(2), vec![17, 18], "Title".into()));
        assert_eq!(numbers("Show.S02E17-1080p.x264").1, [17]);
        assert_eq!(numbers("Show.S02E17-720p").1, [17]);
    }

    #[test]
    fn titles_keep_words_that_only_look_technical() {
        assert_eq!(numbers("Show.S01E05.Internal.Affairs.720p").2, "Internal Affairs");
        assert_eq!(numbers("Show.S01E05.The.Web.HDTV").2, "The");
        assert_eq!(numbers("Show.S01E05.Webbed.HDTV").2, "Webbed");
        assert_eq!(numbers("Show.S01E05.PROPER.HDTV").2, "");
    }

    #[test]
    fn dates_and_anime() {
        let p = parse_file("The Late Desk - 2024-03-09 - Guest Name");
        assert_eq!((p.show.as_str(), p.date), ("The Late Desk", Date::new(2024, 3, 9)));
        assert_eq!(p.title, "Guest Name");
        let p = parse_file("[Group] Iron Garden - 112 [1080p][ABCD1234]");
        assert_eq!((p.show.as_str(), p.season, p.episodes), ("Iron Garden", None, vec![112]));
        assert_eq!(p.title, "");
    }

    #[test]
    fn folders() {
        assert_eq!(season_folder("Season 02"), Some(2));
        assert_eq!(season_folder("Season 1 (2019)"), Some(1));
        assert_eq!(season_folder("specials"), Some(0));
        assert_eq!(season_folder("S03"), Some(3));
        assert_eq!(season_folder("Seasoned Travelers"), None);
        let f = parse_folder("Harbor Lights (2019) {tmdb-4321}");
        assert_eq!((f.show.as_str(), f.year, f.id), ("Harbor Lights", Some(2019), Some(ExternalId::Tmdb(4321))));
        assert!(!f.release);
        let f = parse_folder("Harbor.Lights.S02.1080p.BluRay.x265-GRP");
        assert_eq!((f.show.as_str(), f.season, f.release), ("Harbor Lights", Some(2), true));
        assert_eq!(parse_folder("S.W.A.T. (2017)").show, "S.W.A.T.");
        assert_eq!(parse_folder("1923").show, "1923");
    }
}
