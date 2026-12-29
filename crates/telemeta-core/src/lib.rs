//! Telemeta without its interface: reads names, matches files to episodes on TMDB, and renames them.

mod config;
mod date;
mod lookup;
mod matching;
mod order;
mod parse;
mod probe;
mod rename;
mod review;
mod scan;
pub mod text;
mod tmdb;

pub use config::Config;
pub use date::Date;
pub use lookup::{Choice, Lookup, compare, lookup};
pub use matching::{Match, Matcher, Outcome, Reason, Slot};
pub use order::Numbers;
pub use parse::{ExternalId, Folder, Parsed, parse_file, parse_folder, season_folder};
pub use probe::minutes;
pub use rename::{Batch, Error as RenameError, History, Move};
pub use review::{Review, Row, safe_name};
pub use scan::{Group, Home, Item, MediaFile, Progress, Scan, list, scan, scan_with};
pub use tmdb::{Candidate, Episode, Error, Order, OrderKind, Show, Tmdb, obvious};
