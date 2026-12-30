//! How a file wants to be written: from a modeline, .editorconfig files, or its own text.

use ropey::Rope;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub tab: Option<usize>,
    pub spaces: Option<bool>,
    pub crlf: Option<bool>,
    pub trim: Option<bool>,
    pub end_break: Option<bool>,
    pub margin: Option<usize>,
    pub lang: Option<String>,
}

impl Style {
    /// Fill in what's missing here from `o`.
    pub fn or(self, o: Self) -> Self {
        Self {
            tab: self.tab.or(o.tab),
            spaces: self.spaces.or(o.spaces),
            crlf: self.crlf.or(o.crlf),
            trim: self.trim.or(o.trim),
            end_break: self.end_break.or(o.end_break),
            margin: self.margin.or(o.margin),
            lang: self.lang.or(o.lang),
        }
    }

    /// Vim's `vim: set ts=4 et:` and Emacs's `-*- mode: c; tab-width: 4 -*-`, near either end.
    pub fn modeline(text: &Rope) -> Self {
        let n = text.len_lines();
        let mut out = Self::default();
        for l in (0..n.min(5)).chain(n.saturating_sub(5).max(5)..n) {
            let line: String = text.line(l).chars().take(300).collect();
            if let Some(i) = ["vim:", "vi:", "ex:"].iter().find_map(|k| {
                let i = line.find(k)?;
                (i == 0 || line[..i].ends_with([' ', '\t'])).then_some(i + k.len())
            }) {
                out = out.or(vim(&line[i..]));
            }
            if let Some((mode, _)) = line.split_once("-*-").and_then(|(_, r)| r.split_once("-*-")) {
                out = out.or(emacs(mode));
            }
        }
        out
    }

    /// The nearest file wins, up to one that says `root = true`.
    pub fn editorconfig(path: &Path) -> Self {
        let mut out = Self::default();
        for dir in path.ancestors().skip(1) {
            let Ok(text) = std::fs::read_to_string(dir.join(".editorconfig")) else { continue };
            let Ok(name) = path.strip_prefix(dir) else { continue };
            let (style, root) = editorconfig(&text, &name.to_string_lossy());
            out = out.or(style);
            if root {
                break;
            }
        }
        out
    }

    /// What most of the file's own lines do.
    pub fn detect(text: &Rope) -> Self {
        let (mut tabs, mut spaces, mut last) = (0, 0, 0usize);
        let mut steps = [0; 9];
        for line in text.lines().take(2000) {
            let lead = line.chars().take_while(|c| *c == ' ').count();
            match line.get_char(lead) {
                Some('\t') if lead == 0 => tabs += 1,
                None | Some('\n' | '\r' | '\t') => continue,
                // the middle of a block comment is one off
                Some('*') if lead % 2 == 1 => continue,
                _ => {
                    spaces += (lead > 1) as usize;
                    if let Some(n) = steps.get_mut(lead.saturating_sub(last)).filter(|_| lead > last + 1) {
                        *n += 1;
                    }
                    last = lead;
                }
            }
        }
        if tabs + spaces < 2 {
            return Self::default();
        }
        if tabs > spaces {
            return Self { spaces: Some(false), ..Self::default() };
        }
        let best = (2..9).rev().max_by_key(|n| steps[*n]).filter(|n| steps[*n] > 0);
        Self { spaces: Some(true), tab: best, ..Self::default() }
    }
}

fn number(s: &str) -> Option<usize> {
    s.trim().parse().ok().filter(|n| (1..=16).contains(n))
}

fn vim(s: &str) -> Style {
    let mut out = Style::default();
    let mut shift = None;
    // `set a b:` ends at a colon; without `set`, colons separate
    let s = s.trim_start();
    let body = match s.strip_prefix("set ").or_else(|| s.strip_prefix("se ")) {
        Some(r) => r.split(':').next().unwrap_or(""),
        None => s,
    };
    for word in body.split([' ', ':', '\n', '\t']) {
        let (k, v) = word.split_once('=').unwrap_or((word, ""));
        match k {
            "ts" | "tabstop" => out.tab = number(v),
            "sw" | "shiftwidth" | "sts" | "softtabstop" => shift = number(v).or(shift),
            "et" | "expandtab" => out.spaces = Some(true),
            "noet" | "noexpandtab" => out.spaces = Some(false),
            "tw" | "textwidth" => out.margin = v.parse().ok().filter(|n| *n > 0),
            "ft" | "filetype" | "syntax" => out.lang = Some(v.to_owned()),
            "ff" | "fileformat" => out.crlf = Some(v == "dos"),
            _ => {}
        }
    }
    if out.spaces != Some(false) {
        out.tab = shift.or(out.tab);
    }
    out
}

fn emacs(s: &str) -> Style {
    let mut out = Style::default();
    for part in s.split(';') {
        let Some((k, v)) = part.split_once(':') else {
            if s.trim() == part.trim() && !part.trim().is_empty() {
                out.lang = Some(part.trim().to_owned());
            }
            continue;
        };
        match k.trim().to_ascii_lowercase().as_str() {
            "mode" => out.lang = Some(v.trim().to_owned()),
            "tab-width" | "c-basic-offset" => out.tab = number(v).or(out.tab),
            "indent-tabs-mode" => out.spaces = Some(v.trim() == "nil"),
            "fill-column" => out.margin = v.trim().parse().ok(),
            _ => {}
        }
    }
    out
}

fn editorconfig(text: &str, name: &str) -> (Style, bool) {
    let (mut root, mut inside, mut head) = (false, false, true);
    let mut all = std::collections::HashMap::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])) {
        if let Some(p) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            head = false;
            inside = matches(p, name);
        } else if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
            if head && k == "root" {
                root = v == "true";
            } else if inside {
                all.insert(k, v); // later sections win
            }
        }
    }
    let get = |k: &str| all.get(k).map(String::as_str);
    let flag = |k: &str| get(k).and_then(|v| v.parse().ok());
    let spaces = get("indent_style").and_then(|v| match v {
        "space" => Some(true),
        "tab" => Some(false),
        _ => None,
    });
    let (size, width) = (get("indent_size").and_then(number), get("tab_width").and_then(number));
    let style = Style {
        tab: if spaces == Some(false) { width.or(size) } else { size.or(width) },
        spaces,
        crlf: get("end_of_line").and_then(|v| match v {
            "crlf" => Some(true),
            "lf" => Some(false),
            _ => None,
        }),
        trim: flag("trim_trailing_whitespace"),
        end_break: flag("insert_final_newline"),
        margin: get("max_line_length").and_then(|v| v.parse().ok()).filter(|n| *n > 0),
        lang: None,
    };
    (style, root)
}

enum Part {
    One(char),
    Any,
    /// `*`: anything but a slash
    Star,
    /// `**`
    Deep,
    Set(bool, Vec<(char, char)>),
}

fn matches(pattern: &str, name: &str) -> bool {
    let p = pattern.strip_prefix('/').unwrap_or(pattern);
    let anywhere = !pattern.contains('/');
    let mut all = vec![];
    braces(p, &mut all);
    all.iter().any(|p| {
        let name = if anywhere { name.rsplit('/').next().unwrap_or(name) } else { name };
        glob(&parts(p), &name.chars().collect::<Vec<_>>())
    })
}

/// `{a,b}` and `{1..3}`, written out.
fn braces(p: &str, out: &mut Vec<String>) {
    const MOST: usize = 500;
    let mut depth = 0;
    let (mut open, mut cuts) = (0, vec![]);
    for (i, c) in p.char_indices() {
        match c {
            '{' => {
                if depth == 0 {
                    (open, cuts) = (i, vec![]);
                }
                depth += 1;
            }
            ',' if depth == 1 => cuts.push(i),
            '}' if depth > 0 => {
                depth -= 1;
                if depth > 0 {
                    continue;
                }
                let (head, tail, body) = (&p[..open], &p[i + 1..], &p[open + 1..i]);
                let range = body.split_once("..").and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?)));
                let choices: Vec<String> = if let Some((a, b)) = range {
                    (a.min(b)..=a.max(b)).take(MOST).map(|n| n.to_string()).collect()
                } else if cuts.is_empty() {
                    break; // {x} is just that
                } else {
                    let mut from = open + 1;
                    cuts.iter().chain([&i]).map(|c| p[std::mem::replace(&mut from, c + 1)..*c].to_owned()).collect()
                };
                for c in choices {
                    if out.len() < MOST {
                        braces(&format!("{head}{c}{tail}"), out);
                    }
                }
                return;
            }
            _ => {}
        }
    }
    out.push(p.to_owned());
}

fn parts(p: &str) -> Vec<Part> {
    let c: Vec<char> = p.chars().collect();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        match c[i] {
            '\\' if i + 1 < c.len() => {
                i += 1;
                out.push(Part::One(c[i]));
            }
            '?' => out.push(Part::Any),
            '*' if c.get(i + 1) == Some(&'*') => {
                i += 1;
                out.push(Part::Deep);
            }
            '*' => out.push(Part::Star),
            '[' => match c[i..].iter().position(|x| *x == ']').filter(|n| *n > 1) {
                Some(n) => {
                    let not = c[i + 1] == '!';
                    let body = &c[i + 1 + not as usize..i + n];
                    let (mut k, mut set) = (0, vec![]);
                    while k < body.len() {
                        if body.get(k + 1) == Some(&'-') && k + 2 < body.len() {
                            set.push((body[k], body[k + 2]));
                            k += 3;
                        } else {
                            set.push((body[k], body[k]));
                            k += 1;
                        }
                    }
                    out.push(Part::Set(not, set));
                    i += n;
                }
                None => out.push(Part::One('[')),
            },
            x => out.push(Part::One(x)),
        }
        i += 1;
    }
    out
}

/// Every place the pattern can be at once, so no pattern is slow.
fn glob(p: &[Part], name: &[char]) -> bool {
    let mut at = vec![false; p.len() + 1];
    at[0] = true;
    let skip = |at: &mut Vec<bool>| {
        for i in 0..p.len() {
            if at[i] && matches!(p[i], Part::Star | Part::Deep) {
                at[i + 1] = true;
            }
        }
    };
    skip(&mut at);
    for c in name {
        let mut next = vec![false; p.len() + 1];
        for i in (0..p.len()).filter(|i| at[*i]) {
            match &p[i] {
                Part::One(x) => next[i + 1] |= x == c,
                Part::Any => next[i + 1] |= *c != '/',
                Part::Star => next[i] |= *c != '/',
                Part::Deep => next[i] = true,
                Part::Set(not, s) => next[i + 1] |= s.iter().any(|(a, b)| (a..=b).contains(&c)) != *not,
            }
        }
        skip(&mut next);
        at = next;
    }
    at[p.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        for (p, n, yes) in [
            ("*", "a/b.rs", true),
            ("*.rs", "a/b.rs", true),
            ("*.{js,py}", "x.py", true),
            ("*.{js,py}", "x.rs", false),
            ("lib/**.js", "lib/a/b.js", true),
            ("lib/*.js", "lib/a/b.js", false),
            ("/*.md", "a/b.md", false),
            ("[Mm]akefile", "makefile", true),
            ("[!a]x", "ax", false),
            ("f{1..3}", "f2", true),
            ("f{1..3}", "f4", false),
            ("{one}", "{one}", true),
        ] {
            assert_eq!(matches(p, n), yes, "{p} on {n}");
        }
    }

    #[test]
    fn reads_editorconfig() {
        let text = "root = true\n[*]\nindent_style = space\nindent_size = 2\ninsert_final_newline=true\n[*.go]\nindent_style = tab\ntab_width = 8\nmax_line_length = 100\n";
        let (s, root) = editorconfig(text, "src/a.go");
        assert!(root);
        assert_eq!((s.tab, s.spaces, s.end_break, s.margin), (Some(8), Some(false), Some(true), Some(100)));
        assert_eq!(editorconfig(text, "a.js").0.tab, Some(2));
    }

    #[test]
    fn reads_modelines_and_text() {
        let s = Style::modeline(&Rope::from_str("x\n# vim: set ts=8 sw=2 et ft=python:\n"));
        assert_eq!((s.tab, s.spaces, s.lang.as_deref()), (Some(2), Some(true), Some("python")));
        let s = Style::modeline(&Rope::from_str("/* -*- mode: c; tab-width: 8; indent-tabs-mode: t -*- */"));
        assert_eq!((s.tab, s.spaces, s.lang.as_deref()), (Some(8), Some(false), Some("c")));
        let d = |t: &str| Style::detect(&Rope::from_str(t));
        assert_eq!(d("a\n  b\n    c\n  d\ne\n"), Style { tab: Some(2), spaces: Some(true), ..Style::default() });
        assert_eq!(d("a\n\tb\n\t\tc\n").spaces, Some(false));
        assert_eq!(d("a\n/*\n * x\n */\n"), Style::default());
    }
}
