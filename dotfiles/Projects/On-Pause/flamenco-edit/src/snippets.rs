//! Short words that Tab turns into more, by language.

use crate::config;
use std::collections::BTreeMap;
use std::path::PathBuf;

type Table = BTreeMap<String, BTreeMap<String, String>>;

const OWN: &str = include_str!("../data/snippets.toml");

pub fn file() -> PathBuf {
    config::config_home().join("flamenco-edit/snippets.toml")
}

pub const EXAMPLE: &str = r#"# Your own snippets. Type a word and press Tab.
# $1, $2… are places to fill in, ${1:text} has something there already,
# and $0 is where the caret ends up. Sections are languages, as in the status bar.

["*"]
# sig = "Best wishes,\n$0"

[Markdown]
# todo = "- [ ] ${1:task}\n$0"
"#;

fn find(tables: [&Table; 2], lang: &str, word: &str) -> Option<String> {
    tables.into_iter().find_map(|t| [lang, "*"].iter().find_map(|l| t.get(*l)?.get(word))).cloned()
}

/// Read again each time, so changes work at once.
pub fn get(lang: &str, word: &str) -> Result<Option<String>, String> {
    let own: Table = toml::from_str(OWN).expect("built-in snippets");
    let (user, trouble) = match std::fs::read_to_string(file()).map(|t| toml::from_str(&t)) {
        Ok(Ok(t)) => (t, None),
        Ok(Err(e)) => (Table::new(), Some(format!("snippets.toml: {}", e.message()))),
        Err(_) => (Table::new(), None),
    };
    match find([&user, &own], lang, word) {
        Some(s) => Ok(Some(s)),
        None => trouble.map_or(Ok(None), Err),
    }
}

/// What works in this language, for the shortcuts card.
pub fn names(lang: &str) -> Vec<String> {
    let own: Table = toml::from_str(OWN).expect("built-in snippets");
    let user: Table = std::fs::read_to_string(file()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    let mut v: Vec<String> = [&user, &own].iter().flat_map(|t| [lang, "*"].map(|l| t.get(l))).flatten().flat_map(|t| t.keys().cloned()).collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables() {
        let own: Table = toml::from_str(OWN).unwrap();
        for lang in own.keys() {
            assert!(crate::syntax::named(lang).is_some(), "{lang} is a language");
        }
        let user: Table = toml::from_str("['*']\nfn = 'mine'\nsig = 'x'").unwrap();
        assert_eq!(find([&user, &own], "Rust", "sig").as_deref(), Some("x"));
        assert_eq!(find([&user, &own], "Rust", "fn").as_deref(), Some("mine"));
        assert_eq!(find([&user, &own], "Rust", "nope"), None);
        assert!(toml::from_str::<Table>(EXAMPLE).is_ok());
    }
}
