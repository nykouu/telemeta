use serde::{Deserialize, Serialize};

/// A day, as TMDB writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        ((1900..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)).then_some(Self {
            year,
            month,
            day,
        })
    }

    /// Reads `2024-03-09`.
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('-');
        Self::new(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?)
    }

    /// Days since a fixed day, for differences.
    pub fn days(self) -> i64 {
        let (y, m) = (i64::from(self.year), i64::from(self.month));
        let y = if m <= 2 { y - 1 } else { y };
        let shifted = (m + 9) % 12;
        365 * y + y / 4 - y / 100 + y / 400 + (153 * shifted + 2) / 5 + i64::from(self.day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences() {
        let d = |s| Date::parse(s).unwrap().days();
        assert_eq!(d("2024-03-01") - d("2024-02-28"), 2);
        assert_eq!(d("2023-03-01") - d("2023-02-28"), 1);
        assert_eq!(d("2024-01-01") - d("2023-12-31"), 1);
        assert_eq!(Date::parse(""), None);
        assert_eq!(Date::parse("2024-13-01"), None);
    }
}
