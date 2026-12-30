//! Translations. The English text in the source is the key; lang/*.po has the rest.
//! `tools/strings.py` collects the texts for translators.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Compiled in. More can be put in `flamenco-files/lang/xx.po` in a data folder.
const BUILT_IN: [(&str, &str); 2] = [("de", include_str!("../lang/de.po")), ("es", include_str!("../lang/es.po"))];

struct Catalog {
    texts: HashMap<String, Vec<&'static str>>,
    plural: String,
}

static CATALOG: OnceLock<Option<Catalog>> = OnceLock::new();

/// Read the user's language. Until then, and without a translation, everything is English.
pub fn init() {
    let get = |v: &str| std::env::var(v).ok().filter(|s| !s.is_empty());
    // SAFETY: called once, before there are other threads. Dates come out in this language.
    unsafe { libc::setlocale(libc::LC_TIME, c"".as_ptr()) };
    let main = get("LC_ALL").or_else(|| get("LC_MESSAGES")).or_else(|| get("LANG")).unwrap_or_default();
    // as in gettext: C means English, whatever LANGUAGE says
    let list = if matches!(main.split('.').next(), Some("" | "C" | "POSIX")) { String::new() } else { get("LANGUAGE").unwrap_or(main) };
    let _ = CATALOG.set(find(&list));
}

fn find(list: &str) -> Option<Catalog> {
    for l in list.split(':') {
        let full = l.split(['.', '@']).next().unwrap_or("");
        let short = full.split('_').next().unwrap_or("");
        for name in [full, short] {
            if name == "en" {
                return None;
            }
            // it becomes part of a path
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
            let file = crate::apps::data_dirs().into_iter().find_map(|d| std::fs::read_to_string(d.join(format!("flamenco-files/lang/{name}.po"))).ok());
            let text = file.or_else(|| BUILT_IN.iter().find(|b| b.0 == name).map(|b| b.1.to_owned()));
            if let Some(t) = text {
                return Some(parse(&t));
            }
        }
    }
    None
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    let inner = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or("");
    let (mut out, mut chars) = (String::new(), inner.chars());
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c) => out.push(c),
                None => {}
            },
            (c, _) => out.push(c),
        }
    }
    out
}

/// A gettext .po file. Fuzzy and empty translations are left out.
fn parse(text: &str) -> Catalog {
    let mut c = Catalog { texts: HashMap::new(), plural: "n != 1".into() };
    let (mut id, mut strs, mut fuzzy) = (None::<String>, Vec::<String>::new(), false);
    // which text a line with only quotes continues: 0 the id, 1 the plural, 2 a translation
    let mut part = 0;
    let mut store = |id: &mut Option<String>, strs: &mut Vec<String>, fuzzy: &mut bool| {
        let (Some(id), strs, fuzzy) = (id.take(), std::mem::take(strs), std::mem::take(fuzzy)) else { return };
        if id.is_empty() {
            let head = strs.concat();
            if let Some(p) = head.lines().find_map(|l| l.strip_prefix("Plural-Forms:")?.split_once("plural=")) {
                c.plural = p.1.trim().trim_end_matches(';').to_owned();
            }
        } else if !fuzzy && !strs.is_empty() && strs.iter().all(|s| !s.is_empty()) {
            // they're needed for as long as the program runs
            c.texts.insert(id, strs.into_iter().map(|s| &*s.leak()).collect());
        }
    };
    for l in text.lines().map(str::trim) {
        if let Some(flags) = l.strip_prefix("#,") {
            store(&mut id, &mut strs, &mut fuzzy);
            fuzzy = flags.contains("fuzzy");
        } else if l.starts_with('#') || l.is_empty() {
            continue;
        } else if let Some(t) = l.strip_prefix("msgid_plural") {
            part = 1;
            let _ = t;
        } else if let Some(t) = l.strip_prefix("msgid") {
            if id.is_some() {
                store(&mut id, &mut strs, &mut fuzzy);
            }
            (id, part) = (Some(unquote(t)), 0);
        } else if let Some(t) = l.strip_prefix("msgstr") {
            strs.push(unquote(t.trim_start_matches(|c: char| c == '[' || c == ']' || c.is_ascii_digit())));
            part = 2;
        } else if l.starts_with('"') {
            match part {
                0 => id.get_or_insert_default().push_str(&unquote(l)),
                2 => strs.last_mut().expect("follows a msgstr").push_str(&unquote(l)),
                _ => {}
            }
        }
    }
    store(&mut id, &mut strs, &mut fuzzy);
    c
}

/// Which plural form goes with `n`: the C expression from Plural-Forms.
fn form(rule: &str, n: usize) -> usize {
    struct P<'a>(&'a [u8], usize);
    impl P<'_> {
        fn eat(&mut self, what: &str) -> bool {
            while self.0.first() == Some(&b' ') {
                self.0 = &self.0[1..];
            }
            let yes = self.0.starts_with(what.as_bytes());
            if yes {
                self.0 = &self.0[what.len()..];
            }
            yes
        }
        fn choose(&mut self) -> usize {
            let c = self.binary(0);
            if !self.eat("?") {
                return c;
            }
            let a = self.choose();
            self.eat(":");
            let b = self.choose();
            if c != 0 { a } else { b }
        }
        fn binary(&mut self, level: usize) -> usize {
            const OPS: [&[&str]; 6] = [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
            let Some(ops) = OPS.get(level) else { return self.one() };
            let mut a = self.binary(level + 1);
            while let Some(op) = ops.iter().find(|o| self.eat(o)) {
                let b = self.binary(level + 1);
                a = match *op {
                    "||" => (a != 0 || b != 0) as usize,
                    "&&" => (a != 0 && b != 0) as usize,
                    "==" => (a == b) as usize,
                    "!=" => (a != b) as usize,
                    "<=" => (a <= b) as usize,
                    ">=" => (a >= b) as usize,
                    "<" => (a < b) as usize,
                    ">" => (a > b) as usize,
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    "/" => a.checked_div(b).unwrap_or(0),
                    _ => a.checked_rem(b).unwrap_or(0),
                };
            }
            a
        }
        fn one(&mut self) -> usize {
            if self.eat("(") {
                let v = self.choose();
                self.eat(")");
                return v;
            }
            if self.eat("n") {
                return self.1;
            }
            let digits = self.0.iter().take_while(|b| b.is_ascii_digit()).count();
            let v = std::str::from_utf8(&self.0[..digits]).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
            self.0 = &self.0[digits..];
            v
        }
    }
    P(rule.as_bytes(), n).choose()
}

/// This text in the user's language.
pub fn tr(s: &'static str) -> &'static str {
    let c = CATALOG.get().and_then(Option::as_ref);
    c.and_then(|c| c.texts.get(s)?.first().copied()).unwrap_or(s)
}

pub fn plural(one: &'static str, many: &'static str, n: usize) -> &'static str {
    let found = CATALOG.get().and_then(Option::as_ref).and_then(|c| {
        let t = c.texts.get(one)?;
        t.get(form(&c.plural, n)).or(t.last()).copied()
    });
    found.unwrap_or(if n == 1 { one } else { many })
}

/// Marks a text in a table, where `tr` can't be called yet.
pub const fn mark(s: &'static str) -> &'static str {
    s
}

/// Puts values in for {names}. What's put in isn't looked at again.
pub fn fill(mut text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len() + 24);
    while let Some(i) = text.find('{') {
        let end = text[i..].find('}').map(|e| i + e);
        let value = end.and_then(|e| values.iter().find(|v| v.0 == &text[i + 1..e]));
        out.push_str(&text[..i]);
        match (value, end) {
            (Some(v), Some(e)) => {
                out.push_str(&v.1);
                text = &text[e + 1..];
            }
            _ => {
                out.push('{');
                text = &text[i + 1..];
            }
        }
    }
    out + text
}

/// `trf!("Renaming to “{name}”", name)`
#[macro_export]
macro_rules! trf {
    ($text:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        $crate::lang::fill($crate::lang::tr($text), &[$((stringify!($name), $crate::trf!(@ $name $(, $value)?))),*])
    };
    (@ $name:ident) => { $name.to_string() };
    (@ $name:ident, $value:expr) => { $value.to_string() };
}

/// `trn!(count, "{n} item", "{n} items")`
#[macro_export]
macro_rules! trn {
    ($n:expr, $one:literal, $many:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {{
        let n = $n as usize;
        $crate::lang::fill($crate::lang::plural($one, $many, n), &[("n", n.to_string()) $(, (stringify!($name), $crate::trf!(@ $name $(, $value)?)))*])
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_po() {
        let c = parse("msgid \"\"\nmsgstr \"\"\n\"Plural-Forms: nplurals=3; plural=(n==1 ? 0 : n<5 ? 1 : 2);\\n\"\n\n#, fuzzy\nmsgid \"A\"\nmsgstr \"X\"\n\nmsgid \"B \"\n\"b\"\nmsgstr \"Y\\\"\\n\"\n\nmsgid \"{n} item\"\nmsgid_plural \"{n} items\"\nmsgstr[0] \"a\"\nmsgstr[1] \"b\"\nmsgstr[2] \"c\"\nmsgid \"C\"\nmsgstr \"\"\n");
        assert_eq!(c.texts.len(), 2, "fuzzy and empty ones don't count");
        assert_eq!(c.texts["B b"], ["Y\"\n"]);
        assert_eq!(c.texts["{n} item"], ["a", "b", "c"]);
        assert_eq!([1, 3, 7].map(|n| form(&c.plural, n)), [0, 1, 2]);
    }

    #[test]
    fn plural_rules() {
        let polish = "(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2)";
        assert_eq!([1, 2, 5, 12, 22, 25].map(|n| form(polish, n)), [0, 1, 2, 2, 1, 2]);
        assert_eq!([0, 1, 2].map(|n| form("n > 1", n)), [0, 0, 1]);
        assert_eq!(form("0", 9), 0);
    }

    /// Every translation has the same {names} as the English, or a value would go missing.
    #[test]
    fn translations_are_whole() {
        let names = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0.to_owned())).collect();
            v.sort();
            v
        };
        for (lang, text) in BUILT_IN {
            let c = parse(text);
            assert!(!c.texts.is_empty(), "{lang} is empty");
            for (id, all) in &c.texts {
                // the singular may leave the number out
                all.iter().skip((all.len() > 1) as usize).for_each(|t| assert_eq!(names(id), names(t), "{lang}: {id}"));
            }
        }
    }

    #[test]
    fn fills_in() {
        let name = "{n}";
        assert_eq!(trf!("“{name}” of {x} {what}", name, x = 3), "“{n}” of 3 {what}");
        assert_eq!(trn!(1, "{n} item", "{n} items"), "1 item");
        assert_eq!(trn!(0, "{n} item", "{n} items"), "0 items");
    }
}
