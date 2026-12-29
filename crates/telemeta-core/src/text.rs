//! Comparing titles that were typed by different people.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Lower case words without accents or punctuation, so that spellings of one title agree.
pub fn normalize(s: &str) -> String {
    let plain: String = s
        .nfkd()
        .filter(|c| !is_combining_mark(*c) && !matches!(c, '\'' | '’' | '‘' | '`'))
        .flat_map(char::to_lowercase)
        .collect();
    let plain = plain.replace('&', " and ");
    let words: Vec<&str> = plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        // "Part II", "Pt. 2" and "(2)" all become "2".
        if matches!(words[i], "part" | "pt")
            && let Some(n) = words.get(i + 1).and_then(|w| count(w))
        {
            out.push(n);
            i += 2;
            continue;
        }
        out.push(words[i]);
        i += 1;
    }
    if out.len() > 1 && matches!(out[0], "the" | "a" | "an") {
        out.remove(0);
    }
    out.join(" ")
}

fn count(word: &str) -> Option<&str> {
    Some(match word {
        "i" | "one" => "1",
        "ii" | "two" => "2",
        "iii" | "three" => "3",
        "iv" | "four" => "4",
        "v" | "five" => "5",
        w if w.len() <= 2 && w.bytes().all(|b| b.is_ascii_digit()) => w,
        _ => return None,
    })
}

/// How alike two normalized titles are, from 0 to 1.
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let mut score = strsim::normalized_levenshtein(a, b);
    // One title inside the other: release names often add words of their own.
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    if short.len() >= 8 && format!(" {long} ").contains(&format!(" {short} ")) {
        score = score.max(0.86);
    }
    // "Pilot 1" and "Pilot 2" differ by one letter, and are different episodes.
    let numbers =
        |s: &str| s.split(' ').filter(|w| w.bytes().all(|b| b.is_ascii_digit())).map(str::to_owned).collect::<Vec<_>>();
    if numbers(a) != numbers(b) {
        score = score.min(0.6);
    }
    score
}

/// "Episode 4" says nothing that the number does not say already.
pub fn is_generic(normalized: &str) -> bool {
    let mut words = normalized.split(' ');
    let first = words.next().unwrap_or("");
    if first.is_empty() || normalized == "tba" {
        return true;
    }
    let number = |w: &str| w.bytes().all(|b| b.is_ascii_digit());
    let name = ["episode", "ep", "folge", "episodio", "aflevering", "avsnitt", "odcinek", "epizoda", "chapter"];
    (name.contains(&first) && words.next().is_some_and(number) && words.next().is_none())
        || (number(first) && normalized == first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_agree() {
        assert_eq!(normalize("Don’t  Look: Back!"), normalize("dont.look_back"));
        assert_eq!(normalize("Déjà Vu, Part II"), normalize("Deja Vu (2)"));
        assert_eq!(normalize("The Pilot Boat"), "pilot boat");
        assert_eq!(normalize("Salt & Light"), "salt and light");
    }

    #[test]
    fn parts_are_different() {
        assert!(similarity("pilot 1", "pilot 2") <= 0.6);
        assert!(similarity("fog signal", "fog signals") > 0.85);
        assert!(similarity("slack water", "fog signal") < 0.4);
    }

    #[test]
    fn generic_titles() {
        assert!(is_generic(&normalize("Episode 12")));
        assert!(is_generic(""));
        assert!(!is_generic(&normalize("Episode of the Year")));
        assert!(!is_generic(&normalize("Low Tide")));
    }
}
