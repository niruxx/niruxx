//! Spelling, asked of hunspell in the background. Without it, or a dictionary, nothing is marked.

use crate::syntax::Kind;
use crate::ui::{Event, Post};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::ops::Range;
use std::process::{Command, Stdio};
use std::sync::mpsc;

/// None: spelled right. Otherwise what it might have been.
pub type Answer = Option<Vec<String>>;

enum Ask {
    Check(Vec<String>),
    Learn(String),
}

pub struct Speller {
    ask: mpsc::Sender<Ask>,
    known: HashMap<String, Answer>,
    asked: HashSet<String>,
}

/// One answer: lines until an empty one.
fn answer(out: &mut impl BufRead) -> Option<Answer> {
    let (mut wrong, mut line) = (None, String::new());
    loop {
        line.clear();
        if out.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(' ') {
            None if line.trim_end().is_empty() => return Some(wrong),
            Some(("&", rest)) => {
                let words = rest.split_once(": ").map_or("", |r| r.1);
                wrong = Some(words.split(", ").map(str::to_owned).collect());
            }
            Some(("#", _)) => wrong = Some(Vec::new()),
            _ => {}
        }
    }
}

impl Speller {
    pub fn start(language: &str, post: Post) -> Self {
        let (ask, asks) = mpsc::channel();
        let language = language.to_owned();
        std::thread::spawn(move || {
            let run = || -> Option<()> {
                let mut c = Command::new("hunspell");
                c.args(["-a", "-i", "UTF-8"]);
                if !language.is_empty() {
                    c.args(["-d", &language]);
                }
                let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
                let (mut to, mut from) = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
                let mut hello = String::new();
                if from.read_line(&mut hello).ok()? == 0 {
                    let _ = child.wait();
                    return None; // it found no dictionary
                }
                for a in asks {
                    match a {
                        Ask::Learn(w) => write!(to, "*{w}\n#\n").and_then(|()| to.flush()).ok()?,
                        Ask::Check(words) => {
                            let mut out = Vec::new();
                            for w in words {
                                writeln!(to, "^{w}").and_then(|()| to.flush()).ok()?;
                                out.push((w, answer(&mut from)?));
                            }
                            let _ = post.send(Event::Spelled(out));
                        }
                    }
                }
                drop(to);
                let _ = child.wait();
                Some(())
            };
            if run().is_none() {
                let _ = post.send(Event::NoSpeller);
            }
        });
        Self { ask, known: HashMap::new(), asked: HashSet::new() }
    }

    pub fn learned(&mut self, answers: Vec<(String, Answer)>) {
        for (w, a) in answers {
            self.asked.remove(&w);
            // unless it was added or ignored meanwhile
            self.known.entry(w).or_insert(a);
        }
    }

    /// Words known to be wrong here. New ones are asked about.
    pub fn check(&mut self, line: &[char], words: Vec<Range<usize>>, new: &mut Vec<String>) -> Vec<Range<usize>> {
        words
            .into_iter()
            .filter(|r| {
                let w: String = line[r.clone()].iter().collect();
                if let Some(a) = self.known.get(&w) {
                    return a.is_some();
                }
                if self.asked.insert(w.clone()) {
                    new.push(w);
                }
                false
            })
            .collect()
    }

    pub fn ask(&self, words: Vec<String>) {
        if !words.is_empty() {
            let _ = self.ask.send(Ask::Check(words));
        }
    }

    pub fn suggestions(&self, word: &str) -> Option<&[String]> {
        self.known.get(word)?.as_deref()
    }

    /// From now on it's right. `keep` adds it to the user's own dictionary.
    pub fn accept(&mut self, word: &str, keep: bool) {
        self.known.insert(word.to_owned(), None);
        if keep {
            let _ = self.ask.send(Ask::Learn(word.to_owned()));
        }
    }
}

/// The words in a line that are language and not code.
pub fn words(line: &[char], kinds: &[Kind], prose: bool) -> Vec<Range<usize>> {
    let (mut out, mut i) = (Vec::new(), 0);
    let letter = |c: char| c.is_alphabetic() || crate::document::is_word(c);
    while i < line.len() {
        if !letter(line[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < line.len() && (letter(line[i]) || matches!(line[i], '\'' | '’') && line.get(i + 1).is_some_and(|c| c.is_alphabetic())) {
            i += 1;
        }
        let w = &line[start..i];
        let kind = kinds.get(start).copied().unwrap_or(Kind::Text);
        let fits = if prose { !matches!(kind, Kind::Code | Kind::Number) } else { matches!(kind, Kind::Comment | Kind::Str) };
        // names from code, addresses and abbreviations aren't in any dictionary
        let plain = w.iter().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’')) && !w[1..].iter().any(|c| c.is_uppercase());
        let glued = |c: Option<&char>| c.is_some_and(|c| matches!(c, '/' | '@' | '\\' | ':' | '.' | '=' | '$' | '#' | '%' | '<'));
        let before = start.checked_sub(1).map(|p| &line[p]);
        let after = line.get(i + 1).filter(|c| !c.is_whitespace()).and(line.get(i));
        if fits && plain && w.len() > 1 && !glued(before) && !glued(after) {
            out.push(start..i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_words() {
        let show = |s: &str, kind, prose| -> Vec<String> {
            let c: Vec<char> = s.chars().collect();
            words(&c, &vec![kind; c.len()], prose).into_iter().map(|r| c[r].iter().collect()).collect()
        };
        assert_eq!(show("Don't fooBar NASA x a_b www.site.org end. ok", Kind::Text, true), ["Don't", "end", "ok"]);
        assert_eq!(show("let word", Kind::Text, false), Vec::<String>::new());
        assert_eq!(show("a word", Kind::Comment, false), ["word"]);
    }

    #[test]
    fn reads_answers() {
        let mut r = "*\n\n& wrod 2 1: word, rod\n\n# zzz 1\n\n".as_bytes();
        assert_eq!(answer(&mut r), Some(None));
        assert_eq!(answer(&mut r), Some(Some(vec!["word".into(), "rod".into()])));
        assert_eq!(answer(&mut r), Some(Some(vec![])));
        assert_eq!(answer(&mut r), None);
    }
}
