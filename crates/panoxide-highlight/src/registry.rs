//! Finds syntax definitions: bundled ones, files in the syntax directory, and
//! files added with `--syntax-definition`. Everything is loaded on demand.

use crate::definition::{self, Context, Definition, Header, Rule, RuleKind, Target};
use crate::index::{ALIASES, LANGUAGES};
use crate::TokenType;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

include!(concat!(env!("OUT_DIR"), "/bundled.rs"));

enum Source {
    Bundled(&'static [u8]),
    File(PathBuf),
    Text(String),
}

struct Entry {
    file: String,
    source: Source,
    definition: OnceLock<Result<Definition, String>>,
}

impl Entry {
    fn new(file: &str, source: Source) -> &'static Entry {
        // Definitions live as long as the process, like the bundled ones.
        Box::leak(Box::new(Entry { file: file.to_owned(), source, definition: OnceLock::new() }))
    }

    fn text(&self) -> Result<String, String> {
        match &self.source {
            Source::Bundled(z) => {
                let mut s = String::new();
                flate2::read::DeflateDecoder::new(*z).read_to_string(&mut s).map_err(|e| e.to_string())?;
                Ok(s)
            }
            Source::File(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display())),
            Source::Text(s) => Ok(s.clone()),
        }
    }

    fn definition(&'static self) -> Result<&'static Definition, String> {
        self.definition
            .get_or_init(|| definition::parse(&self.text()?, &self.file, !matches!(self.source, Source::Text(_))))
            .as_ref()
            .map_err(|e| format!("Could not parse syntax definition {}: {e}", self.file))
    }
}

/// A language that can be named; its definition may not be installed.
struct Language {
    short: String,
    name: String,
    patterns: Vec<String>,
    hidden: bool,
}

impl From<Header> for Language {
    fn from(h: Header) -> Self {
        Language { short: h.short, name: h.name, patterns: h.extensions, hidden: h.hidden }
    }
}

struct Registry {
    /// Sorted by name.
    languages: Vec<Language>,
    /// By short name.
    entries: HashMap<String, &'static Entry>,
}

/// `None` until first used.
static REGISTRY: RwLock<Option<Registry>> = RwLock::new(None);
static DIRECTORY: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Directory with additional definition files: `PANOXIDE_SYNTAX_DIR`, or
/// `syntax` in the user data directory.
pub fn directory() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("PANOXIDE_SYNTAX_DIR").filter(|d| !d.is_empty()) {
        return Some(d.into());
    }
    if let Some(d) = DIRECTORY.read().ok().and_then(|d| d.clone()) {
        return Some(d);
    }
    let var = |n: &str| std::env::var_os(n).filter(|d| !d.is_empty()).map(PathBuf::from);
    let data = var("XDG_DATA_HOME").or_else(|| Some(var("HOME").or_else(|| var("USERPROFILE"))?.join(".local/share")));
    Some(data?.join("pandoc/syntax"))
}

pub fn set_directory(dir: &Path) {
    if let Ok(mut d) = DIRECTORY.write() {
        *d = Some(dir.to_owned());
    }
    if let Ok(mut r) = REGISTRY.write() {
        *r = None;
    }
}

impl Registry {
    fn load() -> Registry {
        let mut r = Registry {
            languages: LANGUAGES
                .iter()
                .map(|l| Language {
                    short: l.short.into(),
                    name: l.name.into(),
                    patterns: l.patterns.iter().map(|p| p.to_string()).collect(),
                    hidden: l.short == "alert",
                })
                .collect(),
            entries: BUNDLED
                .iter()
                .map(|(file, z)| (definition::short_name(file), Entry::new(file, Source::Bundled(z))))
                .collect(),
        };
        for f in directory().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
            let path = f.path();
            let Some(file) = path.file_name().and_then(|n| n.to_str()).filter(|n| n.ends_with(".xml")) else { continue };
            let short = definition::short_name(file);
            let entry = Entry::new(file, Source::File(path.clone()));
            if !r.languages.iter().any(|l| l.short == short) {
                let Some(h) = entry.text().ok().and_then(|t| definition::parse_header(&t, file).ok()) else { continue };
                r.insert(h.into());
            }
            r.entries.insert(short, entry);
        }
        r
    }

    fn insert(&mut self, l: Language) {
        self.languages.retain(|x| x.name != l.name && x.short != l.short);
        let at = self.languages.partition_point(|x| x.name < l.name);
        self.languages.insert(at, l);
    }

    fn by_name(&self, class: &str) -> Option<&Language> {
        self.languages.iter().find(|l| l.name.to_lowercase() == class)
    }

    fn by_pattern(&self, class: &str) -> Option<&Language> {
        let file = format!(".{class}");
        self.languages.iter().find(|l| {
            l.patterns.iter().any(|p| p.starts_with('*') && (glob(p, &file) || glob(p, class)))
        })
    }

    fn find(&self, class: &str) -> Option<&Language> {
        let lower = class.to_lowercase();
        let short = ALIASES.iter().find(|a| a.0 == class).map_or(lower.as_str(), |a| a.1);
        self.languages
            .iter()
            .find(|l| l.short == short)
            .or_else(|| self.by_name(&lower))
            .or_else(|| self.by_pattern(class))
    }
}

/// Runs `f` on the registry, loading it first if necessary.
fn with<T>(f: impl FnOnce(&Registry) -> T) -> T {
    let guard = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = guard.as_ref() {
        return f(r);
    }
    drop(guard);
    let mut guard = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Registry::load))
}

/// Matches `*` (any text) and `?` (one character).
fn glob(pattern: &str, s: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = s.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(p) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(p);
        }
        match rest.find(p) {
            Some(i) => rest = &rest[i + p.len()..],
            None => return false,
        }
    }
    true
}

/// Adds a definition file, replacing one for the same language.
pub fn add(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let entry = Entry::new(file, Source::Text(text));
    let header = entry.definition()?.header.clone();
    with(|_| ());
    let mut guard = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let r = guard.get_or_insert_with(Registry::load);
    r.entries.insert(header.short.clone(), entry);
    r.insert(header.into());
    Ok(())
}

/// The definition a rule names, by exact syntax name.
pub fn by_name(name: &str) -> Option<&'static Definition> {
    with(|r| r.languages.iter().find(|l| l.name == name).and_then(|l| r.entries.get(&l.short).copied()))?.definition().ok()
}

/// A language found by a code block class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub short: String,
    pub name: String,
}

/// Finds the language for a code block class: a short name, a syntax name or
/// a file extension.
pub fn find(class: &str) -> Option<Found> {
    with(|r| r.find(class).map(|l| Found { short: l.short.clone(), name: l.name.clone() }))
}

/// Finds a syntax the way pandoc maps classes to `language` attributes: by
/// syntax name, or by lowercase file extension.
pub fn syntax_name(class: &str) -> Option<String> {
    let class = class.to_lowercase();
    with(|r| r.by_name(&class).or_else(|| r.by_pattern(&class)).map(|l| l.name.clone()))
}

pub fn definition(language: &Found) -> Result<&'static Definition, Failure> {
    let entry = with(|r| r.entries.get(&language.short).copied());
    Ok(entry.ok_or_else(|| Failure::Missing(language.short.clone()))?.definition()?)
}

/// Why code cannot be highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The definition of this language (short name) is not installed.
    Missing(String),
    /// The definition is unusable; pandoc's description.
    Invalid(String),
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Failure::Invalid(e)
    }
}

/// Fails if the syntax called `name` is known but not installed.
pub fn check_installed(name: &str) -> Result<(), Failure> {
    let missing = |r: &Registry| {
        r.languages.iter().find(|l| l.name == name).map(|l| &l.short).filter(|s| !r.entries.contains_key(*s)).cloned()
    };
    with(missing).map_or(Ok(()), |short| Err(Failure::Missing(short)))
}

pub fn short_names() -> Vec<String> {
    let mut v: Vec<String> =
        with(|r| r.languages.iter().filter(|l| !l.hidden).map(|l| l.short.clone()).collect());
    v.sort();
    v
}

/// The definition and context index `t` refers to, seen from `from`.
pub fn resolve(from: &'static Definition, t: &'static Target) -> Result<(&'static Definition, usize), Failure> {
    t.resolved
        .get_or_init(|| {
            let def = match &t.language {
                None => Some(from),
                Some(l) => {
                    check_installed(l)?;
                    by_name(l)
                }
            };
            def.and_then(|d| Some((d, d.context(&t.context)?))).ok_or_else(|| {
                let lang = t.language.as_deref().unwrap_or(&from.header.name);
                Failure::Invalid(format!("Unknown syntax or context: ({lang:?},{:?})", t.context))
            })
        })
        .clone()
}

/// A rule as seen from a context, possibly by way of `IncludeRules`.
#[derive(Debug)]
pub struct FlatRule {
    /// The definition the rule was written in.
    pub def: &'static Definition,
    pub rule: &'static Rule,
    pub style: TokenType,
}

/// The rules of `ctx` with `IncludeRules` expanded.
pub fn flat_rules(def: &'static Definition, ctx: &'static Context) -> Result<&'static [FlatRule], Failure> {
    ctx.flat
        .get_or_init(|| {
            let mut out = Vec::with_capacity(ctx.rules.len());
            expand(def, ctx, &mut Vec::new(), &mut out)?;
            Ok(out)
        })
        .as_deref()
        .map_err(Clone::clone)
}

fn expand(
    def: &'static Definition,
    ctx: &'static Context,
    open: &mut Vec<*const Context>,
    out: &mut Vec<FlatRule>,
) -> Result<(), Failure> {
    let name = &def.header.name;
    if open.iter().any(|c| std::ptr::eq(*c, ctx)) {
        return Err(Failure::Invalid(format!("IncludeRules in {name} includes itself")));
    }
    open.push(ctx);
    for r in &ctx.rules {
        if let RuleKind::IncludeRules(t) = &r.kind {
            let (d, c) = resolve(def, t).map_err(|e| match e {
                Failure::Missing(_) => e,
                Failure::Invalid(_) => {
                    let lang = t.language.as_ref().unwrap_or(name);
                    Failure::Invalid(format!("IncludeRules in {name} requires undefined context {}##{lang}", t.context))
                }
            })?;
            let from = out.len();
            expand(d, &d.contexts[c], open, out)?;
            if r.include_attribute {
                // Plain text takes on the appearance of the including context.
                out[from..].iter_mut().filter(|r| r.style == TokenType::Normal).for_each(|r| r.style = ctx.style);
            }
        } else {
            out.push(FlatRule { def, rule: r, style: r.style });
        }
    }
    open.pop();
    Ok(())
}
