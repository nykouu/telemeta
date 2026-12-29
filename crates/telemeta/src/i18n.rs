//! Texts in the person's language.

pub const DOMAIN: &str = "telemeta";

pub fn tr(text: &str) -> String {
    gettextrs::dgettext(DOMAIN, text)
}

fn fill(mut text: String, values: &[&dyn std::fmt::Display]) -> String {
    for (i, v) in values.iter().enumerate() {
        text = text.replace(&format!("{{{i}}}"), &v.to_string());
    }
    text
}

/// Fills `{0}`, `{1}`… after translating.
pub fn trf(text: &str, values: &[&dyn std::fmt::Display]) -> String {
    fill(tr(text), values)
}

/// For counts, which are `{0}` in the text.
pub fn trn(one: &str, many: &str, n: usize) -> String {
    fill(gettextrs::dngettext(DOMAIN, one, many, u32::try_from(n).unwrap_or(u32::MAX)), &[&n])
}
