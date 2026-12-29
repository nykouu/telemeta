//! Moves files, all or none, and can take it back.

use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt, fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug)]
pub enum Error {
    /// A file that is no part of this is where one should go.
    Exists(PathBuf),
    /// Two files would get one name.
    Twice(PathBuf),
    /// Everything is where it was before.
    Failed {
        file: PathBuf,
        error: io::Error,
    },
    /// A file could not be moved, and neither could others be moved back.
    Stuck {
        file: PathBuf,
        error: io::Error,
        left: usize,
    },
    Journal(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Exists(p) => write!(f, "{} already exists", p.display()),
            Self::Twice(p) => write!(f, "two files would be named {}", p.display()),
            Self::Failed { file, error } => write!(f, "{} could not be moved: {error}", file.display()),
            Self::Stuck { file, error, left } => {
                write!(f, "{} could not be moved ({error}), and {left} files could not be moved back", file.display())
            }
            Self::Journal(e) => write!(f, "the undo history could not be written: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// One rename of many files, as written to disk before it begins.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub time: u64,
    /// How many files the person chose, without subtitles and pictures.
    pub files: usize,
    steps: Vec<(PathBuf, PathBuf)>,
    made: Vec<PathBuf>,
    #[serde(skip)]
    journal: PathBuf,
}

/// Where finished renames are remembered.
#[derive(Clone, Debug)]
pub struct History {
    dir: PathBuf,
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Whether `to` is not a file of its own, but `from` seen through a share that ignores case. Such shares can
/// report another inode for each spelling, so the names in the folder decide.
fn only_case_differs(from: &Path, to: &Path) -> bool {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else { return false };
    lower(from) == lower(to) && fs::read_dir(dir).is_ok_and(|mut l| l.all(|e| e.is_ok_and(|e| e.file_name() != name)))
}

/// Never replaces a file, even one that appeared a moment ago.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // Network and FUSE file systems often cannot do this in one step.
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            if exists(to) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

fn make_folder(dir: &Path, made: &mut Vec<PathBuf>) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        make_folder(parent, made)?;
    }
    fs::create_dir(dir)?;
    made.push(dir.to_owned());
    Ok(())
}

/// Moves back what was moved. Returns how many files could not be.
fn back(batch: &Batch) -> usize {
    let mut left = 0;
    for (from, to) in batch.steps.iter().rev() {
        if !exists(to) && exists(from) {
            continue;
        }
        let folder = from.parent().map_or(Ok(()), fs::create_dir_all);
        if folder.and_then(|()| move_file(to, from)).is_err() {
            left += 1;
        }
    }
    for dir in batch.made.iter().rev() {
        // Fails when something else is in it now, which is right.
        let _ = fs::remove_dir(dir);
    }
    left
}

impl History {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn write(&self, batch: &Batch) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let part = batch.journal.with_extension("part");
        fs::write(&part, serde_json::to_vec(batch)?)?;
        fs::File::open(&part)?.sync_all()?;
        fs::rename(part, &batch.journal)
    }

    /// Moves all files, or none. Folders that become empty are removed, except those in `keep`.
    pub fn apply(&self, moves: &[Move], files: usize, keep: &[PathBuf]) -> Result<Batch, Error> {
        let sources: HashSet<&Path> = moves.iter().map(|m| m.from.as_path()).collect();
        let mut targets = HashSet::new();
        let (mut aside, mut steps, mut last) = (vec![], vec![], vec![]);
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        for (i, m) in moves.iter().enumerate().filter(|(_, m)| m.from != m.to) {
            if !targets.insert(m.to.as_path()) {
                return Err(Error::Twice(m.to.clone()));
            }
            let Ok(there) = m.to.symlink_metadata() else {
                last.push((m.from.clone(), m.to.clone()));
                continue;
            };
            // On file systems that ignore case, a new name can already lead to the file itself.
            let itself = m.from.symlink_metadata().is_ok_and(|f| (f.dev(), f.ino()) == (there.dev(), there.ino()))
                || only_case_differs(&m.from, &m.to);
            if !itself && !sources.contains(m.to.as_path()) {
                return Err(Error::Exists(m.to.clone()));
            }
            // Files that trade places first step aside.
            let part = m.from.with_file_name(format!(".telemeta-{time}-{i}.part"));
            aside.push((m.from.clone(), part.clone()));
            last.push((part, m.to.clone()));
        }
        steps.append(&mut aside);
        steps.append(&mut last);

        // The folders are made first, so the journal knows them all.
        let mut batch = Batch { time, files, steps, made: vec![], journal: self.dir.join(format!("{time}.json")) };
        let mut made = vec![];
        for (from, to) in &batch.steps {
            let Some(dir) = to.parent() else { continue };
            if let Err(error) = make_folder(dir, &mut made) {
                for d in made.iter().rev() {
                    let _ = fs::remove_dir(d);
                }
                return Err(Error::Failed { file: from.clone(), error });
            }
        }
        batch.made = made;
        if let Err(e) = self.write(&batch) {
            back(&batch_of_nothing(&batch));
            return Err(Error::Journal(e));
        }
        for (i, (from, to)) in batch.steps.iter().enumerate() {
            if let Err(error) = move_file(from, to) {
                let done = Batch { steps: batch.steps[..i].to_vec(), ..batch.clone() };
                let left = back(&done);
                let file = from.clone();
                if left > 0 {
                    return Err(Error::Stuck { file, error, left });
                }
                let _ = fs::remove_file(&batch.journal);
                return Err(Error::Failed { file, error });
            }
        }
        for m in moves {
            let mut dir = m.from.parent();
            while let Some(d) = dir.filter(|d| !keep.iter().any(|k| k.starts_with(d))) {
                // Only works on empty folders.
                if fs::remove_dir(d).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
        self.forget_old();
        Ok(batch)
    }

    /// Moves everything back. Returns how many files are no longer where they were put.
    pub fn undo(&self, batch: &Batch) -> usize {
        let left = back(batch);
        let _ = fs::remove_file(&batch.journal);
        left
    }

    fn entries(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        all.sort();
        all
    }

    /// The newest rename that was not undone, also from an earlier time.
    pub fn last(&self) -> Option<Batch> {
        let path = self.entries().pop()?;
        let mut batch: Batch = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        batch.journal = path;
        Some(batch)
    }

    fn forget_old(&self) {
        let all = self.entries();
        for path in &all[..all.len().saturating_sub(50)] {
            let _ = fs::remove_file(path);
        }
    }
}

fn batch_of_nothing(batch: &Batch) -> Batch {
    Batch { steps: vec![], ..batch.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Place {
        dir: tempfile::TempDir,
        history: History,
    }

    impl Place {
        fn new(files: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for f in files {
                let p = dir.path().join("tv").join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                // Each file holds its first name.
                fs::write(p, f).unwrap();
            }
            let history = History::new(dir.path().join("history"));
            Self { dir, history }
        }

        fn tv(&self) -> PathBuf {
            self.dir.path().join("tv")
        }

        fn apply(&self, moves: &[(&str, &str)]) -> Result<Batch, Error> {
            let m: Vec<Move> =
                moves.iter().map(|(a, b)| Move { from: self.tv().join(a), to: self.tv().join(b) }).collect();
            self.history.apply(&m, m.len(), &[self.tv()])
        }

        fn read(&self) -> Vec<(String, String)> {
            fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) {
                for e in fs::read_dir(dir).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        out.push((format!("{}/", p.strip_prefix(base).unwrap().display()), String::new()));
                        walk(&p, base, out);
                    } else {
                        out.push((
                            p.strip_prefix(base).unwrap().display().to_string(),
                            fs::read_to_string(&p).unwrap(),
                        ));
                    }
                }
            }
            let mut out = vec![];
            walk(&self.tv(), &self.tv(), &mut out);
            out.sort();
            out
        }
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.into(), b.into())
    }

    #[test]
    fn files_trade_places_and_go_back() {
        let p = Place::new(&["S2/2", "S2/3", "S2/4"]);
        let before = p.read();
        p.apply(&[("S2/2", "S2/4"), ("S2/3", "S2/2"), ("S2/4", "S2/3")]).unwrap();
        assert_eq!(p.read(), [pair("S2/", ""), pair("S2/2", "S2/3"), pair("S2/3", "S2/4"), pair("S2/4", "S2/2")]);
        // As after a restart.
        let last = p.history.last().unwrap();
        assert_eq!((last.files, p.history.undo(&last)), (3, 0));
        assert_eq!(p.read(), before);
        assert!(p.history.last().is_none());
    }

    #[test]
    fn folders_come_and_go() {
        let p = Place::new(&["Download/a", "Show/Season 01/b"]);
        let before = p.read();
        p.apply(&[("Download/a", "Show/Season 02/a")]).unwrap();
        assert!(!p.tv().join("Download").exists());
        p.history.undo(&p.history.last().unwrap());
        assert_eq!(p.read(), before);
    }

    #[test]
    fn nothing_is_replaced() {
        let p = Place::new(&["a", "b", "c"]);
        let before = p.read();
        assert!(matches!(p.apply(&[("a", "b")]), Err(Error::Exists(_))));
        assert!(matches!(p.apply(&[("a", "x"), ("b", "x")]), Err(Error::Twice(_))));
        assert_eq!(p.read(), before);
        assert!(p.history.last().is_none());
    }

    #[test]
    fn a_failure_in_the_middle_changes_nothing() {
        let p = Place::new(&["a", "b", "c"]);
        let before = p.read();
        // The second file is gone by the time it should move.
        let e = p.apply(&[("a", "New/a"), ("missing", "New/m"), ("b", "c"), ("c", "b")]);
        assert!(matches!(e, Err(Error::Failed { .. })), "{e:?}");
        assert_eq!(p.read(), before);
        assert!(p.history.last().is_none());
    }

    #[test]
    fn undo_leaves_what_others_took() {
        let p = Place::new(&["a", "b"]);
        p.apply(&[("a", "New/a"), ("b", "New/b")]).unwrap();
        fs::remove_file(p.tv().join("New/a")).unwrap();
        fs::write(p.tv().join("New/other"), "mine").unwrap();
        assert_eq!(p.history.undo(&p.history.last().unwrap()), 1);
        assert_eq!(p.read(), [pair("New/", ""), pair("New/other", "mine"), pair("b", "b")]);
    }
}
