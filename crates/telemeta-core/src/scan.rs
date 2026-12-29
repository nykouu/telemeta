//! Finds the episodes in a folder and works out which show each one belongs to.

use crate::{
    parse::{Folder, Parsed, parse_file, parse_folder, season_folder},
    probe,
    text::{normalize, similarity},
};
use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

const VIDEOS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "ts", "m2ts", "mts", "mov", "wmv", "webm", "mpg", "mpeg", "divx", "ogm", "flv", "vob",
];
const BESIDE: &[&str] =
    &["srt", "ass", "ssa", "sub", "idx", "sup", "vtt", "smi", "nfo", "jpg", "jpeg", "png", "tbn", "mka", "ac3", "dts"];
/// Folders in which Plex looks for extras, not episodes.
const EXTRAS: &[&str] = &[
    "behind the scenes",
    "deleted scenes",
    "featurettes",
    "interviews",
    "scenes",
    "shorts",
    "trailers",
    "other",
    "extras",
    "sample",
    "samples",
];
/// Folders that belong to a NAS or to Windows, among them recycle bins with deleted episodes.
const SYSTEM: &[&str] = &[
    "@eadir",
    "#recycle",
    "#snapshot",
    "@recycle",
    "@recently-snapshot",
    "$recycle.bin",
    "system volume information",
    "lost+found",
];
const EXTRA_ENDINGS: &[&str] =
    &["-behindthescenes", "-deleted", "-featurette", "-interview", "-scene", "-short", "-trailer", "-other", "-sample"];

#[derive(Clone, Debug)]
pub struct MediaFile {
    pub path: PathBuf,
    pub parsed: Parsed,
    /// The season its folder is for.
    pub folder_season: Option<u32>,
    /// Only read for files whose names do not settle which episode they are.
    pub minutes: Option<f64>,
    /// Subtitles and pictures that go wherever this file goes.
    pub beside: Vec<PathBuf>,
}

impl MediaFile {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn season(&self) -> Option<u32> {
        self.parsed.season.or(self.folder_season)
    }
}

/// Where the season folders of a show are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    /// The show has a folder, which keeps its name.
    Existing(PathBuf),
    /// Its files are loose, and a show folder is made in this one.
    New(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Group {
    pub folder: Folder,
    pub home: Home,
    pub files: Vec<MediaFile>,
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn stem_of(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| list.contains(&e.to_lowercase().as_str()))
}

/// A name in a folder.
pub struct Item {
    pub name: String,
    pub folder: bool,
}

/// Reads one folder. Links to folders are not followed, so a link to a parent cannot loop.
pub type Lister<'a> = &'a (dyn Fn(&Path) -> io::Result<Vec<Item>> + Sync);

/// Reads a folder with the standard library.
pub fn list(dir: &Path) -> io::Result<Vec<Item>> {
    let item =
        |e: fs::DirEntry| Some(Item { folder: e.file_type().ok()?.is_dir(), name: e.file_name().into_string().ok()? });
    Ok(fs::read_dir(dir)?.filter_map(|e| item(e.ok()?)).collect())
}

/// Shared with a scan that runs on another thread.
#[derive(Default)]
pub struct Progress {
    pub found: AtomicUsize,
    /// Ends the scan early, with an error of the kind `Interrupted`.
    pub cancel: AtomicBool,
}

pub struct Scan {
    pub groups: Vec<Group>,
    /// Folders that could not be read.
    pub unread: usize,
}

/// The episodes in one folder, and the folders in it.
fn read_folder(dir: &Path, mut items: Vec<Item>) -> (Vec<MediaFile>, Vec<PathBuf>) {
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let (mut found, mut folders, mut beside) = (Vec::<MediaFile>::new(), vec![], vec![]);
    for Item { name, folder } in items {
        let path = dir.join(&name);
        let lower = name.to_lowercase();
        if name.starts_with('.') {
            continue;
        }
        if folder {
            if !EXTRAS.contains(&lower.as_str()) && !SYSTEM.contains(&lower.as_str()) {
                folders.push(path);
            }
        } else if has_extension(&path, VIDEOS) {
            let stem = stem_of(&path);
            let lower = stem.to_lowercase();
            if lower == "sample" || EXTRA_ENDINGS.iter().any(|e| lower.ends_with(e)) {
                continue;
            }
            let parsed = parse_file(&stem);
            found.push(MediaFile { parsed, folder_season: None, minutes: None, beside: vec![], path });
        } else if has_extension(&path, BESIDE) {
            beside.push((name, path));
        }
    }
    for (name, path) in beside {
        // The longest name wins, so `e1` does not take the subtitles of `e10`.
        let owner = found
            .iter_mut()
            .filter(|f| name.strip_prefix(&stem_of(&f.path)).is_some_and(|rest| rest.starts_with(['.', '-', '_', ' '])))
            .max_by_key(|f| f.path.as_os_str().len());
        if let Some(owner) = owner {
            owner.beside.push(path);
        }
    }
    (found, folders)
}

struct Queue {
    folders: Vec<(PathBuf, usize)>,
    /// Folders that are being read, which may add others.
    busy: usize,
    files: Vec<MediaFile>,
    unread: usize,
}

/// All episodes below `root`. Several folders are read at once, since a NAS takes its time for each.
fn walk(root: &Path, list: Lister, progress: &Progress) -> io::Result<(Vec<MediaFile>, usize)> {
    let (files, folders) = read_folder(root, list(root)?);
    progress.found.store(files.len(), Ordering::Relaxed);
    let folders = folders.into_iter().map(|f| (f, 1)).collect();
    let queue = Mutex::new(Queue { folders, busy: 0, files, unread: 0 });
    let changed = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let mut q = queue.lock().unwrap();
                loop {
                    if progress.cancel.load(Ordering::Relaxed) {
                        q.folders.clear();
                    }
                    let Some((dir, depth)) = q.folders.pop() else {
                        if q.busy == 0 {
                            changed.notify_all();
                            return;
                        }
                        q = changed.wait(q).unwrap();
                        continue;
                    };
                    q.busy += 1;
                    drop(q);
                    let read = list(&dir).map(|items| read_folder(&dir, items));
                    q = queue.lock().unwrap();
                    q.busy -= 1;
                    match read {
                        Ok((files, folders)) => {
                            progress.found.fetch_add(files.len(), Ordering::Relaxed);
                            q.files.extend(files);
                            if depth < 8 {
                                q.folders.extend(folders.into_iter().map(|f| (f, depth + 1)));
                            }
                        }
                        // One folder that cannot be read does not hide the others.
                        Err(_) => q.unread += 1,
                    }
                    changed.notify_all();
                }
            });
        }
    });
    if progress.cancel.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut q = queue.into_inner().unwrap();
    q.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((q.files, q.unread))
}

fn alike(a: &str, b: &str) -> bool {
    similarity(&normalize(a), &normalize(b)) >= 0.75
}

/// Reads the running times of some files, a few at a time.
pub(crate) fn read_runtimes(files: &mut [MediaFile], which: &[usize]) {
    let next = AtomicUsize::new(0);
    let paths: Vec<(usize, PathBuf)> = which.iter().map(|&i| (i, files[i].path.clone())).collect();
    let results: Vec<(usize, Option<f64>)> = std::thread::scope(|s| {
        let work = || {
            let mut mine = vec![];
            while let Some((i, path)) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                mine.push((*i, probe::minutes(path)));
            }
            mine
        };
        let workers: Vec<_> = (0..paths.len().min(6)).map(|_| s.spawn(work)).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    for (i, minutes) in results {
        files[i].minutes = minutes;
    }
}

/// Everything in `root` that looks like an episode, by show.
pub fn scan(root: &Path) -> io::Result<Vec<Group>> {
    scan_with(root, &list, &Progress::default()).map(|s| s.groups)
}

/// The same, with another way to read folders. Only names are looked at, no file is opened.
pub fn scan_with(root: &Path, list: Lister, progress: &Progress) -> io::Result<Scan> {
    let (files, unread) = walk(root, list, progress)?;

    // A folder with files of several shows is a place for downloads or a category, not a show.
    let mut shows_in: HashMap<PathBuf, BTreeSet<String>> = HashMap::new();
    for f in &files {
        let Some(mut dir) = f.path.parent() else { continue };
        if season_folder(&name_of(dir)).is_some() {
            dir = dir.parent().unwrap_or(dir);
        }
        let show = normalize(&f.parsed.show);
        if !show.is_empty() {
            shows_in.entry(dir.to_owned()).or_default().insert(show);
        }
    }

    let mut groups: Vec<Group> = vec![];
    for mut file in files {
        let (folder, home) = place(root, &mut file, &shows_in);
        let same = |g: &Group| match (&g.home, &home) {
            (Home::New(_), Home::New(_)) => {
                g.home == home
                    && normalize(&g.folder.show) == normalize(&folder.show)
                    && (g.folder.year == folder.year || g.folder.year.is_none() || folder.year.is_none())
            }
            (a, b) => a == b,
        };
        match groups.iter_mut().find(|g| same(g)) {
            Some(g) => {
                g.folder.year = g.folder.year.or(folder.year);
                g.files.push(file);
            }
            None => groups.push(Group { folder, home, files: vec![file] }),
        }
    }

    // Loose files join the folder of their show when it is right beside them.
    let (loose, mut homes): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| matches!(g.home, Home::New(_)));
    for g in loose {
        let Home::New(parent) = &g.home else { unreachable!() };
        let owner = homes.iter_mut().find(|h| {
            matches!(&h.home, Home::Existing(dir) if dir.parent() == Some(parent))
                && normalize(&h.folder.show) == normalize(&g.folder.show)
                && (h.folder.year == g.folder.year || h.folder.year.is_none() || g.folder.year.is_none())
        });
        match owner {
            Some(h) => h.files.extend(g.files),
            None => homes.push(g),
        }
    }
    homes.sort_by_key(|g| normalize(&g.folder.show));
    Ok(Scan { groups: homes, unread })
}

fn place(root: &Path, file: &mut MediaFile, shows_in: &HashMap<PathBuf, BTreeSet<String>>) -> (Folder, Home) {
    let mut dir = file.path.parent().unwrap_or(root).to_owned();
    if let Some(season) = season_folder(&name_of(&dir)) {
        file.folder_season = Some(season);
        dir = dir.parent().map_or(dir.clone(), Path::to_owned);
    }
    let own = Folder { show: file.parsed.show.clone(), year: file.parsed.year, ..Folder::default() };
    let folder = parse_folder(&name_of(&dir));

    if folder.release {
        // Folders of downloads are not kept, but their names are often better than those of the files.
        file.folder_season = file.folder_season.or(folder.season);
        let named = if folder.show.is_empty() { own } else { folder };
        let parent = if dir == *root { dir.parent() } else { dir.parent().filter(|p| p.starts_with(root)) };
        let parent = parent.unwrap_or(root).to_owned();
        let above = parse_folder(&name_of(&parent));
        if !above.release && alike(&above.show, &named.show) {
            return (above, Home::Existing(parent));
        }
        return (Folder { release: false, season: None, ..named }, Home::New(parent));
    }
    let several = shows_in.get(&dir).is_some_and(|s| s.len() > 1);
    let belongs = own.show.is_empty() || alike(&own.show, &folder.show);
    // Only a folder the person did not pick as such may have a name the files do not know,
    // such as a translated one.
    if belongs || (dir != *root && !several) { (folder, Home::Existing(dir)) } else { (own, Home::New(dir)) }
}

pub(crate) fn season_of(folder: &std::ffi::OsStr) -> Option<u32> {
    season_folder(&folder.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(dir: &Path) -> io::Result<Vec<Item>> {
        let item = |name: &str, folder| Item { name: name.into(), folder };
        Ok(match dir.to_str().unwrap() {
            "/n" => vec![item("Show", true), item("Broken", true), item("#recycle", true), item("@eaDir", true)],
            "/n/Show" => (1..=40).map(|n| item(&format!("Season {n}"), true)).collect(),
            "/n/Broken" => return Err(io::ErrorKind::PermissionDenied.into()),
            d if d.contains("Season") => vec![item("Show - s01e01.mkv", false), item("Show - s01e01.en.srt", false)],
            d => panic!("{d} should not be read"),
        })
    }

    #[test]
    fn folders_of_a_nas() {
        let progress = Progress::default();
        let scan = scan_with(Path::new("/n"), &tree, &progress).unwrap();
        assert_eq!((scan.groups.len(), scan.groups[0].files.len(), scan.unread), (1, 40, 1));
        assert!(scan.groups[0].files.iter().all(|f| f.beside.len() == 1));
        assert_eq!(progress.found.into_inner(), 40);
    }

    #[test]
    fn a_scan_can_be_cancelled() {
        let progress = Progress::default();
        progress.cancel.store(true, Ordering::Relaxed);
        let e = scan_with(Path::new("/n"), &tree, &progress).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }
}
