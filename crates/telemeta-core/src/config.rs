use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The person's own key for TMDB.
    pub key: String,
    pub language: String,
    /// Also rename files whose numbers are right.
    pub tidy: bool,
    /// The episode group chosen for a show, by the ID of the show on TMDB.
    pub orders: BTreeMap<u64, String>,
    #[serde(skip)]
    path: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            key: String::new(),
            language: "en-US".into(),
            tidy: false,
            orders: BTreeMap::new(),
            path: PathBuf::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let read = fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        Self { path: path.to_owned(), ..read.unwrap_or_default() }
    }

    /// Only the person can read the file, because of the key.
    pub fn save(&self) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = self.path.with_extension("part");
        let _ = fs::remove_file(&part);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        fs::rename(part, &self.path)
    }
}
