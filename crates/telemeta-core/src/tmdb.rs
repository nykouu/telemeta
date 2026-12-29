//! Shows and episodes from The Movie Database.

use crate::{
    Date, Slot,
    parse::{ExternalId, season_folder},
    text::normalize,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt, fs,
    io::Read,
    path::PathBuf,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// TMDB does not accept the key.
    Key,
    Offline(String),
    NotFound,
    Answer(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Key => write!(f, "TMDB does not accept the key"),
            Self::Offline(e) => write!(f, "TMDB cannot be reached: {e}"),
            Self::NotFound => write!(f, "not on TMDB"),
            Self::Answer(e) => write!(f, "unexpected answer from TMDB: {e}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub id: u64,
    pub name: String,
    pub original_name: String,
    pub year: Option<u16>,
    pub overview: String,
    pub poster: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    pub season: u32,
    pub number: u32,
    pub title: String,
    pub date: Option<Date>,
    pub minutes: Option<u32>,
    /// Its place in the order that TMDB uses itself, by which it is known in every other order.
    pub origin: Slot,
}

impl Episode {
    /// An episode in the order that TMDB uses itself.
    pub fn new(season: u32, number: u32, title: &str, date: Option<Date>, minutes: Option<u32>) -> Self {
        Self { season, number, title: title.to_owned(), date, minutes, origin: Slot::new(season, number) }
    }

    pub fn slot(&self) -> Slot {
        Slot::new(self.season, self.number)
    }
}

/// What an episode group on TMDB is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderKind {
    AirDate,
    Absolute,
    Dvd,
    Digital,
    StoryArc,
    Production,
    Tv,
    Other,
}

/// Another order of the episodes of a show, which TMDB calls an episode group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: String,
    pub name: String,
    pub kind: OrderKind,
    pub description: String,
    pub seasons: u32,
    pub episodes: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub id: u64,
    pub name: String,
    pub year: Option<u16>,
    pub poster: Option<String>,
    /// By season, with specials (season 0) last.
    pub episodes: Vec<Episode>,
    /// `None` for the order that TMDB uses itself.
    pub order: Option<Order>,
    /// Names of seasons that are more than "Season 2", such as story arcs.
    pub names: BTreeMap<u32, String>,
}

impl Show {
    /// Season numbers, with specials first as Plex shows them.
    pub fn seasons(&self) -> Vec<u32> {
        let mut s: Vec<u32> = self.episodes.iter().map(|e| e.season).collect();
        s.sort_unstable();
        s.dedup();
        s
    }

    pub fn season(&self, season: u32) -> impl Iterator<Item = &Episode> {
        self.episodes.iter().filter(move |e| e.season == season)
    }

    /// `Harbor Lights (2019)`, as Plex recommends.
    pub fn title(&self) -> String {
        match self.year {
            Some(y) => format!("{} ({y})", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Clone)]
pub struct Tmdb {
    agent: ureq::Agent,
    base: String,
    images: String,
    key: String,
    language: String,
    cache: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Results {
    results: Vec<RawShow>,
}

#[derive(Deserialize)]
struct Found {
    tv_results: Vec<RawShow>,
}

#[derive(Deserialize)]
struct RawShow {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    original_name: String,
    first_air_date: Option<String>,
    #[serde(default)]
    overview: String,
    poster_path: Option<String>,
    #[serde(default)]
    seasons: Vec<RawSeason>,
}

#[derive(Deserialize)]
struct RawSeason {
    season_number: u32,
    #[serde(default)]
    episodes: Vec<RawEpisode>,
}

#[derive(Deserialize)]
struct RawEpisode {
    episode_number: u32,
    #[serde(default)]
    name: Option<String>,
    air_date: Option<String>,
    runtime: Option<u32>,
}

#[derive(Deserialize)]
struct RawOrders {
    #[serde(default)]
    results: Vec<RawOrder>,
}

#[derive(Deserialize)]
struct RawOrder {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    episode_count: u32,
    #[serde(default)]
    group_count: u32,
    #[serde(default, rename = "type")]
    kind: u8,
    /// Only there when one order is asked for.
    #[serde(default)]
    groups: Vec<RawGroup>,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    name: String,
    #[serde(default)]
    order: u32,
    #[serde(default)]
    episodes: Vec<RawPlace>,
}

#[derive(Deserialize)]
struct RawPlace {
    #[serde(default)]
    order: u32,
    season_number: u32,
    #[serde(flatten)]
    episode: RawEpisode,
}

impl RawOrder {
    fn order(&self) -> Order {
        Order {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: match self.kind {
                1 => OrderKind::AirDate,
                2 => OrderKind::Absolute,
                3 => OrderKind::Dvd,
                4 => OrderKind::Digital,
                5 => OrderKind::StoryArc,
                6 => OrderKind::Production,
                7 => OrderKind::Tv,
                _ => OrderKind::Other,
            },
            description: self.description.clone().unwrap_or_default(),
            seasons: self.group_count,
            episodes: self.episode_count,
        }
    }
}

/// The season number for each group. Their names say it best. The `order` of TMDB begins at 0 for
/// specials, but also in some groups that have none.
fn season_numbers(groups: &[RawGroup]) -> Vec<u32> {
    let distinct = |n: &[u32]| n.iter().collect::<HashSet<_>>().len() == n.len();
    let named: Option<Vec<u32>> = groups.iter().map(|g| season_folder(&g.name)).collect();
    if let Some(numbers) = named.filter(|n| distinct(n)) {
        return numbers;
    }
    let special = |g: &RawGroup| {
        let name = normalize(&g.name);
        name.split(' ').any(|w| matches!(w, "special" | "specials" | "extra" | "extras" | "ova" | "ovas"))
    };
    let shift = u32::from(groups.iter().any(|g| g.order == 0 && !special(g)));
    let numbers: Vec<u32> = groups.iter().map(|g| g.order + shift).collect();
    if distinct(&numbers) { numbers } else { (1..).take(groups.len()).collect() }
}

/// The episodes of a show in another order.
fn arrange(show: &Show, mut raw: RawOrder) -> Show {
    let known: HashMap<Slot, &Episode> = show.episodes.iter().map(|e| (e.origin, e)).collect();
    raw.groups.sort_by_key(|g| g.order);
    let numbers = season_numbers(&raw.groups);
    let (mut episodes, mut names) = (vec![], BTreeMap::new());
    for (group, season) in raw.groups.iter_mut().zip(numbers) {
        if season_folder(&group.name).is_none() && !group.name.trim().is_empty() {
            names.insert(season, group.name.trim().to_owned());
        }
        group.episodes.sort_by_key(|e| e.order);
        for (place, number) in group.episodes.iter().zip(1..) {
            let origin = Slot::new(place.season_number, place.episode.episode_number);
            let e = &place.episode;
            // The list of the show has the titles in the right language, and the running times.
            let new = known.get(&origin).map_or_else(
                || Episode {
                    season,
                    number,
                    title: e.name.clone().unwrap_or_default(),
                    date: e.air_date.as_deref().and_then(Date::parse),
                    minutes: e.runtime.filter(|m| *m > 0),
                    origin,
                },
                |e| Episode { season, number, ..(*e).clone() },
            );
            episodes.push(new);
        }
    }
    episodes.sort_by_key(|e| (e.season == 0, e.season, e.number));
    Show { episodes, names, order: Some(raw.order()), ..show.clone() }
}

fn year(date: Option<&str>) -> Option<u16> {
    date?.get(..4)?.parse().ok()
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl Tmdb {
    /// `key` is either of the two that TMDB gives out: the API key or the read access token.
    pub fn new(key: &str, language: &str, cache: Option<PathBuf>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .user_agent(concat!("Telemeta/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let from = |name: &str, or: &str| std::env::var(name).unwrap_or_else(|_| or.to_owned());
        Self {
            agent,
            base: from("TELEMETA_TMDB_URL", "https://api.themoviedb.org/3"),
            images: from("TELEMETA_TMDB_IMAGES", "https://image.tmdb.org/t/p"),
            key: key.trim().to_owned(),
            language: language.to_owned(),
            cache,
        }
    }

    #[cfg(test)]
    fn at(mut self, base: &str) -> Self {
        base.clone_into(&mut self.base);
        self
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &str) -> Result<T, Error> {
        let mut url = format!("{}/{path}?language={}{query}", self.base, encode(&self.language));
        // The API key is 32 characters, the token is a long text for a header.
        let token = self.key.len() > 40;
        if !token {
            url += &format!("&api_key={}", encode(&self.key));
        }
        for attempt in 0..4 {
            let mut request = self.agent.get(&url);
            if token {
                request = request.header("Authorization", format!("Bearer {}", self.key));
            }
            let mut answer = request.call().map_err(|e| match e {
                // The address holds the key, so it is not shown.
                ureq::Error::BadUri(_) => Error::Key,
                e => Error::Offline(e.to_string()),
            })?;
            match answer.status().as_u16() {
                200 => {
                    let text = answer
                        .body_mut()
                        .with_config()
                        .limit(64 << 20)
                        .read_to_string()
                        .map_err(|e| Error::Offline(e.to_string()))?;
                    return serde_json::from_str(&text).map_err(|e| Error::Answer(e.to_string()));
                }
                401 | 403 => return Err(Error::Key),
                404 => return Err(Error::NotFound),
                429 | 500.. if attempt < 3 => {
                    let wait = answer.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
                    std::thread::sleep(Duration::from_secs(wait.unwrap_or(1 << attempt).min(10)));
                }
                code => return Err(Error::Answer(format!("status {code}"))),
            }
        }
        unreachable!("the last attempt returns")
    }

    /// Checks the key, without looking anything up.
    pub fn check(&self) -> Result<(), Error> {
        self.get::<serde_json::Value>("configuration", "").map(drop)
    }

    pub fn search(&self, name: &str, year_hint: Option<u16>) -> Result<Vec<Candidate>, Error> {
        let mut query = format!("&query={}", encode(name));
        if let Some(y) = year_hint {
            query += &format!("&first_air_date_year={y}");
        }
        let found: Results = self.get("search/tv", &query)?;
        if found.results.is_empty() && year_hint.is_some() {
            // Folders often have the year of the season, not of the show.
            return self.search(name, None);
        }
        Ok(found.results.into_iter().map(candidate).collect())
    }

    pub fn resolve(&self, id: &ExternalId) -> Result<u64, Error> {
        let (id, source) = match id {
            ExternalId::Tmdb(id) => return Ok(*id),
            ExternalId::Tvdb(id) => (id, "tvdb_id"),
            ExternalId::Imdb(id) => (id, "imdb_id"),
        };
        let found: Found = self.get(&format!("find/{}", encode(id)), &format!("&external_source={source}"))?;
        found.tv_results.first().map(|s| s.id).ok_or(Error::NotFound)
    }

    fn cached(&self, name: &str) -> Option<PathBuf> {
        Some(self.cache.as_ref()?.join(name))
    }

    /// A show with all of its episodes.
    pub fn show(&self, id: u64) -> Result<Show, Error> {
        const DAY: Duration = Duration::from_secs(24 * 60 * 60);
        let file = self.cached(&format!("show-{id}-{}.json", self.language.replace('/', "")));
        if let Some(file) = &file
            && fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < DAY))
            && let Some(show) = fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok())
        {
            return Ok(show);
        }
        let raw: RawShow = self.get(&format!("tv/{id}"), "")?;
        let mut numbers: Vec<u32> = raw.seasons.iter().map(|s| s.season_number).collect();
        numbers.sort_by_key(|n| (*n == 0, *n));
        numbers.dedup();
        let mut episodes = vec![];
        // TMDB answers for up to 20 seasons at a time.
        for part in numbers.chunks(20) {
            let list: Vec<String> = part.iter().map(|n| format!("season/{n}")).collect();
            let mut answer: serde_json::Map<String, serde_json::Value> =
                self.get(&format!("tv/{id}"), &format!("&append_to_response={}", list.join(",")))?;
            for (key, n) in list.iter().zip(part) {
                let Some(value) = answer.remove(key) else { continue };
                let season: RawSeason = serde_json::from_value(value).map_err(|e| Error::Answer(e.to_string()))?;
                episodes.extend(season.episodes.into_iter().map(|e| {
                    let date = e.air_date.as_deref().and_then(Date::parse);
                    let minutes = e.runtime.filter(|m| *m > 0);
                    Episode::new(*n, e.episode_number, &e.name.unwrap_or_default(), date, minutes)
                }));
            }
        }
        let show = Show {
            id,
            year: year(raw.first_air_date.as_deref()),
            name: if raw.name.is_empty() { raw.original_name } else { raw.name },
            poster: raw.poster_path,
            episodes,
            order: None,
            names: BTreeMap::new(),
        };
        if let Some(file) = &file
            && let Some(dir) = file.parent()
        {
            // The next time is slower without it, and nothing else.
            let _ = fs::create_dir_all(dir).and_then(|()| fs::write(file, serde_json::to_vec(&show)?));
        }
        Ok(show)
    }

    /// The other orders that people made for a show.
    pub fn orders(&self, id: u64) -> Result<Vec<Order>, Error> {
        let raw: RawOrders = self.get(&format!("tv/{id}/episode_groups"), "")?;
        Ok(raw.results.iter().map(RawOrder::order).filter(|o| o.episodes > 0).collect())
    }

    /// A show in one of its other orders.
    pub fn in_order(&self, show: &Show, order: &str) -> Result<Show, Error> {
        let raw: RawOrder = self.get(&format!("tv/episode_group/{}", encode(order)), "")?;
        let arranged = arrange(show, raw);
        // Somebody may have emptied it.
        if arranged.episodes.is_empty() { Err(Error::NotFound) } else { Ok(arranged) }
    }

    /// A small poster, as the bytes of a picture file.
    pub fn poster(&self, path: &str) -> Option<Vec<u8>> {
        let file = self.cached(&format!("poster{}", path.replace('/', "-")));
        if let Some(bytes) = file.as_ref().and_then(|f| fs::read(f).ok()) {
            return Some(bytes);
        }
        let mut answer = self.agent.get(format!("{}/w154{path}", self.images)).call().ok()?;
        if answer.status().as_u16() != 200 {
            return None;
        }
        let mut bytes = vec![];
        answer.body_mut().as_reader().take(4 << 20).read_to_end(&mut bytes).ok()?;
        if let Some(file) = &file {
            let _ = fs::create_dir_all(file.parent()?).and_then(|()| fs::write(file, &bytes));
        }
        Some(bytes)
    }
}

fn candidate(s: RawShow) -> Candidate {
    Candidate {
        id: s.id,
        year: year(s.first_air_date.as_deref()),
        name: if s.name.is_empty() { s.original_name.clone() } else { s.name },
        original_name: s.original_name,
        overview: s.overview,
        poster: s.poster_path,
    }
}

/// The one show that a name and year can only mean, if there is one.
pub fn obvious<'a>(name: &str, year: Option<u16>, found: &'a [Candidate]) -> Option<&'a Candidate> {
    let name = normalize(name);
    let same = |c: &&Candidate| normalize(&c.name) == name || normalize(&c.original_name) == name;
    let mut named: Vec<_> = found.iter().filter(same).collect();
    if let Some(y) = year {
        named.retain(|c| c.year == Some(y));
    }
    match named[..] {
        [one] => Some(one),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    /// Answers one request after another, and returns what was asked.
    fn server(answers: Vec<(u16, &'static str)>) -> (String, thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = thread::spawn(move || {
            let mut asked = vec![];
            for (code, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
                let mut head = lines.next().unwrap();
                for line in lines.take_while(|l| !l.is_empty()) {
                    if line.to_lowercase().starts_with("authorization") {
                        head = format!("{head} | {line}");
                    }
                }
                asked.push(head);
                write!(
                    s,
                    "HTTP/1.1 {code} x\r\ncontent-length: {}\r\nretry-after: 0\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            asked
        });
        (base, asked)
    }

    #[test]
    fn reads_all_seasons_at_once() {
        let (base, asked) = server(vec![
            (429, "{}"),
            (
                200,
                r#"{"id":7,"name":"Harbor Lights","original_name":"x","first_air_date":"2019-03-01","poster_path":null,
                "seasons":[{"season_number":0},{"season_number":1}]}"#,
            ),
            (
                200,
                r#"{"id":7,"season/1":{"season_number":1,"episodes":[
                {"episode_number":1,"name":"Low Tide","air_date":"2019-03-01","runtime":51},
                {"episode_number":2,"name":null,"air_date":"","runtime":null}]},
                "season/0":{"season_number":0,"episodes":[]}}"#,
            ),
        ]);
        let show = Tmdb::new("0123", "en-US", None).at(&base).show(7).unwrap();
        assert_eq!(show.title(), "Harbor Lights (2019)");
        assert_eq!(show.episodes.len(), 2);
        assert_eq!(show.episodes[0].date, Date::new(2019, 3, 1));
        assert_eq!(show.episodes[1].minutes, None);
        let asked = asked.join().unwrap();
        assert!(asked[1].contains("api_key=0123"));
        assert!(asked[2].contains("append_to_response=season/1,season/0"));
    }

    #[test]
    fn long_keys_go_in_a_header_and_wrong_ones_are_reported() {
        let (base, asked) = server(vec![(401, "{}")]);
        let token = "e".repeat(200);
        assert_eq!(Tmdb::new(&token, "en-US", None).at(&base).check(), Err(Error::Key));
        let asked = &asked.join().unwrap()[0];
        assert!(asked.contains(&format!("Bearer {token}")) && !asked.contains("api_key"));
    }

    #[test]
    fn other_orders() {
        let show = Show {
            id: 7,
            name: "Harbor Lights".into(),
            year: None,
            poster: None,
            episodes: vec![
                Episode::new(1, 1, "Low Tide", None, Some(51)),
                Episode::new(1, 2, "Fog Signal", None, Some(46)),
                Episode::new(0, 1, "The Long Winter", None, None),
            ],
            order: None,
            names: BTreeMap::new(),
        };
        let (base, asked) = server(vec![
            (
                200,
                r#"{"results":[{"id":"ab","name":"DVD Order","type":3,"episode_count":3,"group_count":2,"description":null},
                {"id":"cd","name":"Empty","type":6,"episode_count":0,"group_count":0}],"id":7}"#,
            ),
            (
                200,
                r#"{"id":"ab","name":"DVD Order","type":3,"episode_count":3,"group_count":2,"groups":[
                {"id":"y","name":"The Storm","order":2,"episodes":[
                  {"order":0,"season_number":0,"episode_number":1,"name":"x"}]},
                {"id":"x","name":"The Harbor","order":1,"episodes":[
                  {"order":1,"season_number":1,"episode_number":1,"name":"Marea"},
                  {"order":0,"season_number":1,"episode_number":2,"name":"Niebla"}]}]}"#,
            ),
        ]);
        let tmdb = Tmdb::new("0123", "en-US", None).at(&base);
        let orders = tmdb.orders(7).unwrap();
        assert_eq!(orders.len(), 1);
        assert_eq!((orders[0].kind, orders[0].seasons, orders[0].episodes), (OrderKind::Dvd, 2, 3));
        let dvd = tmdb.in_order(&show, &orders[0].id).unwrap();
        let got: Vec<_> = dvd.episodes.iter().map(|e| (e.slot().to_string(), e.title.as_str(), e.minutes)).collect();
        // Titles are those of the show, and the special is a regular episode here.
        let want =
            [("S01E01", "Fog Signal", Some(46)), ("S01E02", "Low Tide", Some(51)), ("S02E01", "The Long Winter", None)];
        assert_eq!(got, want.map(|(s, t, m)| (s.to_owned(), t, m)));
        assert_eq!(dvd.episodes[2].origin, Slot::new(0, 1));
        assert_eq!(dvd.names[&2], "The Storm");
        assert!(asked.join().unwrap()[1].contains("/tv/episode_group/ab?"));
    }

    #[test]
    fn numbers_of_groups() {
        let n = |groups: &[(&str, u32)]| {
            let raw = |(name, order): &(&str, u32)| RawGroup { name: (*name).into(), order: *order, episodes: vec![] };
            season_numbers(&groups.iter().map(raw).collect::<Vec<_>>())
        };
        assert_eq!(n(&[("Specials", 0), ("Season 1", 1), ("Season 2", 2)]), [0, 1, 2]);
        assert_eq!(n(&[("Season 1", 0), ("Season 2", 1)]), [1, 2]);
        assert_eq!(n(&[("Extras", 0), ("East Blue", 1)]), [0, 1]);
        assert_eq!(n(&[("East Blue", 0), ("Alabasta", 1)]), [1, 2]);
        assert_eq!(n(&[("First Cup", 1), ("Second Cup", 1)]), [1, 2]);
    }

    #[test]
    fn obvious_shows() {
        let c = |id, name: &str, year| Candidate {
            id,
            name: name.into(),
            original_name: name.into(),
            year: Some(year),
            overview: String::new(),
            poster: None,
        };
        let found = [c(1, "The Crossing", 2021), c(2, "The Crossing", 2008), c(3, "Crossing Over", 1997)];
        assert_eq!(obvious("The Crossing", None, &found), None);
        assert_eq!(obvious("the.crossing", Some(2008), &found).map(|c| c.id), Some(2));
        assert_eq!(obvious("Crossing Over", None, &found).map(|c| c.id), Some(3));
        assert_eq!(obvious("Crossing", None, &found[2..]), None);
    }
}
