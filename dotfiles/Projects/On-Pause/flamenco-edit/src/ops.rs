//! Things done to the text as a whole: finding, sorting, changing case, snippets.

use crate::document::{is_word, Doc};
use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    fn build(&self) -> Result<Regex, String> {
        let p = if self.word { format!(r"\b(?:{})\b", self.text) } else { self.text.clone() };
        RegexBuilder::new(&p).case_insensitive(!self.case).multi_line(true).build().map_err(|e| {
            // the last line says what's wrong, the ones before draw where
            let s = e.to_string();
            s.lines().last().unwrap_or("").trim_start_matches("error: ").to_owned()
        })
    }
}

/// `\1` is a group, `\n` and `\t` what they are in code.
fn fill(template: &str, group: impl Fn(usize) -> String) -> String {
    let (mut out, mut it) = (String::new(), template.chars());
    while let Some(c) = it.next() {
        match (c, it.clone().next()) {
            ('\\', Some(d)) if d.is_ascii_digit() => out.push_str(&group(d as usize - '0' as usize)),
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('t')) => out.push('\t'),
            ('\\', Some('\\')) => out.push('\\'),
            _ => {
                out.push(c);
                continue;
            }
        }
        it.next();
    }
    out
}

/// Turns byte offsets into character ones, for offsets that only go up.
struct Chars<'a> {
    text: &'a str,
    byte: usize,
    count: usize,
}

impl Chars<'_> {
    fn at(&mut self, byte: usize) -> usize {
        self.count += self.text[self.byte..byte].chars().count();
        self.byte = byte;
        self.count
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Letters {
    Upper,
    Lower,
    Title,
    Invert,
}

impl Letters {
    fn apply(self, s: &str) -> String {
        let mut inside = false;
        s.chars()
            .flat_map(|c| {
                let first = !std::mem::replace(&mut inside, is_word(c) || c == '\'' || c == '’');
                let up = match self {
                    Self::Upper => true,
                    Self::Lower => false,
                    Self::Title => first,
                    Self::Invert => c.is_lowercase(),
                };
                if up { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }
            })
            .collect()
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub lines: usize,
    pub words: usize,
    pub chars: usize,
    /// without spaces and line breaks
    pub letters: usize,
    pub bytes: usize,
}

impl Doc {
    pub fn find(&self, q: &Query) -> Result<Vec<Range<usize>>, String> {
        let mut out = Vec::new();
        if q.text.is_empty() {
            return Ok(out);
        }
        if q.regex {
            let re = q.build()?;
            let text = self.text.to_string();
            let mut chars = Chars { text: &text, byte: 0, count: 0 };
            for m in re.find_iter(&text).filter(|m| !m.is_empty()) {
                let start = chars.at(m.start());
                out.push(start..chars.at(m.end()));
            }
        } else {
            let fold = |c: char| if q.case { c } else { c.to_lowercase().next().unwrap_or(c) };
            let want: Vec<char> = q.text.chars().map(fold).collect();
            let t: Vec<char> = self.text.chars().map(fold).collect();
            let mut i = 0;
            while i + want.len() <= t.len() {
                let end = i + want.len();
                let whole = || !(i > 0 && is_word(t[i - 1])) && !t.get(end).is_some_and(|c| is_word(*c));
                if t[i] == want[0] && t[i..end] == want[..] && (!q.word || whole()) {
                    out.push(i..end);
                    i = end;
                } else {
                    i += 1;
                }
            }
        }
        if let Some((a, b)) = self.scope {
            out.retain(|m| m.start >= a && m.end <= b);
        }
        Ok(out)
    }

    /// What each match becomes, with a regular expression's groups filled in.
    pub fn replacements(&self, q: &Query, matches: &[Range<usize>], template: &str) -> Vec<String> {
        let Some(re) = q.regex.then(|| q.build().ok()).flatten() else {
            return matches.iter().map(|_| template.to_owned()).collect();
        };
        let text = self.text.to_string();
        let mut chars = Chars { text: &text, byte: 0, count: 0 };
        let mut by_start = HashMap::new();
        for c in re.captures_iter(&text) {
            let start = chars.at(c.get_match().start());
            by_start.insert(start, fill(template, |n| c.get(n).map_or("", |m| m.as_str()).to_owned()));
        }
        matches.iter().map(|m| by_start.remove(&m.start).unwrap_or_default()).collect()
    }

    /// The selected lines, or all of them, without an empty last one.
    fn block(&self) -> Range<usize> {
        if !self.selection().is_empty() {
            return self.lines();
        }
        let n = self.text.len_lines();
        0..if n > 1 && self.text.line(n - 1).len_chars() == 0 { n - 1 } else { n }
    }

    pub fn sort_lines(&mut self, down: bool, fold: bool, unique: bool) {
        let block = self.block();
        let range = self.text.line_to_char(block.start)..self.line_end(block.end - 1);
        let old = self.text.slice(range.clone()).to_string();
        let key = |s: &str| if fold { s.to_lowercase() } else { s.to_owned() };
        let mut lines: Vec<&str> = old.split('\n').collect();
        lines.sort_by_cached_key(|l| key(l));
        if unique {
            lines.dedup_by_key(|l| key(l));
        }
        if down {
            lines.reverse();
        }
        let new = lines.join("\n");
        if new != old {
            self.edit(range.clone(), &new);
        }
        self.anchor = range.start;
        self.caret = range.start + new.chars().count();
        self.commit();
    }

    pub fn change_case(&mut self, to: Letters) {
        if self.selection().is_empty() {
            self.select_word(self.caret);
        }
        let (r, backward) = (self.selection(), self.caret < self.anchor);
        let old = self.selected();
        let new = to.apply(&old);
        if new == old {
            return;
        }
        self.edit(r.clone(), &new);
        let end = r.start + new.chars().count(); // ß becomes SS
        (self.anchor, self.caret) = if backward { (end, r.start) } else { (r.start, end) };
        self.commit();
    }

    pub fn stats(&self, r: Range<usize>) -> Stats {
        let s = self.text.slice(r);
        let mut out = Stats { lines: s.len_lines(), chars: s.len_chars(), bytes: s.len_bytes(), ..Stats::default() };
        let mut inside = false;
        for c in s.chars() {
            let word = is_word(c) || inside && matches!(c, '\'' | '’' | '-');
            out.words += (word && !inside) as usize;
            out.letters += !c.is_whitespace() as usize;
            inside = word;
        }
        out
    }

    /// Before saving: no spaces at the ends of lines, and a break after the last one.
    pub fn tidy(&mut self, trim: bool, end_break: bool) {
        let mut changes = Vec::new();
        let len = self.text.len_chars();
        if end_break && len > 0 && self.char_at(len - 1) != Some('\n') {
            changes.push((len..len, "\n".to_owned()));
        }
        for l in (0..self.text.len_lines()).rev().filter(|_| trim) {
            let (start, end) = (self.text.line_to_char(l), self.line_end(l));
            let mut from = end;
            while from > start && self.char_at(from - 1).is_some_and(|c| matches!(c, ' ' | '\t')) {
                from -= 1;
            }
            if from < end {
                changes.push((from..end, String::new()));
            }
        }
        if !changes.is_empty() {
            self.edit_around(&changes);
        }
    }

    /// Rewrite the indent of every line with what's set now.
    pub fn convert_indent(&mut self) {
        let mut changes = Vec::new();
        for l in (0..self.text.len_lines()).rev() {
            let old = self.indent(l);
            let wide = old.chars().fold(0, |col, c| col + self.advance(c, col));
            let new = if self.spaces { " ".repeat(wide) } else { "\t".repeat(wide / self.tab) + &" ".repeat(wide % self.tab) };
            if new != old {
                let start = self.text.line_to_char(l);
                changes.push((start..start + old.chars().count(), new));
            }
        }
        if !changes.is_empty() {
            self.edit_around(&changes);
        }
    }

    /// Dragged text: into `to`, and out of where it was unless it's a copy.
    pub fn move_text(&mut self, from: Range<usize>, to: usize, copy: bool) {
        if (from.start..=from.end).contains(&to) && !copy {
            return self.go(to, false);
        }
        let text = self.text.slice(from.clone()).to_string();
        let mut at = to;
        self.commit();
        if copy {
            self.edit(to..to, &text);
        } else if to < from.start {
            self.edit(from, "");
            self.edit(to..to, &text);
        } else {
            self.edit(to..to, &text);
            self.edit(from.clone(), "");
            at -= from.len();
        }
        self.place(at);
        self.caret = at + text.chars().count();
        self.commit();
    }

    // ── Bookmarks ──

    pub fn marked_lines(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.bookmarks.iter().map(|p| self.text.char_to_line(*p)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn toggle_bookmark(&mut self) {
        let line = self.line();
        let before = self.bookmarks.len();
        let text = &self.text;
        self.bookmarks.retain(|p| text.char_to_line(*p) != line);
        if self.bookmarks.len() == before {
            self.bookmarks.push(self.text.line_to_char(line));
        }
    }

    /// To the next bookmark, around the end of the file. False if there are none.
    pub fn next_bookmark(&mut self, forward: bool) -> bool {
        let (marks, line) = (self.marked_lines(), self.line());
        let to = if forward {
            marks.iter().find(|l| **l > line).or(marks.first())
        } else {
            marks.iter().rev().find(|l| **l < line).or(marks.last())
        };
        if let Some(l) = to {
            self.go(self.text.line_to_char(*l), false);
        }
        to.is_some()
    }

    // ── Snippets ──

    /// The word that ends at the caret, if nothing is selected.
    pub fn trigger(&self) -> Option<String> {
        let mut a = self.caret;
        while a > 0 && self.char_at(a - 1).is_some_and(is_word) {
            a -= 1;
        }
        (self.selection().is_empty() && a < self.caret).then(|| self.text.slice(a..self.caret).to_string())
    }

    /// Replace the last `typed` characters with a snippet, and select its first place to fill in.
    pub fn expand(&mut self, typed: usize, body: &str) {
        let start = self.caret - typed;
        let line = self.text.char_to_line(start);
        let lead = self.indent(line).chars().take(start - self.text.line_to_char(line)).collect::<String>();
        let body = body.trim_end_matches('\n').replace('\t', &self.unit()).replace('\n', &format!("\n{lead}"));
        let (text, stops) = snippet(&body);
        self.commit();
        self.edit(start..self.caret, &text);
        self.place(start + text.chars().count());
        self.commit();
        self.stops = stops.into_iter().map(|(a, b)| (start + a, start + b)).collect();
        self.select_stop();
    }

    fn select_stop(&mut self) {
        if let Some(&(a, b)) = self.stops.first() {
            self.go(a, false);
            self.go(b, true);
        }
        if self.stops.len() == 1 {
            self.stops.clear(); // the last one: nothing to go on to
        }
    }

    /// Tab in a snippet. False if the caret has left it.
    pub fn next_stop(&mut self) -> bool {
        let inside = self.stops.first().is_some_and(|(a, b)| (*a..=*b).contains(&self.caret));
        if !inside {
            self.stops.clear();
            return false;
        }
        self.stops.remove(0);
        self.select_stop();
        true
    }
}

/// `$1` and `${1:text}` in order, with `$0` last. Without a `$0`, that's the end.
fn snippet(body: &str) -> (String, Vec<(usize, usize)>) {
    let c: Vec<char> = body.chars().collect();
    let (mut out, mut len, mut stops, mut i) = (String::new(), 0, Vec::new(), 0);
    while i < c.len() {
        let digit = |k: usize| c.get(k).and_then(|d| d.to_digit(10));
        if c[i] == '\\' && matches!(c.get(i + 1), Some('$' | '\\' | '}')) {
            i += 1;
        } else if let Some(n) = digit(i + 1).filter(|_| c[i] == '$') {
            stops.push((n, len, len));
            i += 2;
            continue;
        } else if c[i] == '$' && c.get(i + 1) == Some(&'{') && digit(i + 2).is_some() {
            if let Some(e) = c[i..].iter().position(|x| *x == '}') {
                let text = c.get(i + 4..i + e).unwrap_or(&[]);
                out.extend(text);
                stops.push((digit(i + 2).unwrap_or(0), len, len + text.len()));
                len += text.len();
                i += e + 1;
                continue;
            }
        }
        out.push(c[i]);
        len += 1;
        i += 1;
    }
    if !stops.iter().any(|s| s.0 == 0) {
        stops.push((0, len, len));
    }
    stops.sort_by_key(|s| if s.0 == 0 { u32::MAX } else { s.0 });
    (out, stops.into_iter().map(|(_, a, b)| (a, b)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Doc {
        let mut d = Doc::new(4, true);
        d.text = ropey::Rope::from_str(s);
        d
    }

    fn q(text: &str, flags: &str) -> Query {
        Query { text: text.into(), case: flags.contains('c'), word: flags.contains('w'), regex: flags.contains('r') }
    }

    #[test]
    fn finds_and_replaces() {
        let mut d = doc("Cat cat concat");
        assert_eq!(d.find(&q("cat", "")).unwrap().len(), 3);
        assert_eq!(d.find(&q("cat", "cw")).unwrap(), vec![4..7]);
        let all = d.find(&q("cat", "w")).unwrap();
        d.replace_all(&all, &d.replacements(&q("cat", "w"), &all, "\\1horse"));
        assert_eq!(d.text, "\\1horse \\1horse concat", "only expressions have groups");
        d.undo();
        assert_eq!(d.text, "Cat cat concat");
        d.scope = Some((4, 14));
        assert_eq!(d.find(&q("cat", "")).unwrap(), vec![4..7, 11..14]);
    }

    #[test]
    fn expressions() {
        let mut d = doc("é a=1\nbb=22\n");
        let query = q(r"^(?:é )?(\w+)=(\d+)$", "r");
        let all = d.find(&query).unwrap();
        assert_eq!(all, vec![0..5, 6..11]);
        d.replace_all(&all, &d.replacements(&query, &all, r"\2:\1\\"));
        assert_eq!(d.text, "1:a\\\n22:bb\\\n");
        assert!(d.find(&q("(", "r")).unwrap_err().contains("unclosed"));
        assert!(d.find(&q("x*", "r")).unwrap().is_empty(), "empty matches are skipped");
    }

    #[test]
    fn sorts_and_changes_case() {
        let mut d = doc("b\nA\nb\na\n");
        d.sort_lines(false, true, true);
        assert_eq!(d.text, "A\nb\n");
        d.undo();
        d.sort_lines(true, false, false);
        assert_eq!(d.text, "b\nb\na\nA\n");
        let mut d = doc("don't STOP straße");
        d.go(0, false);
        d.go(17, true);
        d.change_case(Letters::Title);
        assert_eq!(d.text, "Don't Stop Straße");
        d.change_case(Letters::Upper);
        assert_eq!((d.text.to_string().as_str(), d.selection()), ("DON'T STOP STRASSE", 0..18));
    }

    #[test]
    fn counts() {
        let s = doc("Don't stop, well-known é.\nx").stats(0..27);
        assert_eq!(s, Stats { lines: 2, words: 5, chars: 27, letters: 23, bytes: 28 });
    }

    #[test]
    fn tidies_around_the_caret() {
        let mut d = doc("a  \n\t\nb ");
        d.go(7, false);
        d.tidy(true, true);
        assert_eq!((d.text.to_string().as_str(), d.caret), ("a\n\nb\n", 4));
        d.undo();
        assert_eq!(d.text, "a  \n\t\nb ");
        let mut d = doc("\ta\n\t  b\n");
        d.convert_indent();
        assert_eq!(d.text, "    a\n      b\n");
        d.set_indent(4, false);
        d.convert_indent();
        assert_eq!(d.text, "\ta\n\t  b\n");
    }

    #[test]
    fn moves_text() {
        for (from, to, copy, want) in [(0..2, 4, false, "cdabef"), (4..6, 1, false, "aefbcd"), (0..2, 6, true, "abcdefab"), (0..3, 2, false, "abcdef")] {
            let mut d = doc("abcdef");
            d.move_text(from, to, copy);
            assert_eq!(d.text, want);
            d.undo();
            assert_eq!(d.text, "abcdef");
        }
    }

    #[test]
    fn bookmarks_and_views_follow_edits() {
        let mut d = doc("a\nb\nc\n");
        d.go(4, false);
        d.toggle_bookmark();
        d.copy_view();
        d.go(0, false);
        d.insert("x\ny\n");
        assert_eq!(d.marked_lines(), [4]);
        assert!(d.next_bookmark(true));
        assert_eq!(d.line(), 4);
        d.go(0, false);
        d.swap_view();
        assert_eq!(d.caret, 8);
        d.undo();
        assert_eq!(d.marked_lines(), [2]);
    }

    #[test]
    fn snippets() {
        let mut d = doc("  fn");
        d.go(4, false);
        assert_eq!(d.trigger().as_deref(), Some("fn"));
        d.expand(2, "fn ${1:name}($2) {\n\t$0\n}\n");
        assert_eq!(d.text, "  fn name() {\n      \n  }");
        assert_eq!(d.selected(), "name");
        d.type_text("longer");
        assert!(d.next_stop());
        d.type_text("x");
        assert!(d.next_stop());
        assert_eq!((d.text.to_string().as_str(), d.line()), ("  fn longer(x) {\n      \n  }", 1));
        assert!(!d.next_stop());
    }
}
