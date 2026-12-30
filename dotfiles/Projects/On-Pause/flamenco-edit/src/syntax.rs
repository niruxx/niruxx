//! Syntax colors: a small line scanner that knows comments, strings, numbers and words.
//! Not a parser, so it stays fast on any file and needs no grammar for each language.

use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Comment,
    Str,
    Number,
    Keyword,
    Type,
    Call,
    Key,
    Heading,
    Strong,
    Code,
    Punct,
    /// a line taken out, in a diff
    Removed,
}

impl Kind {
    pub const ALL: [Self; 13] = [
        Self::Text,
        Self::Comment,
        Self::Str,
        Self::Number,
        Self::Keyword,
        Self::Type,
        Self::Call,
        Self::Key,
        Self::Heading,
        Self::Strong,
        Self::Code,
        Self::Punct,
        Self::Removed,
    ];
}

/// What a line starts inside of.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Normal,
    /// a block comment
    Comment,
    /// a string that spans lines, by its index in `Lang::blocks`
    Block(u8),
    /// a Markdown code fence
    Fence,
}

pub struct Lang {
    pub name: &'static str,
    ext: &'static [&'static str],
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// strings that span lines
    blocks: &'static [&'static str],
    quotes: &'static str,
    words: &'static str,
    style: Style,
}

#[derive(PartialEq)]
enum Style {
    Code,
    /// `key = value` or `key: value`
    Data,
    Markdown,
    Diff,
    Plain,
}

const C_WORDS: &str = "auto break case char const continue default do double else enum extern float for goto if inline int long register return short signed sizeof static struct switch typedef union unsigned void volatile while bool true false nullptr NULL class namespace new delete private protected public template this throw try catch typename using virtual override final constexpr noexcept operator friend explicit mutable concept requires co_await co_return co_yield import module export";
const JS_WORDS: &str = "async await break case catch class const continue debugger default delete do else export extends false finally for from function get if import in instanceof interface let new null of return set static super switch this throw true try type typeof undefined var void while with yield readonly property signal alias pragma required component enum implements declare namespace abstract as private public protected string number boolean any real int bool list color url";

#[allow(clippy::too_many_arguments)] // one line of the table below
const fn lang(
    name: &'static str,
    ext: &'static [&'static str],
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    blocks: &'static [&'static str],
    quotes: &'static str,
    words: &'static str,
    style: Style,
) -> Lang {
    Lang { name, ext, line, block, blocks, quotes, words, style }
}

const C: Option<(&str, &str)> = Some(("/*", "*/"));

static LANGS: &[Lang] = &[
    lang("Plain text", &["txt", "log"], &[], None, &[], "", "", Style::Plain),
    lang("Markdown", &["md", "markdown", "readme.md"], &[], None, &[], "", "", Style::Markdown),
    lang("Rust", &["rs"], &["//"], C, &[], "\"", "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize", Style::Code),
    lang("C", &["c", "h"], &["//"], C, &[], "\"'", C_WORDS, Style::Code),
    lang("C++", &["cpp", "cc", "cxx", "hpp", "hh"], &["//"], C, &[], "\"'", C_WORDS, Style::Code),
    lang("GLSL", &["glsl", "vert", "frag"], &["//"], C, &[], "", "in out inout uniform varying attribute layout precision highp mediump lowp void float int bool vec2 vec3 vec4 mat2 mat3 mat4 sampler2D const if else for while return struct flat discard true false", Style::Code),
    lang("Python", &["py", "pyi", "sconstruct"], &["#"], None, &["\"\"\"", "'''"], "\"'", "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield match case self", Style::Code),
    lang("JavaScript", &["js", "mjs", "cjs", "jsx"], &["//"], C, &["`"], "\"'", JS_WORDS, Style::Code),
    lang("TypeScript", &["ts", "tsx"], &["//"], C, &["`"], "\"'", JS_WORDS, Style::Code),
    lang("QML", &["qml"], &["//"], C, &["`"], "\"'", JS_WORDS, Style::Code),
    lang("Go", &["go"], &["//"], C, &["`"], "\"'", "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var nil true false string int bool byte rune error float64 float32 int64 uint", Style::Code),
    lang("Java", &["java"], &["//"], C, &["\"\"\""], "\"'", "abstract boolean break byte case catch char class const continue default do double else enum extends final finally float for fun if implements import in instanceof int interface is long namespace native new null object override package private protected public return short static string super switch synchronized this throw throws true false try using val var void volatile when while", Style::Code),
    lang("Zig", &["zig"], &["//"], None, &[], "\"'", "align and anytype asm break catch comptime const continue defer else enum errdefer error export extern false fn for if inline null opaque or orelse packed pub return struct switch test true try undefined union unreachable usingnamespace var void while bool u8 u16 u32 u64 usize i32 i64 f32 f64", Style::Code),
    lang("Lua", &["lua"], &["--"], Some(("--[[", "]]")), &[], "\"'", "and break do else elseif end false for function goto if in local nil not or repeat return then true until while", Style::Code),
    lang("Shell", &["sh", "bash", "zsh", "fish", "pkgbuild", ".bashrc", ".zshrc", ".profile"], &["#"], None, &[], "\"'", "if then else elif fi for while until do done case esac in function return local export readonly set unset shift break continue exit echo cd source test end begin", Style::Code),
    lang("Makefile", &["makefile", "mk"], &["#"], None, &[], "\"'", "include ifeq ifneq ifdef ifndef else endif define endef export override", Style::Code),
    lang("CMake", &["cmake", "cmakelists.txt"], &["#"], None, &[], "\"", "if else elseif endif foreach endforeach while endwhile function endfunction macro endmacro set include project add_executable add_library find_package target_link_libraries install REQUIRED PRIVATE PUBLIC INTERFACE", Style::Code),
    lang("SQL", &["sql"], &["--"], C, &[], "'\"", "select from where insert into values update delete create table drop alter join left right inner outer on group by order having limit as and or not null primary key SELECT FROM WHERE INSERT INTO VALUES UPDATE DELETE CREATE TABLE DROP ALTER JOIN LEFT RIGHT INNER OUTER ON GROUP BY ORDER HAVING LIMIT AS AND OR NOT NULL PRIMARY KEY", Style::Code),
    lang("CSS", &["css", "scss"], &[], C, &[], "\"'", "important inherit initial unset none auto", Style::Data),
    lang("HTML", &["html", "htm", "xml", "svg", "ui"], &[], Some(("<!--", "-->")), &[], "\"", "", Style::Code),
    lang("TOML", &["toml", "lock"], &["#"], None, &["\"\"\"", "'''"], "\"'", "true false inf nan", Style::Data),
    lang("JSON", &["json", "jsonc"], &["//"], C, &[], "\"", "true false null", Style::Data),
    lang("YAML", &["yaml", "yml"], &["#"], None, &[], "\"'", "true false null yes no", Style::Data),
    lang("KDL", &["kdl"], &["//"], C, &[], "\"", "true false null", Style::Code),
    lang("PHP", &["php"], &["//", "#"], C, &[], "\"'", "abstract and array as break case catch class const continue declare default do echo else elseif extends false final finally fn for foreach function global if implements include instanceof interface match namespace new null or private protected public readonly require require_once return self static string int bool switch this throw trait true try use var while yield", Style::Code),
    lang("Ruby", &["rb", "gemfile", "rakefile"], &["#"], Some(("=begin", "=end")), &[], "\"'", "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo require rescue retry return self super then true undef unless until when while yield attr_accessor attr_reader", Style::Code),
    lang("Perl", &["pl", "pm"], &["#"], None, &[], "\"'", "and cmp do else elsif eq for foreach if last local my ne next no not or our package print redo ref require return sub undef unless until use while", Style::Code),
    lang("Kotlin", &["kt", "kts"], &["//"], C, &["\"\"\""], "\"'", "abstract as break by class companion const constructor continue data do else enum false final finally for fun if import in init inline interface internal is it lateinit null object open operator out override package private protected public return sealed super suspend this throw true try typealias val var when where while", Style::Code),
    lang("C#", &["cs"], &["//"], C, &["\"\"\""], "\"'", "abstract as async await base bool break byte case catch char class const continue decimal default delegate do double else enum event explicit extern false finally fixed float for foreach get if implicit in int interface internal is lock long namespace new null object operator out override params private protected public readonly record ref return sealed set short sizeof static string struct switch this throw true try typeof uint ulong using var virtual void volatile where while yield", Style::Code),
    lang("Swift", &["swift"], &["//"], C, &["\"\"\""], "\"", "actor any as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func guard if import in init inout internal is lazy let mutating nil open operator override private protocol public repeat rethrows return self Self some static struct subscript super switch throw throws true try typealias var weak where while", Style::Code),
    lang("Scala", &["scala", "sbt"], &["//"], C, &["\"\"\""], "\"'", "abstract case catch class def do else enum extends extension false final finally for given if implicit import lazy match new null object override package private protected return sealed super then this throw trait true try type using val var while with yield", Style::Code),
    lang("Dart", &["dart"], &["//"], C, &["\"\"\"", "'''"], "\"'", "abstract as assert async await break case catch class const continue default do dynamic else enum extends extension false final finally for if implements import in is late library mixin new null on required return static super switch this throw true try typedef var void while with yield", Style::Code),
    lang("Haskell", &["hs"], &["--"], Some(("{-", "-}")), &[], "\"", "as case class data deriving do else forall hiding if import in infix infixl infixr instance let module newtype of qualified then type where", Style::Code),
    lang("OCaml", &["ml", "mli"], &[], Some(("(*", "*)")), &[], "\"", "and as begin class do done downto else end exception external false for fun function functor if in include let match method module mutable new object of open or rec sig struct then to true try type val virtual when while with", Style::Code),
    lang("Elixir", &["ex", "exs"], &["#"], None, &["\"\"\""], "\"'", "after alias and case catch cond def defimpl defmacro defmodule defp defprotocol defstruct do else end false fn for if import in nil not or quote raise receive require rescue true try unless unquote use when with", Style::Code),
    lang("Nim", &["nim"], &["#"], Some(("#[", "]#")), &["\"\"\""], "\"'", "and as block break case const continue converter defer discard div do elif else end enum except export false finally for from if import in include is iterator let macro method mod nil not object of or out proc ptr raise ref return template true try tuple type using var when while yield", Style::Code),
    lang("Julia", &["jl"], &["#"], Some(("#=", "=#")), &["\"\"\""], "\"", "abstract baremodule begin break catch const continue do else elseif end export false finally for function global if import in let local macro module mutable nothing quote return struct true try type using where while", Style::Code),
    lang("R", &["r"], &["#"], None, &[], "\"'", "break else for function if in next repeat return while TRUE FALSE NULL NA Inf NaN library require", Style::Code),
    lang("Nix", &["nix"], &["#"], C, &["''"], "\"", "assert else false if import in inherit let null or rec then true with", Style::Code),
    lang("Protobuf", &["proto"], &["//"], C, &[], "\"'", "syntax package import option message enum service rpc returns repeated optional required oneof map reserved extend stream true false string bytes bool int32 int64 uint32 uint64 double float", Style::Code),
    lang("GraphQL", &["graphql", "gql"], &["#"], None, &["\"\"\""], "\"", "directive enum extend fragment implements input interface mutation on query scalar schema subscription type union true false null", Style::Code),
    lang("Terraform", &["tf", "tfvars", "hcl"], &["#", "//"], C, &[], "\"", "data false for if in locals module null output provider resource terraform true variable", Style::Code),
    lang("Dockerfile", &["dockerfile", "containerfile"], &["#"], None, &[], "\"'", "FROM AS RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL", Style::Code),
    lang("Meson", &["meson.build", "meson_options.txt"], &["#"], None, &["'''"], "'", "and break continue elif else endforeach endif false foreach if in not or true", Style::Code),
    lang("PowerShell", &["ps1", "psm1"], &["#"], Some(("<#", "#>")), &[], "\"'", "begin break catch class continue do else elseif end exit filter finally for foreach function if in param process return switch throw trap try until using while", Style::Code),
    lang("Vim", &["vim", ".vimrc", "vimrc"], &["\""], None, &[], "'", "augroup autocmd call command echo else elseif endfor endfunction endif endwhile execute filetype finish for function if in let map nmap nnoremap inoremap vnoremap noremap return set setlocal source syntax try endtry unlet while", Style::Code),
    lang("LaTeX", &["tex", "sty", "cls", "bib"], &["%"], None, &[], "", "begin end documentclass usepackage section subsection subsubsection chapter paragraph label ref cite textbf textit emph item includegraphics caption input newcommand renewcommand title author date maketitle", Style::Code),
    lang("Lisp", &["lisp", "el", "scm", "clj", "cljs", "edn"], &[";"], None, &[], "\"", "and cond def defn defun defmacro defvar defparameter define do else fn if in-ns lambda let loop nil not ns or progn quote recur require setf setq t true false unless use when", Style::Code),
    lang("Assembly", &["s", "asm"], &["#", ";"], C, &[], "\"'", "mov add sub mul div push pop call ret jmp je jne jz jnz jg jl cmp test lea and or xor not nop syscall int section global extern", Style::Code),
    lang("Just", &["justfile"], &["#"], None, &[], "\"'", "alias else export if import mod set true false", Style::Code),
    lang("Hyprlang", &["hl"], &["#"], None, &[], "", "true false yes no", Style::Data),
    lang("Diff", &["diff", "patch"], &[], None, &[], "", "", Style::Diff),
    lang("Config", &["ini", "conf", "cfg", "desktop", "service", "timer", "socket", "rc"], &["#", ";"], None, &[], "\"", "true false yes no", Style::Data),
];

/// By file name or extension, then by a `#!` line.
pub fn detect(name: &str, first_line: &str) -> &'static Lang {
    let name = name.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let by = |k: &str| LANGS.iter().find(|l| l.ext.contains(&k)).filter(|_| !k.is_empty());
    by(&name)
        .or_else(|| by(ext))
        .or_else(|| {
            let run = first_line.strip_prefix("#!")?;
            let k = if run.contains("python") { "py" } else if run.contains("node") { "js" } else { "sh" };
            by(k)
        })
        .unwrap_or(&LANGS[0])
}

pub fn all() -> impl Iterator<Item = &'static Lang> {
    LANGS.iter()
}

/// By the name we show, or one an editor might use for it, like `py` or `python`.
pub fn named(name: &str) -> Option<&'static Lang> {
    let n = name.to_ascii_lowercase();
    LANGS.iter().find(|l| l.name.eq_ignore_ascii_case(&n) || l.ext.contains(&n.as_str()))
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Lang {
    /// What Ctrl+/ puts in front of a line.
    pub fn comment(&self) -> Option<&'static str> {
        self.line.first().copied()
    }

    pub fn prose(&self) -> bool {
        matches!(self.style, Style::Plain | Style::Markdown)
    }

    /// Code inside a string: what opens and closes it, given the quote and what's before that.
    fn inner(&self, quote: &str, before: Option<char>) -> Option<(&'static str, char)> {
        Some(match (self.name, quote) {
            ("JavaScript" | "TypeScript" | "QML", "`") => ("${", '}'),
            ("Shell", "\"") | ("Kotlin" | "Dart" | "Terraform", _) => ("${", '}'),
            ("Nix", "\"" | "''") | ("PHP", "\"") | ("Scala", _) => (if self.name == "PHP" { "{$" } else { "${" }, '}'),
            ("Ruby" | "Elixir", "\"" | "\"\"\"") => ("#{", '}'),
            ("Swift", _) => ("\\(", ')'),
            ("Python", _) if matches!(before, Some('f' | 'F')) => ("{", '}'),
            ("C#", _) if before == Some('$') => ("{", '}'),
            _ => return None,
        })
    }

    /// Where a string that starts before `from` ends, and the code in it.
    fn string(&self, line: &[char], from: usize, quote: &str, inner: Option<(&'static str, char)>) -> (Option<usize>, Vec<(usize, usize)>) {
        let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, c)| line.get(i + k) == Some(&c));
        let (mut i, mut parts) = (from, Vec::new());
        while i < line.len() {
            if at(i, quote) {
                return (Some(i + quote.chars().count()), parts);
            }
            if let Some((open, close)) = inner.filter(|(o, _)| at(i, o)) {
                // {{ is just a brace, in the languages that open with one
                if open == "{" && line.get(i + 1) == Some(&'{') {
                    i += 2;
                    continue;
                }
                let start = i + open.chars().count();
                let more = open.chars().last().unwrap_or('{');
                let (mut depth, mut e, mut quoted) = (1, start, None);
                while e < line.len() && depth > 0 {
                    let c = line[e];
                    match quoted {
                        Some(q) if c == q => quoted = None,
                        Some(_) => {}
                        None if matches!(c, '"' | '\'') && !(quote.contains(c) && self.name == "Python") => quoted = Some(c),
                        None if c == more => depth += 1,
                        None if c == close => depth -= 1,
                        None => {}
                    }
                    e += 1;
                }
                if depth == 0 {
                    parts.push((start, e - 1));
                    i = e;
                    continue;
                }
            }
            i += if line[i] == '\\' && quote != "''" { 2 } else { 1 };
        }
        (None, parts)
    }

    /// Colors for one line, a kind for each character, and what the next line starts in.
    pub fn scan(&self, line: &[char], mut state: State) -> (Vec<Kind>, State) {
        let mut out = vec![Kind::Text; line.len()];
        if self.style == Style::Plain {
            return (out, State::Normal);
        }
        if self.style == Style::Diff {
            let text: String = line.iter().take(4).collect();
            out.fill(match text.as_bytes() {
                [b'+', b'+', b'+', ..] | [b'-', b'-', b'-', ..] | [b'd', b'i', b'f', b'f'] => Kind::Heading,
                [b'+', ..] => Kind::Str,
                [b'-', ..] => Kind::Removed,
                [b'@', ..] => Kind::Call,
                _ => Kind::Text,
            });
            return (out, State::Normal);
        }
        if self.style == Style::Markdown {
            state = markdown(line, state, &mut out);
            return (out, state);
        }
        let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, c)| line.get(i + k) == Some(&c));
        let find = |from: usize, s: &str| (from..line.len()).find(|i| at(*i, s)).map(|i| i + s.chars().count());
        let mut i = 0;
        // code inside strings, colored once the strings are
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let first = line.iter().position(|c| !c.is_whitespace()).unwrap_or(0);
        if self.style == Style::Data && line.get(first) == Some(&'[') && state == State::Normal && self.name != "JSON" && self.name != "YAML" {
            let end = line.iter().position(|c| *c == '#').unwrap_or(line.len());
            out[first..end].fill(Kind::Heading);
            i = end;
        }
        while i < line.len() {
            let (end, kind) = match state {
                State::Comment => {
                    let end = find(i, self.block.map_or("", |b| b.1));
                    if end.is_some() {
                        state = State::Normal;
                    }
                    (end.unwrap_or(line.len()), Kind::Comment)
                }
                State::Block(b) => {
                    let quote = self.blocks[b as usize];
                    let before = i.checked_sub(quote.chars().count() + 1).map(|p| line[p]);
                    let (end, more) = self.string(line, i, quote, self.inner(quote, before));
                    parts.extend(more);
                    if end.is_some() {
                        state = State::Normal;
                    }
                    (end.unwrap_or(line.len()), Kind::Str)
                }
                _ => {
                    if let Some((open, _)) = self.block.filter(|b| at(i, b.0)) {
                        state = State::Comment;
                        (i + open.chars().count(), Kind::Comment)
                    } else if self.line.iter().any(|c| at(i, c)) && (*self.line[0] != *"#" || i == 0 || line[i - 1].is_whitespace()) {
                        (line.len(), Kind::Comment)
                    } else if let Some(b) = self.blocks.iter().position(|b| at(i, b)) {
                        state = State::Block(b as u8);
                        (i + self.blocks[b].chars().count(), Kind::Str)
                    } else if self.quotes.contains(line[i]) {
                        let quote = line[i].to_string();
                        let inner = self.inner(&quote, i.checked_sub(1).map(|p| line[p]));
                        let (end, more) = self.string(line, i + 1, &quote, inner);
                        parts.extend(more);
                        (end.unwrap_or(line.len()), Kind::Str)
                    } else if line[i].is_ascii_digit() {
                        let e = (i..line.len()).find(|e| !word(line[*e]) && line[*e] != '.').unwrap_or(line.len());
                        (e, Kind::Number)
                    } else if word(line[i]) {
                        let dash = self.style == Style::Data;
                        let e = (i..line.len()).find(|e| !(word(line[*e]) || dash && line[*e] == '-')).unwrap_or(line.len());
                        let w: String = line[i..e].iter().collect();
                        let kind = if self.words.split(' ').any(|k| k == w) {
                            Kind::Keyword
                        } else if self.style == Style::Code && line.get(e) == Some(&'(') {
                            Kind::Call
                        } else if self.style == Style::Code && line[i].is_uppercase() {
                            Kind::Type
                        } else {
                            Kind::Text
                        };
                        (e, kind)
                    } else {
                        (i + 1, if line[i].is_whitespace() { Kind::Text } else { Kind::Punct })
                    }
                }
            };
            out[i..end].fill(kind);
            i = end;
        }
        for (a, b) in parts {
            // each part is shorter than what it's in, so this ends
            out[a..b].copy_from_slice(&self.scan(&line[a..b], State::Normal).0);
        }
        if self.style == Style::Data {
            // the part before = or : names something
            let split = line.iter().zip(&out).position(|(c, k)| *k == Kind::Punct && (*c == '=' || *c == ':'));
            if let Some(s) = split {
                for k in &mut out[..s] {
                    if matches!(k, Kind::Text | Kind::Str | Kind::Number | Kind::Keyword) {
                        *k = Kind::Key;
                    }
                }
            }
        }
        (out, state)
    }
}

fn markdown(line: &[char], state: State, out: &mut [Kind]) -> State {
    let text: String = line.iter().collect();
    let fence = text.trim_start().starts_with("```") || text.trim_start().starts_with("~~~");
    if fence {
        out.fill(Kind::Number);
        return if state == State::Fence { State::Normal } else { State::Fence };
    }
    if state == State::Fence {
        out.fill(Kind::Code);
        return state;
    }
    let hashes = line.iter().take_while(|c| **c == '#').count();
    if (1..=6).contains(&hashes) && line.get(hashes).is_none_or(|c| *c == ' ') {
        out.fill(Kind::Heading);
        return state;
    }
    let first = line.iter().position(|c| !c.is_whitespace()).unwrap_or(0);
    if line.get(first) == Some(&'>') {
        out.fill(Kind::Comment);
        return state;
    }
    let mut i = first;
    if matches!(line.get(i), Some('-' | '*' | '+')) && line.get(i + 1) == Some(&' ') {
        out[i] = Kind::Keyword;
        i += 1;
    }
    while i < line.len() {
        let close = |open: usize, s: &[char]| (i + open..line.len()).find(|e| line[*e..].starts_with(s)).map(|e| e + s.len());
        let span = if line[i..].starts_with(&['*', '*']) {
            close(2, &['*', '*']).map(|e| (e, Kind::Strong))
        } else if line[i] == '`' {
            close(1, &['`']).map(|e| (e, Kind::Code))
        } else if line[i] == '[' {
            close(1, &[')']).filter(|e| line[i..*e].windows(2).any(|w| w == [']', '('])).map(|e| (e, Kind::Code))
        } else {
            None
        };
        if let Some((e, kind)) = span {
            out[i..e].fill(kind);
            i = e;
        } else {
            i += 1;
        }
    }
    state
}

/// The state each line starts in, worked out only as far as it's needed.
#[derive(Default)]
pub struct Cache {
    states: Vec<State>,
}

impl Cache {
    pub fn invalidate(&mut self, line: usize) {
        self.states.truncate(line + 1);
    }

    pub fn state(&mut self, lang: &Lang, text: &Rope, line: usize) -> State {
        if self.states.is_empty() {
            self.states.push(State::Normal);
        }
        while self.states.len() <= line {
            let n = self.states.len() - 1;
            let (_, next) = lang.scan(&chars(text, n), self.states[n]);
            self.states.push(next);
        }
        self.states[line]
    }
}

/// A line without its line break.
pub fn chars(text: &Rope, line: usize) -> Vec<char> {
    let mut v: Vec<char> = text.line(line).chars().collect();
    if v.last() == Some(&'\n') {
        v.pop();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(name: &str, line: &str) -> Vec<Kind> {
        detect(name, "").scan(&line.chars().collect::<Vec<_>>(), State::Normal).0
    }

    #[test]
    fn detects() {
        assert_eq!(detect("PKGBUILD", "").name, "Shell");
        assert_eq!(detect("CMakeLists.txt", "").name, "CMake");
        assert_eq!(detect("run", "#!/usr/bin/env python3").name, "Python");
        assert_eq!(detect("notes", "").name, "Plain text");
    }

    #[test]
    fn colors() {
        let k = scan("a.rs", "let x = \"a//b\"; // c");
        assert_eq!((k[0], k[9], k[13], k[16]), (Kind::Keyword, Kind::Str, Kind::Str, Kind::Comment));
        assert_eq!(scan("a.toml", "gap = 12")[0], Kind::Key);
        assert_eq!(scan("a.toml", "[layout]")[1], Kind::Heading);
        assert_eq!(scan("a.md", "a **b** c")[3], Kind::Strong);
        assert_eq!(scan("a.sh", "echo ${#x} \"\\")[5], Kind::Punct);
    }

    #[test]
    fn code_in_strings() {
        // each letter is a kind: s string, c call, n number, . the rest
        let show = |name: &str, line: &str| -> String {
            scan(name, line).iter().map(|k| match k { Kind::Str => 's', Kind::Call => 'c', Kind::Number => 'n', _ => '.' }).collect()
        };
        assert_eq!(show("a.js", "`a${f(1)}b`"), "ssssc.n.sss");
        assert_eq!(show("a.py", "f\"a{x['k']}{{b\""), ".sss..sss.sssss");
        assert_eq!(show("a.sh", "\"$(x) ${y:-\"z\"}\" 1"), "ssssssss...sssss.n");
        assert_eq!(show("a.js", "`${"), "sss", "an unfinished one is just text");
        assert_eq!(scan("a.diff", "-x")[0], Kind::Removed);
    }

    #[test]
    fn states_cross_lines() {
        let r = Rope::from_str("/* a\nb */ fn\n");
        let (l, mut c) = (detect("a.rs", ""), Cache::default());
        assert_eq!(c.state(l, &r, 1), State::Comment);
        assert_eq!(c.state(l, &r, 2), State::Normal);
    }
}
