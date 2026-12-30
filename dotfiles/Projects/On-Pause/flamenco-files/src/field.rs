//! One line of text to type into: find, replace, paths.

use smithay_client_toolkit::seat::keyboard::Keysym;

#[derive(Default)]
pub struct Field {
    pub text: String,
    /// in characters
    pub caret: usize,
    /// everything is selected
    pub all: bool,
    /// only what's before the caret is: a file's name without its extension
    pub stem: bool,
}

impl Field {
    pub fn set(&mut self, text: impl Into<String>, all: bool) {
        self.text = text.into();
        self.caret = self.text.chars().count();
        self.all = all && !self.text.is_empty();
        self.stem = false;
    }

    /// Select the first `n` characters.
    pub fn select_first(&mut self, n: usize) {
        self.caret = n;
        self.all = false;
        self.stem = n > 0;
    }

    fn drop_stem(&mut self) {
        self.text.replace_range(..self.byte(self.caret), "");
        self.caret = 0;
    }

    fn byte(&self, at: usize) -> usize {
        self.text.char_indices().nth(at).map_or(self.text.len(), |(i, _)| i)
    }

    pub fn before(&self) -> &str {
        &self.text[..self.byte(self.caret)]
    }

    pub fn insert(&mut self, s: &str) {
        if std::mem::take(&mut self.all) {
            self.set("", false);
        }
        if std::mem::take(&mut self.stem) {
            self.drop_stem();
        }
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.byte(self.caret), &s);
        self.caret += s.chars().count();
    }

    /// Remove this many bytes on both sides of the caret, as far as they're whole characters.
    pub fn delete(&mut self, before: usize, after: usize) {
        (self.all, self.stem) = (false, false);
        let at = self.byte(self.caret);
        let (from, to) = (at.saturating_sub(before), (at + after).min(self.text.len()));
        if self.text.is_char_boundary(from) && self.text.is_char_boundary(to) {
            self.caret = self.text[..from].chars().count();
            self.text.replace_range(from..to, "");
        }
    }

    /// True if the key meant something here.
    pub fn key(&mut self, key: Keysym, ctrl: bool) -> bool {
        let len = self.text.chars().count();
        let all = std::mem::take(&mut self.all);
        let stem = std::mem::take(&mut self.stem);
        match key {
            Keysym::a if ctrl => self.all = len > 0,
            Keysym::BackSpace | Keysym::Delete if all => self.set("", false),
            Keysym::BackSpace | Keysym::Delete if stem => self.drop_stem(),
            Keysym::Left if stem => self.caret = 0,
            Keysym::Right if stem => {}
            Keysym::BackSpace if ctrl => {
                // back to the last / or space, so paths go one folder at a time
                let head = self.before().trim_end_matches(['/', ' ']);
                let keep = head.rfind(['/', ' ']).map_or(0, |i| i + 1);
                let count = self.text[..keep].chars().count();
                self.text.replace_range(keep..self.byte(self.caret), "");
                self.caret = count;
            }
            Keysym::BackSpace if self.caret > 0 => {
                self.caret -= 1;
                self.text.remove(self.byte(self.caret));
            }
            Keysym::Delete if self.caret < len => {
                self.text.remove(self.byte(self.caret));
            }
            Keysym::BackSpace | Keysym::Delete => {}
            Keysym::Left => self.caret = if all { 0 } else { self.caret.saturating_sub(1) },
            Keysym::Right => self.caret = if all { len } else { (self.caret + 1).min(len) },
            Keysym::Home => self.caret = 0,
            Keysym::End => self.caret = len,
            _ => {
                self.all = all;
                self.stem = stem;
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits() {
        let mut f = Field::default();
        f.set("~/a é/b", false);
        f.key(Keysym::BackSpace, true);
        assert_eq!((f.text.as_str(), f.caret), ("~/a é/", 6));
        f.key(Keysym::Left, false);
        f.insert("x\n");
        assert_eq!(f.text, "~/a éx/");
        f.key(Keysym::a, true);
        f.insert("n");
        assert_eq!((f.text.as_str(), f.caret), ("n", 1));
        f.set("été.txt", false);
        f.select_first(3);
        f.insert("no");
        f.insert("w");
        assert_eq!((f.text.as_str(), f.caret), ("now.txt", 3));
    }
}
