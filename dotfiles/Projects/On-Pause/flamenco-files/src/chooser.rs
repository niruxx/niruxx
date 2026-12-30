//! One isolated Files window per portal request. Only an explicit acceptance
//! writes a response. Closing the window produces EOF (cancellation).
use crate::{apps, loc::Loc, vfs::Entry};
use serde::Deserialize;
use std::sync::OnceLock;

pub static REQUEST: OnceLock<Chooser> = OnceLock::new();

type Filter = (String, Vec<(u32, String)>);
type Choice = (String, String, Vec<(String, String)>, String);

#[derive(Clone, Deserialize, Default)]
#[serde(default)]
pub struct Chooser {
    pub title: String,
    pub accept: String,
    pub save: bool,
    pub directory: bool,
    pub multiple: bool,
    pub name: String,
    pub filters: Vec<Filter>,
    pub filter: usize,
    pub choices: Vec<Choice>,
}

impl Chooser {
    pub fn visible(&self, e: &Entry) -> bool {
        if e.dir {
            return true;
        }
        if self.directory {
            return false;
        }
        let Some((_, rules)) = self.filters.get(self.filter) else { return true };
        rules.is_empty()
            || rules.iter().any(|(kind, pattern)| {
                if *kind == 1 {
                    let mime = apps::mime(&e.name, false);
                    return pattern == &mime || pattern.strip_suffix('*').is_some_and(|part| mime.starts_with(part));
                }
                let (Ok(p), Ok(s)) = (std::ffi::CString::new(pattern.as_str()), std::ffi::CString::new(e.name.as_str())) else { return false };
                // SAFETY: both C strings are valid for the duration of fnmatch.
                unsafe { libc::fnmatch(p.as_ptr(), s.as_ptr(), 0) == 0 }
            })
    }

    pub fn finish(&self, files: &[Loc]) {
        let uris: Vec<_> = files.iter().map(Loc::uri).collect();
        let choices: Vec<_> = self.choices.iter().map(|(id, _, _, value)| (id, value)).collect();
        println!("{}", serde_json::json!({"uris":uris,"filter":self.filter,"choices":choices}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_keep_navigation() {
        let mut chooser = Chooser { filters: vec![("Text".into(), vec![(0, "*.txt".into())])], ..Default::default() };
        let file = Entry::bare(Loc::Local("/tmp/file.txt".into()), false);
        assert!(chooser.visible(&file));
        assert!(!chooser.visible(&Entry::bare(Loc::Local("/tmp/image.png".into()), false)));
        chooser.directory = true;
        assert!(!chooser.visible(&file));
        assert!(chooser.visible(&Entry::bare(Loc::Local("/tmp".into()), true)));
    }
}
