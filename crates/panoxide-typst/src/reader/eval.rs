//! Evaluation of typst markup and code to content.
//!
//! Ported from typst-hs 0.12 (modules `Typst.Evaluate`, `Typst.Show` and
//! `Typst.Bind`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::func::{build_element, build_matrix, func, Closure, Func, Kind};
use super::regex::Re;
use super::parse::{line_column, parse_typst, ParseError};
use super::syntax::*;
use super::value::*;
use super::{builtins, constructors, files, mathclass, methods};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// Evaluation nested deeper than this is refused.
const MAX_DEPTH: usize = 12_000;
/// Values printed for a loop that never ends would exhaust memory first.
const MAX_STEPS: u64 = 200_000_000;

// ---- scopes ----

/// Names of one scope: a chain of maps, newest first, each at least twice as
/// big as the one before, so that snapshots taken by closures stay cheap.
#[derive(Clone, Default)]
struct Names(Option<Rc<NameMap>>);

#[derive(Clone)]
struct NameMap {
    map: HashMap<Ident, Val>,
    older: Names,
}

impl Names {
    fn get(&self, k: &str) -> Option<&Val> {
        let mut cur = self;
        while let Some(m) = &cur.0 {
            if let Some(v) = m.map.get(k) {
                return Some(v);
            }
            cur = &m.older;
        }
        None
    }

    fn insert(&mut self, k: Ident, v: Val) {
        if let Some(m) = self.0.as_mut().and_then(Rc::get_mut) {
            m.map.insert(k, v);
            return;
        }
        let mut map = HashMap::from([(k, v)]);
        let mut older = std::mem::take(self);
        while let Some(o) = older.0.as_ref().filter(|o| o.map.len() <= 2 * map.len()) {
            let mut merged = o.map.clone();
            merged.extend(map);
            map = merged;
            older = o.older.clone();
        }
        self.0 = Some(Rc::new(NameMap { map, older }));
    }

    fn to_map(&self) -> Map {
        let mut out = match &self.0 {
            Some(m) => m.older.to_map(),
            None => return Map::new(),
        };
        if let Some(m) = &self.0 {
            out.extend(m.map.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        out
    }
}

/// Nested scopes, innermost first.
#[derive(Clone, Default)]
pub struct Scopes(Option<Rc<Frame>>);

#[derive(Clone)]
struct Frame {
    /// Assignments do not reach beyond a function's own scope.
    function: bool,
    names: Names,
    parent: Scopes,
}

impl Scopes {
    fn push(&mut self, function: bool) {
        let parent = std::mem::take(self);
        self.0 = Some(Rc::new(Frame { function, names: Names::default(), parent }));
    }

    fn pop(&mut self) {
        if let Some(f) = self.0.take() {
            *self = f.parent.clone();
        }
    }

    fn get(&self, k: &str) -> Option<&Val> {
        let mut cur = self;
        while let Some(f) = &cur.0 {
            if let Some(v) = f.names.get(k) {
                return Some(v);
            }
            cur = &f.parent;
        }
        None
    }

    fn insert(&mut self, k: Ident, v: Val) {
        match &mut self.0 {
            Some(f) => Rc::make_mut(f).names.insert(k, v),
            None => {
                self.push(false);
                self.insert(k, v);
            }
        }
    }

    fn update(&mut self, k: &Ident, v: Val) -> Res<()> {
        match &mut self.0 {
            None => fail(format!("{k} not defined")),
            Some(f) if f.names.get(k).is_some() => {
                Rc::make_mut(f).names.insert(k.clone(), v);
                Ok(())
            }
            Some(f) if f.function => fail(format!("{k} not defined in scope")),
            Some(f) => Rc::make_mut(f).parent.update(k, v),
        }
    }
}

// ---- state ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Flow {
    Normal,
    Break,
    Continue,
    /// Whether a value was given.
    Return(bool),
}

struct ShowRule {
    id: u32,
    selector: Selector,
    action: ShowAction,
}

enum ShowAction {
    Call(Rc<Func>),
    Replace(Cs),
    /// `set` rules inside show rules have no effect.
    Keep,
}

/// The part of the state that function calls restore.
#[derive(Clone)]
struct State {
    scopes: Scopes,
    counters: Rc<Vec<(Counter, i128)>>,
    math: bool,
    /// Newest last.
    rules: Rc<Vec<Rc<ShowRule>>>,
    next_rule: u32,
    styles: Rc<BTreeMap<Ident, Rc<Args>>>,
    flow: Flow,
}

impl State {
    fn new() -> State {
        let mut scopes = Scopes::default();
        scopes.push(false);
        State {
            scopes,
            counters: Rc::default(),
            math: false,
            rules: Rc::default(),
            next_rule: 1,
            styles: Rc::default(),
            flow: Flow::Normal,
        }
    }
}

/// The evaluator.
pub struct Env<'a> {
    core: &'a panoxide_core::Env,
    st: State,
    toks: Ms,
    next: usize,
    /// Position of the last code token.
    pos: Pos,
    /// Directory of the current file, relative to the package root.
    local_dir: String,
    package_root: String,
    /// `eval` may not read files.
    pub no_files: bool,
    pub inputs: Rc<Vec<(String, String)>>,
    standard: Rc<Map>,
    math_names: Rc<Map>,
    depth: usize,
    steps: u64,
}

/// Evaluates a document; `file` is its path, used to resolve other paths.
pub fn evaluate<'a>(
    core: &'a panoxide_core::Env,
    ms: Vec<Markup>,
    file: &str,
    inputs: Vec<(String, String)>,
) -> Res<(Env<'a>, Rc<Elt>)> {
    let mut env = Env {
        core,
        st: State::new(),
        toks: ms.into(),
        next: 0,
        pos: Pos { file: file.into(), line: 1, column: 1 },
        local_dir: files::parent_dir(file),
        package_root: ".".into(),
        no_files: false,
        standard: Rc::new(builtins::standard_module(&inputs)),
        math_names: Rc::new(builtins::math_scope()),
        inputs: Rc::new(inputs),
        depth: 0,
        steps: 0,
    };
    let contents = env.rest_of_input()?;
    let doc = env.element("document", Args::positional(vec![Val::content(contents)]))?;
    match doc.as_slice() {
        [Content::Elt(e)] => Ok((env, e.clone())),
        _ => fail("element returned something other than a singleton"),
    }
}

fn is_text(m: &Markup) -> bool {
    use Markup::*;
    matches!(m, Text(_) | Space | SoftBreak | Nbsp | Shy | EmDash | EnDash | Ellipsis | Quote(_))
}

fn is_break(m: &Markup) -> bool {
    matches!(m, Markup::SoftBreak | Markup::ParBreak)
}

fn push_text(m: &Markup, out: &mut String) {
    match m {
        Markup::Text(t) => out.push_str(t),
        Markup::Space => out.push(' '),
        Markup::SoftBreak => out.push('\n'),
        Markup::Nbsp => out.push('\u{a0}'),
        Markup::Shy => out.push('\u{ad}'),
        Markup::EmDash => out.push('\u{2014}'),
        Markup::EnDash => out.push('\u{2013}'),
        Markup::Ellipsis => out.push('\u{2026}'),
        Markup::Quote(c) => out.push(*c),
        _ => {}
    }
}

/// Text of a run of tokens with curly quotes.
fn smart_text(ms: &[Markup]) -> String {
    let space = |m: Option<&Markup>| matches!(m, Some(Markup::Space | Markup::SoftBreak));
    let mut out = String::new();
    let mut i = 0;
    while i < ms.len() {
        let next = ms.get(i + 1);
        match &ms[i] {
            Markup::Quote(q @ ('"' | '\'')) => {
                let opening = match next {
                    Some(Markup::Text(t)) => !matches!(&**t, ")" | "." | "," | ";" | ":" | "?" | "!" | "]"),
                    _ => false,
                };
                out.push(match (q, opening) {
                    ('"', true) => '\u{201c}',
                    ('"', false) => '\u{201d}',
                    (_, true) => '\u{2018}',
                    (_, false) => '\u{2019}',
                });
            }
            m => {
                push_text(m, &mut out);
                match next {
                    Some(Markup::Quote(q @ ('"' | '\''))) if space(Some(m)) => {
                        out.push(if *q == '"' { '\u{201c}' } else { '\u{2018}' });
                        i += 1;
                    }
                    Some(Markup::Quote('\''))
                        if matches!(m, Markup::Text(_)) && matches!(ms.get(i + 2), Some(Markup::Text(_))) =>
                    {
                        out.push('\u{2019}');
                        i += 1;
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }
    out
}

/// Closing delimiter for symbols that can be called in math.
fn matching_delimiter(open: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 19] = [
        ("(", ")"),
        ("[", "]"),
        ("{", "}"),
        ("⟨", "⟩"),
        ("⟪", "⟫"),
        ("⟦", "⟧"),
        ("⟮", "⟯"),
        ("⌈", "⌉"),
        ("⌊", "⌋"),
        ("⌜", "⌝"),
        ("⌞", "⌟"),
        ("|", "|"),
        ("‖", "‖"),
        ("⧘", "⧙"),
        ("⧚", "⧛"),
        ("⦃", "⦄"),
        ("⦅", "⦆"),
        ("〔", "〕"),
        ("❲", "❳"),
    ];
    PAIRS.iter().find(|(o, _)| *o == open).map(|(_, c)| *c)
}

fn wrap_in(open: Option<char>, close: Option<char>, cs: Cs) -> Cs {
    if open.is_none() && close.is_none() {
        return cs;
    }
    let mut out = Vec::with_capacity(cs.len() + 2);
    out.extend(open.map(|c| txt(c.encode_utf8(&mut [0; 4]))));
    out.extend(cs.iter().cloned());
    out.extend(close.map(|c| txt(c.encode_utf8(&mut [0; 4]))));
    if open.is_some() && close.is_some() {
        out = vec![elt("math.lr", [("body", Val::array(vec![Val::content(out)]))])];
    }
    Rc::new(out)
}

fn comma_separated(open: &str, args: &Args, close: &str, start: Vec<Content>) -> Val {
    let mut cs = start;
    cs.push(txt(open));
    for (i, v) in args.pos.iter().enumerate() {
        if i > 0 {
            cs.push(txt(","));
        }
        cs.extend(v.to_content().iter().cloned());
    }
    cs.push(txt(close));
    Val::content(cs)
}

impl<'a> Env<'a> {
    // ---- names ----

    pub fn lookup(&self, k: &str) -> Res<Val> {
        let found = self
            .st
            .scopes
            .get(k)
            .or_else(|| if self.st.math { self.math_names.get(k) } else { None })
            .or_else(|| self.standard.get(k));
        match found {
            Some(v) => Ok(v.clone()),
            None => fail(format!("{k} not found")),
        }
    }

    pub fn pos(&self) -> Pos {
        self.pos.clone()
    }

    pub fn counter(&self, k: &Counter) -> Option<i128> {
        self.st.counters.iter().find(|(c, _)| c.same(k)).map(|(_, n)| *n)
    }

    /// Updates a counter; `init` also creates it when missing.
    pub fn set_counter(&mut self, k: &Counter, n: i128, init: bool) {
        let cs = Rc::make_mut(&mut self.st.counters);
        match cs.iter_mut().find(|(c, _)| c.same(k)) {
            Some((_, v)) => *v = n,
            None if init => cs.push((k.clone(), n)),
            None => {}
        }
    }

    fn in_block<T>(&mut self, function: bool, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let styles = self.st.styles.clone();
        self.st.scopes.push(function);
        let r = f(self)?;
        self.st.scopes.pop();
        self.st.styles = styles;
        Ok(r)
    }

    /// Runs a function without access to the current state.
    pub fn call_pure(&mut self, f: &Rc<Func>, args: Vec<Val>) -> Res<Val> {
        let old = std::mem::replace(&mut self.st, State::new());
        let r = self.call(f, Args::positional(args));
        self.st = old;
        r
    }

    // ---- content ----

    fn rest_of_input(&mut self) -> Res<Vec<Content>> {
        let mut out = Vec::new();
        while self.next < self.toks.len() {
            let cs = self.next_content()?;
            for c in self.apply_show_rules(cs)?.iter() {
                match c {
                    Content::Txt(t) if t.is_empty() => {}
                    Content::Txt(_) => {
                        let body = Val::content(vec![c.clone()]);
                        out.extend(self.element("text", Args::positional(vec![body]))?.iter().cloned());
                    }
                    c => out.push(c.clone()),
                }
            }
        }
        Ok(out)
    }

    fn next_content(&mut self) -> Res<Cs> {
        let start = self.next;
        if !is_text(&self.toks[start]) {
            return self.next_element();
        }
        self.next += 1;
        let text = if self.st.math {
            let mut s = String::new();
            push_text(&self.toks[start], &mut s);
            s
        } else {
            while self.toks.get(self.next).is_some_and(is_text) {
                self.next += 1;
            }
            smart_text(&self.toks[start..self.next])
        };
        Ok(Rc::new(vec![Content::Txt(text.into())]))
    }

    /// Evaluates nested markup; show rules defined there stay local.
    fn inner(&mut self, ms: &Ms) -> Res<Cs> {
        let toks = std::mem::replace(&mut self.toks, ms.clone());
        let next = std::mem::replace(&mut self.next, 0);
        let pos = self.pos.clone();
        let rules = self.st.rules.clone();
        let out = self.rest_of_input()?;
        self.toks = toks;
        self.next = next;
        self.pos = pos;
        self.st.rules = rules;
        Ok(Rc::new(out))
    }

    fn inner_one(&mut self, m: &Rc<Markup>) -> Res<Val> {
        Ok(Val::Content(self.inner(&Rc::from([(**m).clone()]))?))
    }

    fn element(&mut self, name: &str, args: Args) -> Res<Cs> {
        match self.lookup(name)? {
            Val::Func(f) => Ok(self.call_styled(&f, args)?.to_content()),
            _ => fail(format!("{name} is not an element function")),
        }
    }

    /// Calls a function, adding the defaults given by set rules.
    fn call_styled(&mut self, f: &Rc<Func>, args: Args) -> Res<Val> {
        let style = f.name.as_ref().and_then(|n| self.st.styles.get(n));
        let args = match style {
            Some(s) => s.merge(&args),
            None => args,
        };
        self.call(f, args)
    }

    fn skip_breaks(&mut self) {
        while self.toks.get(self.next).is_some_and(is_break) {
            self.next += 1;
        }
    }

    /// Consecutive items of the same kind, starting with the given one.
    fn items(&mut self, first: Val, mut item: impl FnMut(&mut Self, &Markup) -> Option<Res<Val>>) -> Res<Vec<Val>> {
        let mut items = vec![first];
        while let Some(m) = self.toks.get(self.next).cloned() {
            self.next += 1;
            match item(self, &m) {
                Some(v) => items.push(v?),
                None => {
                    self.next -= 1;
                    break;
                }
            }
            self.skip_breaks();
        }
        Ok(items)
    }

    fn next_element(&mut self) -> Res<Cs> {
        let tok = self.toks[self.next].clone();
        self.next += 1;
        let content = |cs: Cs| Args::positional(vec![Val::Content(cs)]);
        let with = |mut a: Args, k: &str, v: Val| {
            a.named.insert(k.into(), v);
            a
        };
        match &tok {
            Markup::ParBreak => self.element("parbreak", Args::default()),
            Markup::HardBreak => self.element("linebreak", Args::default()),
            Markup::Comment => Ok(Rc::default()),
            Markup::Code(pos, e) => {
                self.pos = pos.clone();
                Ok(self.eval(e)?.to_content())
            }
            Markup::Emph(ms) => {
                let body = self.inner(ms)?;
                self.element("emph", content(body))
            }
            Markup::Strong(ms) => {
                let body = self.inner(ms)?;
                self.element("strong", content(body))
            }
            Markup::RawBlock(lang, t) => {
                let args = Args::positional(vec![Val::Str(t.clone())]);
                let args = with(args, "block", Val::Bool(true));
                let lang = if lang.is_empty() { Val::None } else { Val::Str(lang.clone()) };
                self.element("raw", with(args, "lang", lang))
            }
            Markup::RawInline(t) => {
                let args = Args::positional(vec![Val::Str(t.clone())]);
                self.element("raw", with(with(args, "lang", Val::None), "block", Val::Bool(false)))
            }
            Markup::Heading(level, ms) => {
                self.skip_breaks();
                let body = self.inner(ms)?;
                self.element("heading", with(content(body), "level", Val::Int(*level as i128)))
            }
            Markup::Equation(display, ms) => self.in_block(false, |env| {
                let old = std::mem::replace(&mut env.st.math, true);
                let body = env.inner(ms)?;
                let args = with(content(body), "block", Val::Bool(*display));
                let r = env.element("equation", with(args, "numbering", Val::None))?;
                env.st.math = old;
                Ok(r)
            }),
            Markup::MFrac(num, den) => {
                let strip = |m: &Rc<Markup>| match &**m {
                    Markup::MGroup(Some('('), Some(')'), ms) => Rc::new(Markup::MGroup(None, None, ms.clone())),
                    _ => m.clone(),
                };
                let num = self.inner_one(&strip(num))?;
                let den = self.inner_one(&strip(den))?;
                self.element("frac", Args::positional(vec![num, den]))
            }
            Markup::MAttach(bottom, top, base) => {
                let base = self.inner(&Rc::from([(**base).clone()]))?;
                let relation = match base.as_slice() {
                    [Content::Elt(e)] if &*e.name == "text" && e.fields.len() == 1 => match e.get("body") {
                        Some(Val::Content(cs)) => cs.as_slice().first().filter(|_| cs.len() == 1).cloned(),
                        _ => None,
                    },
                    [c] => Some(c.clone()),
                    _ => None,
                };
                let relation = matches!(relation, Some(Content::Txt(t)) if t.chars().all(mathclass::is_relation));
                let base = if relation {
                    Val::content(vec![elt("math.limits", [("body", Val::Content(base))])])
                } else {
                    Val::Content(base)
                };
                let mut attachment = |m: &Option<Rc<Markup>>| match m {
                    Some(m) => self.inner_one(m),
                    None => Ok(Val::None),
                };
                let bottom = attachment(bottom)?;
                let top = attachment(top)?;
                self.element("attach", with(with(Args::positional(vec![base]), "b", bottom), "t", top))
            }
            Markup::MGroup(open, close, ms) => Ok(wrap_in(*open, *close, self.inner(ms)?)),
            Markup::MAlignPoint => self.element("alignpoint", Args::default()),
            Markup::Ref(target, supplement) => {
                let supplement = self.eval(supplement)?;
                let args = Args::positional(vec![Val::Label(target.clone())]);
                self.element("ref", with(args, "supplement", supplement))
            }
            Markup::BulletListItem(ms) => {
                self.skip_breaks();
                let first = Val::Content(self.inner(ms)?);
                let items = self.items(first, |env, m| match m {
                    Markup::BulletListItem(ms) => Some(env.inner(ms).map(Val::Content)),
                    _ => None,
                })?;
                self.element("list", Args::positional(items))
            }
            Markup::EnumListItem(start, ms) => {
                self.skip_breaks();
                let first = Val::Content(self.inner(ms)?);
                let items = self.items(first, |env, m| match m {
                    Markup::EnumListItem(_, ms) => Some(env.inner(ms).map(Val::Content)),
                    _ => None,
                })?;
                let mut args = Args::positional(items);
                if let Some(n) = start {
                    args = with(args, "start", Val::Int(*n as i128));
                }
                self.element("enum", args)
            }
            Markup::DescListItem(term, desc) => {
                let item = |env: &mut Env, term: &Ms, desc: &Ms| -> Res<Val> {
                    let term = Val::Content(env.inner(term)?);
                    Ok(Val::array(vec![term, Val::Content(env.inner(desc)?)]))
                };
                let first = item(self, term, desc)?;
                self.skip_breaks();
                let items = self.items(first, |env, m| match m {
                    Markup::DescListItem(t, d) => Some(item(env, t, d)),
                    _ => None,
                })?;
                self.element("terms", Args::positional(items))
            }
            Markup::Url(u) => {
                let body = Val::content(vec![Content::Txt(u.clone())]);
                self.element("link", Args::positional(vec![Val::Str(u.clone()), body]))
            }
            _ => fail("unexpected token"),
        }
    }

    // ---- show rules ----

    fn apply_show_rules(&mut self, cs: Cs) -> Res<Cs> {
        if self.st.rules.is_empty() {
            return Ok(cs);
        }
        let rules = self.st.rules.clone();
        let mut out = Vec::with_capacity(cs.len());
        for c in cs.iter() {
            self.try_show_rules(&rules, rules.len(), c, &mut out)?;
        }
        Ok(Rc::new(out))
    }

    /// Applies the first `n` of the rules, newest first.
    fn try_show_rules(&mut self, rules: &[Rc<ShowRule>], n: usize, c: &Content, out: &mut Vec<Content>) -> Res<()> {
        if n == 0 {
            out.push(c.clone());
            return Ok(());
        }
        if let Content::Elt(e) = c {
            if &*e.name == "text" {
                if let Some(Val::Content(cs)) = e.get("body") {
                    let mut body = Vec::new();
                    for c in cs.iter() {
                        self.try_show_rules(rules, n, c, &mut body)?;
                    }
                    let mut e = (**e).clone();
                    e.fields.insert("body".into(), Val::content(body));
                    out.push(Content::Elt(Rc::new(e)));
                    return Ok(());
                }
            }
        }
        match self.apply_show_rule(&rules[n - 1], c)? {
            None => self.try_show_rules(rules, n - 1, c, out),
            Some(cs) => {
                for c in cs.iter() {
                    self.try_show_rules(rules, n - 1, c, out)?;
                }
                Ok(())
            }
        }
    }

    /// `None` when the rule does not apply.
    fn apply_show_rule(&mut self, rule: &Rc<ShowRule>, c: &Content) -> Res<Option<Cs>> {
        let regex = match (&rule.selector, c) {
            (Selector::Str(s), Content::Txt(t)) if t.contains(&**s) => Some((Re::literal(s)?, t)),
            _ => None,
        };
        let matches = match (&rule.selector, c) {
            (Selector::Str(_), Content::Txt(t)) => regex.map(|(r, _)| (r.find_all(t), t)),
            (Selector::Regex(r), Content::Txt(t)) => {
                Some((r.find_all(t), t)).filter(|(ms, _)| !ms.is_empty())
            }
            (Selector::Label(l), Content::Elt(e)) => {
                if !matches!(e.get("label"), Some(Val::Label(k)) if k == l) {
                    return Ok(None);
                }
                None
            }
            (Selector::Element(name, fields), Content::Elt(e)) => {
                if *name != e.name || !fields.iter().all(|(k, v)| e.fields.get(k) == Some(v)) {
                    return Ok(None);
                }
                None
            }
            _ => return Ok(None),
        };
        let old = self.st.rules.clone();
        self.st.rules = Rc::new(old.iter().filter(|r| r.id != rule.id).cloned().collect());
        let result = match (matches, c) {
            (Some((ms, t)), _) => {
                let mut out = Vec::new();
                let mut at = 0;
                for m in ms {
                    out.push(txt(&t[at..m.start]));
                    out.extend(self.show(&rule.action, txt(&t[m.start..m.end]))?.iter().cloned());
                    at = m.end;
                }
                out.push(txt(&t[at..]));
                Rc::new(out)
            }
            (None, Content::Elt(_)) => self.show(&rule.action, c.clone())?,
            _ => {
                self.st.rules = old;
                return Ok(None);
            }
        };
        self.st.rules = old;
        Ok(Some(result))
    }

    fn show(&mut self, action: &ShowAction, c: Content) -> Res<Cs> {
        match action {
            ShowAction::Call(f) => Ok(self.call(f, Args::positional(vec![Val::content(vec![c])]))?.to_content()),
            ShowAction::Replace(cs) => Ok(cs.clone()),
            ShowAction::Keep => Ok(Rc::new(vec![c])),
        }
    }

    // ---- functions ----

    pub fn call(&mut self, f: &Rc<Func>, args: Args) -> Res<Val> {
        match &f.kind {
            Kind::Element(spec) => Ok(build_element(spec, &args, &self.pos)),
            Kind::Matrix => Ok(build_matrix(&args, &self.pos)),
            Kind::Native(n) => n(self, &args),
            Kind::Closure(c) => self.call_closure(f, c, args),
            Kind::Method(v, name, e) => methods::call(self, v, name, e, &args),
            Kind::With(g, preset) => self.call(g, preset.merge(&args)),
            Kind::Concat => Ok(Val::content(args.pos.iter().flat_map(|v| v.to_content().to_vec()).collect())),
        }
    }

    fn call_closure(&mut self, f: &Rc<Func>, c: &Rc<Closure>, mut args: Args) -> Res<Val> {
        let old = self.st.clone();
        self.st.scopes = c.scopes.clone();
        if let Some(name) = &c.name {
            self.st.scopes.insert(name.clone(), Val::Func(f.clone()));
        }
        let sink = c.params.iter().position(|p| matches!(p, Param::Sink(_)));
        let (before, after) = c.params.split_at(sink.unwrap_or(c.params.len()));
        let mut used = 0;
        for p in before {
            let v = args.pos.get(used).cloned();
            used += usize::from(self.set_param(p, v, &mut args.named)?);
        }
        args.pos.drain(..used);
        if let [Param::Sink(name), after @ ..] = after {
            for p in after.iter().rev() {
                let v = args.pos.last().cloned();
                if self.set_param(p, v, &mut args.named)? {
                    args.pos.pop();
                }
            }
            if let Some(name) = name {
                self.st.scopes.insert(name.clone(), Val::Args(Rc::new(args)));
            }
        }
        let r = self.eval(&c.body)?;
        self.st = old;
        Ok(r)
    }

    /// Binds a parameter; returns whether the positional argument was used.
    fn set_param(&mut self, p: &Param, arg: Option<Val>, named: &mut Dict) -> Res<bool> {
        let missing = || fail("missing argument: expected parameter");
        match p {
            Param::Default(k, e) => {
                let v = match named.shift_remove(k) {
                    Some(v) => v,
                    None => self.eval(e)?,
                };
                self.st.scopes.insert(k.clone(), v);
                Ok(false)
            }
            Param::Normal(k) => {
                let Some(v) = arg else { return fail(format!("Expected parameter {k}")) };
                self.st.scopes.insert(k.clone(), v);
                Ok(true)
            }
            Param::Destructuring(parts) => {
                let Some(v) = arg else { return missing() };
                self.destructure(parts, v, false)?;
                Ok(true)
            }
            Param::Skip if arg.is_none() => missing(),
            Param::Skip => Ok(true),
            Param::Sink(_) => fail("a function can have only one argument sink"),
        }
    }

    fn arguments(&mut self, args: &[Arg]) -> Res<Args> {
        let mut out = Args::default();
        for a in args {
            match a {
                Arg::KeyVal(k, e) => {
                    let v = self.eval(e)?;
                    out.named.insert(k.clone(), v);
                }
                Arg::Normal(e) => {
                    let v = self.eval(e)?;
                    out.pos.push(v);
                }
                Arg::Array(rows) => {
                    for row in rows {
                        let mut cells = Vec::with_capacity(row.len());
                        for m in row {
                            cells.push(Val::Content(self.inner(&Rc::from([m.clone()]))?));
                        }
                        out.pos.push(Val::array(cells));
                    }
                }
                Arg::Spread(e) => match self.eval(e)? {
                    // Sic: spreading none drops the arguments before it.
                    Val::None => out = Args::default(),
                    Val::Args(a) => out = out.merge(&a),
                    Val::Dict(d) => out = out.merge(&Args { pos: Vec::new(), named: (*d).clone() }),
                    Val::Array(a) => out = out.merge(&Args::positional(a.to_vec())),
                    v => return fail(format!("spread requires an argument value, got {}", repr(&v))),
                },
                Arg::Block(ms) => {
                    let v = Val::Content(self.inner(ms)?);
                    out.pos.push(v);
                }
            }
        }
        Ok(out)
    }

    // ---- patterns ----

    /// `assign` updates existing variables instead of defining new ones.
    fn bind_expr(&mut self, e: &Expr, v: Val, assign: bool) -> Res<()> {
        if assign {
            return self.update(e, v);
        }
        match e {
            Expr::Underscore => Ok(()),
            Expr::Ident(k) => {
                self.st.scopes.insert(k.clone(), v);
                Ok(())
            }
            _ => fail("expected pattern, found expression"),
        }
    }

    fn bind_name(&mut self, k: &Ident, v: Val, assign: bool) -> Res<()> {
        if assign {
            return self.st.scopes.update(k, v);
        }
        self.st.scopes.insert(k.clone(), v);
        Ok(())
    }

    fn bind(&mut self, b: &Bind, v: Val, assign: bool) -> Res<()> {
        match b {
            Bind::Basic(None) => Ok(()),
            Bind::Basic(Some(k)) => self.bind_name(k, v, assign),
            Bind::Expr(e) => self.bind_expr(e, v, assign),
            Bind::Destructuring(parts) => self.destructure(parts, v, assign),
        }
    }

    fn destructure(&mut self, parts: &[BindPart], v: Val, assign: bool) -> Res<()> {
        let is_sink = |p: &BindPart| matches!(p, BindPart::Sink(_) | BindPart::ExprSink(_));
        if parts.iter().filter(|p| is_sink(p)).count() > 1 {
            return fail("Bind cannot contain multiple sinks");
        }
        let at = parts.iter().position(is_sink);
        let (fronts, rest) = parts.split_at(at.unwrap_or(parts.len()));
        let (sink, backs) = match rest {
            [s, backs @ ..] => (Some(s), backs),
            [] => (None, rest),
        };
        let left = match v {
            Val::Dict(d) => {
                let mut d = (*d).clone();
                for p in fronts.iter().chain(backs) {
                    let (key, bind) = match p {
                        BindPart::Simple(b @ Bind::Basic(Some(k))) => (k, b),
                        BindPart::WithKey(k, b) => (k, b),
                        _ => return fail("cannot destructure unnamed pattern from dictionary"),
                    };
                    match d.shift_remove(key) {
                        Some(v) => self.bind(bind, v, assign)?,
                        None => return fail(format!("Destructuring key not found in dictionary: {key}")),
                    }
                }
                Val::Dict(Rc::new(d))
            }
            Val::Array(a) => {
                let enough = fronts.len() + backs.len() <= a.len();
                if !enough {
                    return fail("Array does not contain enough elements to destructure");
                }
                let split = a.len() - backs.len();
                for (p, v) in fronts.iter().zip(a.iter()).chain(backs.iter().zip(&a[split..]).rev()) {
                    match p {
                        BindPart::Simple(b) => self.bind(b, v.clone(), assign)?,
                        _ => return fail("Cannot destructure array with key"),
                    }
                }
                Val::array(a[fronts.len()..split].to_vec())
            }
            _ => return fail("Only Array or Dictionary values can be destructured"),
        };
        match sink {
            Some(BindPart::Sink(Some(k))) => self.bind_name(k, left, assign),
            Some(BindPart::ExprSink(e)) => self.bind_expr(e, left, assign),
            _ => Ok(()),
        }
    }

    /// Assigns to a variable, an array element or a dictionary entry.
    pub fn update(&mut self, target: &Expr, v: Val) -> Res<()> {
        match target {
            Expr::Ident(k) => self.st.scopes.update(k, v),
            Expr::FieldAccess(field, e) => self.update_entry(true, e, Val::Str(field.clone()), v),
            Expr::FuncCall(f, args) => match (&**f, &**args) {
                (Expr::FieldAccess(m, e), []) if &**m == "first" => self.update_entry(false, e, Val::Int(0), v),
                (Expr::FieldAccess(m, e), []) if &**m == "last" => self.update_entry(false, e, Val::Int(-1), v),
                (Expr::FieldAccess(m, e), [Arg::Normal(i)]) if &**m == "at" => {
                    let i = self.eval(i)?;
                    self.update_entry(false, e, i, v)
                }
                _ => fail("Cannot update expression"),
            },
            _ => fail("Cannot update expression"),
        }
    }

    fn update_entry(&mut self, allow_new: bool, e: &Rc<Expr>, index: Val, v: Val) -> Res<()> {
        match (self.eval(e)?, index) {
            (Val::Array(mut a), Val::Int(i)) => {
                let i = if i < 0 { i + a.len() as i128 } else { i };
                match usize::try_from(i).ok().filter(|i| *i < a.len()) {
                    Some(i) => Rc::make_mut(&mut a)[i] = v,
                    None => return fail(format!("Vector does not contain index {i}")),
                }
                self.update(e, Val::Array(a))
            }
            (Val::Dict(mut d), Val::Str(k)) => {
                if !allow_new && !d.contains_key(&*k) {
                    return fail(format!("Dictionary does not contain key {k}"));
                }
                Rc::make_mut(&mut d).insert(k, v);
                self.update(e, Val::Dict(d))
            }
            _ => fail("Cannot update expression"),
        }
    }

    // ---- expressions ----

    pub fn eval(&mut self, e: &Expr) -> Res<Val> {
        self.steps += 1;
        if self.depth >= MAX_DEPTH || self.steps >= MAX_STEPS {
            return Err(Fault::Unsupported("typst program needs too many resources".into()));
        }
        self.depth += 1;
        let v = self.eval_inner(e);
        self.depth -= 1;
        match v? {
            Val::Content(cs) => Ok(Val::Content(self.apply_show_rules(cs)?)),
            v => Ok(v),
        }
    }

    fn eval_inner(&mut self, e: &Expr) -> Res<Val> {
        match e {
            Expr::Literal(l) => literal(l),
            Expr::Ident(k) => self.lookup(k),
            Expr::Content(ms) => Ok(Val::Content(self.inner(ms)?)),
            Expr::CodeBlock(es) => self.in_block(false, |env| env.code_block(es)),
            Expr::Binary(op, a, b) => self.binary(*op, a, b),
            Expr::FieldAccess(field, e) => {
                let v = self.eval(e)?;
                field_access(&v, field, e)
            }
            Expr::FuncCall(f, args) => self.func_call(f, args),
            Expr::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items.iter() {
                    match i {
                        Spreadable::Reg(e) => out.push(self.eval(e)?),
                        Spreadable::Spr(e) => match self.eval(e)? {
                            Val::Array(a) => out.extend(a.iter().cloned()),
                            Val::None => {}
                            v => return fail(format!("Could not spread {} into array", v.ty().name())),
                        },
                    }
                }
                Ok(Val::array(out))
            }
            Expr::Dict(items) => {
                let mut out = Dict::new();
                for i in items.iter() {
                    match i {
                        Spreadable::Reg((k, e)) => {
                            let k = match k {
                                Expr::Ident(k) => k.clone(),
                                k => match self.eval(k)? {
                                    Val::Str(s) => s,
                                    _ => return fail("dictionary key is not a string"),
                                },
                            };
                            let v = self.eval(e)?;
                            out.insert(k, v);
                        }
                        // Sic: spread entries come first and win.
                        Spreadable::Spr(e) => match self.eval(e)? {
                            Val::Dict(d) => {
                                let mut merged = (*d).clone();
                                for (k, v) in out {
                                    merged.entry(k).or_insert(v);
                                }
                                out = merged;
                            }
                            v => return fail(format!("Could not spread {} into dictionary", v.ty().name())),
                        },
                    }
                }
                Ok(Val::Dict(Rc::new(out)))
            }
            Expr::Not(e) => match self.eval(e)? {
                Val::Bool(b) => Ok(Val::Bool(!b)),
                v => fail(format!("Cannot apply 'not' to {}", repr(&v))),
            },
            Expr::Negated(e) => {
                let v = self.eval(e)?;
                match negate(&v) {
                    Some(v) => Ok(v),
                    None => fail(format!("Can't negate {}", repr(&v))),
                }
            }
            Expr::Let(b, e) => {
                let v = self.eval(e)?;
                self.bind(b, v, false)?;
                Ok(Val::None)
            }
            Expr::LetFunc(name, params, body) => {
                let f = self.closure(Some(name), params, body);
                self.st.scopes.insert(name.clone(), f);
                Ok(Val::None)
            }
            Expr::FuncExpr(params, body) => Ok(self.closure(None, params, body)),
            Expr::Set(target, args) => {
                let target = self.eval(target)?;
                let args = self.arguments(args)?;
                let name = match &target {
                    Val::Func(f) => f.name.clone(),
                    _ => None,
                };
                let Some(name) = name else { return fail("Set expects an element name") };
                let styles = Rc::make_mut(&mut self.st.styles);
                let merged = match styles.get(&name) {
                    Some(old) => old.merge(&args),
                    None => args,
                };
                styles.insert(name, Rc::new(merged));
                Ok(Val::None)
            }
            Expr::Show(selector, e) => self.show_rule(selector.as_deref(), e),
            Expr::Binding(_) => fail("Encountered binding out of proper context"),
            Expr::Assign(target, e) => {
                let v = self.eval(e)?;
                match &**target {
                    Expr::Binding(b) => self.bind(b, v, true)?,
                    t @ (Expr::Array(_) | Expr::Dict(_)) => {
                        let b = expr_to_bind(t)?;
                        self.bind(&b, v, true)?;
                    }
                    t => self.update(t, v)?,
                }
                Ok(Val::None)
            }
            Expr::If(clauses) => {
                for (cond, e) in clauses.iter() {
                    match self.eval(cond)? {
                        Val::Bool(true) => return self.eval(e),
                        Val::Bool(false) => {}
                        _ => return fail("If requires a boolean condition"),
                    }
                }
                Ok(Val::None)
            }
            Expr::While(cond, body) => {
                let mut out = Val::None;
                loop {
                    match self.eval(cond)? {
                        Val::Bool(true) => {
                            out = join(out, self.eval(body)?);
                            if matches!(self.st.flow, Flow::Break | Flow::Return(_)) {
                                break;
                            }
                        }
                        Val::Bool(false) => break,
                        _ => return fail("While loop requires a boolean condition"),
                    }
                }
                self.end_loop();
                Ok(out)
            }
            Expr::For(b, source, body) => {
                let items: Vec<Val> = match self.eval(source)? {
                    Val::Str(s) => s.chars().map(|c| Val::from(&*c.encode_utf8(&mut [0; 4]))).collect(),
                    Val::Array(a) => a.to_vec(),
                    Val::Dict(d) => {
                        d.iter().map(|(k, v)| Val::array(vec![Val::Str(k.clone()), v.clone()])).collect()
                    }
                    _ => return fail("For expression requires an Array or Dictionary"),
                };
                let mut out = Val::None;
                for v in items {
                    self.bind(b, v, false)?;
                    out = join(out, self.eval(body)?);
                    if matches!(self.st.flow, Flow::Break | Flow::Return(_)) {
                        break;
                    }
                }
                self.end_loop();
                Ok(out)
            }
            Expr::Context(e) => self.eval(e),
            Expr::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Val::None,
                };
                self.st.flow = Flow::Return(e.is_some());
                Ok(v)
            }
            Expr::Continue => {
                self.st.flow = Flow::Continue;
                Ok(Val::None)
            }
            Expr::Break => {
                self.st.flow = Flow::Break;
                Ok(Val::None)
            }
            Expr::Label(l) => Ok(Val::Label(l.clone())),
            Expr::Import(source, imports) => {
                let (name, map) = match self.eval(source)? {
                    Val::Str(p) => {
                        let m = self.load_module(&p)?;
                        (m.name, m.names)
                    }
                    Val::Module(name, m) => (name, m),
                    Val::Func(f) => (f.name.clone().unwrap_or_else(|| "anonymous".into()), f.scope.clone()),
                    _ => return fail("Import requires a path or module or function"),
                };
                match &**imports {
                    Imports::All => {
                        for (k, v) in map.iter() {
                            self.st.scopes.insert(k.clone(), v.clone());
                        }
                    }
                    Imports::Some(names) => {
                        for (k, alias) in names {
                            let Some(v) = map.get(k) else {
                                return fail(format!("{k} not defined in module"));
                            };
                            self.st.scopes.insert(alias.as_ref().unwrap_or(k).clone(), v.clone());
                        }
                    }
                    Imports::None(alias) => {
                        let name = alias.clone().unwrap_or(name);
                        self.st.scopes.insert(name.clone(), Val::Module(name, map));
                    }
                }
                Ok(Val::None)
            }
            Expr::Include(e) => match self.eval(e)? {
                Val::Str(p) => Ok(Val::Content(self.load_module(&p)?.content)),
                _ => fail("Include requires a path"),
            },
            Expr::Underscore => fail("expected expression, found underscore"),
        }
    }

    fn end_loop(&mut self) {
        if matches!(self.st.flow, Flow::Break | Flow::Continue) {
            self.st.flow = Flow::Normal;
        }
    }

    fn closure(&self, name: Option<&Ident>, params: &Rc<[Param]>, body: &Rc<Expr>) -> Val {
        func(Kind::Closure(Rc::new(Closure {
            name: name.cloned(),
            params: params.clone(),
            body: body.clone(),
            scopes: self.st.scopes.clone(),
        })))
    }

    fn code_block(&mut self, es: &[Expr]) -> Res<Val> {
        let mut out = Val::None;
        for e in es {
            self.st.flow = Flow::Normal;
            let v = self.eval(e)?;
            match self.st.flow {
                Flow::Return(true) => return Ok(v),
                Flow::Normal => out = join(out, v),
                _ => return Ok(join(out, v)),
            }
        }
        Ok(out)
    }

    fn show_rule(&mut self, selector: Option<&Expr>, e: &Rc<Expr>) -> Res<Val> {
        let rendered = self.in_block(true, |env| env.eval(e))?;
        let Some(selector) = selector else {
            let rest = Val::content(self.rest_of_input()?);
            return match rendered {
                Val::Func(f) => Ok(Val::Content(self.call(&f, Args::positional(vec![rest]))?.to_content())),
                v => Ok(Val::Content(v.to_content())),
            };
        };
        let selector = match self.eval(selector)? {
            Val::Selector(s) => (*s).clone(),
            Val::Func(f) if f.name.is_some() => {
                Selector::Element(f.name.clone().unwrap_or_else(|| "".into()), Vec::new())
            }
            Val::Str(s) => Selector::Str(s),
            Val::Regex(r) => Selector::Regex(r),
            Val::Label(l) => Selector::Label(l),
            Val::Symbol(s) => Selector::Str(s.default.clone()),
            v => return fail(format!("could not convert {} to selector", repr(&v))),
        };
        let action = match rendered {
            Val::Func(f) => ShowAction::Call(f),
            _ if matches!(**e, Expr::Set(..)) => ShowAction::Keep,
            v => ShowAction::Replace(v.to_content()),
        };
        let rule = Rc::new(ShowRule { id: self.st.next_rule, selector, action });
        self.st.next_rule += 1;
        Rc::make_mut(&mut self.st.rules).push(rule);
        Ok(Val::None)
    }

    fn func_call(&mut self, f: &Expr, args: &[Arg]) -> Res<Val> {
        self.st.flow = Flow::Normal;
        let math = |env: &Env| env.st.math;
        match self.eval(f)? {
            Val::Func(f) => {
                let args = self.arguments(args)?;
                self.call_styled(&f, args)
            }
            Val::Type(t) => match constructors::constructor(t) {
                Some(Val::Func(f)) => {
                    let args = self.arguments(args)?;
                    self.call(&f, args)
                }
                _ => fail(format!("No constructor defined for type {}", t.name())),
            },
            v @ Val::Symbol(_) if math(self) => {
                let Val::Symbol(s) = &v else { return fail("not a symbol") };
                let (name, closer) = match matching_delimiter(&s.default) {
                    _ if s.accent => ("accent", ""),
                    Some(c) => ("lr", c),
                    None => return self.juxtapose(&v, args),
                };
                let Val::Func(f) = self.lookup(name)? else { return fail(format!("{name} not defined")) };
                let mut args = self.arguments(args)?;
                if s.accent {
                    args.pos.push(v);
                } else {
                    args = Args::positional(vec![comma_separated(&s.default, &args, closer, Vec::new())]);
                }
                self.call(&f, args)
            }
            v if math(self) => self.juxtapose(&v, args),
            _ => fail("Attempt to call a non-function"),
        }
    }

    /// Something that is not a function followed by parenthesized arguments.
    fn juxtapose(&mut self, v: &Val, args: &[Arg]) -> Res<Val> {
        let args = self.arguments(args)?;
        Ok(comma_separated("(", &args, ")", v.to_content().to_vec()))
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr) -> Res<Val> {
        let x = self.eval(a)?;
        if let BinOp::And | BinOp::Or = op {
            let stop = op == BinOp::Or;
            return match x {
                Val::Bool(b) if b == stop => Ok(Val::Bool(stop)),
                Val::Bool(_) => match self.eval(b)? {
                    Val::Bool(b) => Ok(Val::Bool(b)),
                    v => fail(format!("Cannot apply boolean operator to {}", repr(&v))),
                },
                v => fail(format!("Cannot apply boolean operator to {}", repr(&v))),
            };
        }
        let y = self.eval(b)?;
        let ordering = || match compare(&x, &y) {
            Some(o) => Ok(o),
            None => fail(format!("Can't compare {} and {}", repr(&x), repr(&y))),
        };
        let arithmetic = |sign: &str, r: Option<Val>| match r {
            Some(v) => Ok(v),
            None if matches!((&x, &y), (Val::Int(_), Val::Int(b)) if sign != "/" || *b != 0) => overflow(),
            None => fail(format!("Can't {sign} {} and {}", repr(&x), repr(&y))),
        };
        Ok(match op {
            BinOp::Equals => Val::Bool(compare(&x, &y).is_some_and(|o| o.is_eq())),
            BinOp::NotEquals => Val::Bool(!compare(&x, &y).is_some_and(|o| o.is_eq())),
            BinOp::LessThan => Val::Bool(ordering()?.is_lt()),
            BinOp::LessThanOrEqual => Val::Bool(ordering()?.is_le()),
            BinOp::GreaterThan => Val::Bool(ordering()?.is_gt()),
            BinOp::GreaterThanOrEqual => Val::Bool(ordering()?.is_ge()),
            BinOp::In => Val::Bool(contains(&x, &y)?),
            BinOp::NotIn => Val::Bool(!contains(&x, &y)?),
            BinOp::Plus => match (&x, &y) {
                (Val::Alignment(a, b), Val::Alignment(c, d)) => Val::Alignment(a.or(*c), b.or(*d)),
                (Val::Args(a), Val::Args(b)) => Val::Args(Rc::new(a.merge(b))),
                _ => return arithmetic("+", plus(&x, &y)),
            },
            BinOp::Minus => return arithmetic("-", minus(&x, &y)),
            BinOp::Times => return arithmetic("*", times(&x, &y)),
            BinOp::Divided => return arithmetic("/", divide(&x, &y)),
            BinOp::And | BinOp::Or => return fail("unreachable operator"),
        })
    }

    // ---- modules ----

    /// Path of a file named in the current document.
    pub fn resolve(&self, path: &str) -> String {
        match path.strip_prefix('/') {
            Some(p) => files::join(&self.package_root, p),
            None => files::normalise(&files::join(&files::join(&self.package_root, &self.local_dir), path)),
        }
    }

    pub fn read_file(&self, path: &str) -> Res<Vec<u8>> {
        if self.no_files {
            return fail("eval cannot access files");
        }
        files::read(self.core, path)
    }

    /// Evaluates code given as a string, isolated from the document.
    pub fn eval_string(&mut self, code: &str) -> Res<Val> {
        let src = format!("#{{\n{code}\n}}");
        let ms = parse(&src, "eval")?;
        let [Markup::Code(_, e)] = ms.as_slice() else { return fail("eval: got something other than code") };
        let mut env = self.child("eval", String::new(), ".".into(), Vec::new());
        env.no_files = true;
        let r = env.eval(e);
        self.steps = env.steps;
        r
    }

    fn child(&self, file: &str, local_dir: String, package_root: String, ms: Vec<Markup>) -> Env<'a> {
        Env {
            core: self.core,
            st: State::new(),
            toks: ms.into(),
            next: 0,
            pos: Pos { file: file.into(), line: 1, column: 1 },
            local_dir,
            package_root,
            no_files: self.no_files,
            inputs: self.inputs.clone(),
            standard: self.standard.clone(),
            math_names: self.math_names.clone(),
            depth: self.depth + 1,
            steps: self.steps,
        }
    }

    fn load_module(&mut self, name: &str) -> Res<Module> {
        if self.depth >= MAX_DEPTH {
            return Err(Fault::Unsupported("typst imports nested too deeply".into()));
        }
        let (path, full, id, package_root) = if name.starts_with('@') {
            let entry = files::package_entry_point(self.core, name)?;
            let root = files::package_root(self.core, &entry)?;
            let id = files::base_name(name);
            let id = id.split(':').next().unwrap_or("").to_string();
            let file = files::file_name(&entry);
            (file, entry, id, Some(root))
        } else {
            (name.to_string(), self.resolve(name), files::base_name(name), None)
        };
        let bytes = self.read_file(&full)?;
        let Ok(src) = String::from_utf8(bytes) else { return fail(format!("{full}: invalid UTF-8")) };
        let (root, dir) = match package_root {
            Some(r) => (r, files::parent_dir(&path)),
            None => (self.package_root.clone(), files::join(&self.local_dir, &files::parent_dir(&path))),
        };
        // Packages report positions relative to the importing document.
        let shown = if name.starts_with('@') { self.resolve(&path) } else { full };
        let ms = parse(&src, &shown)?;
        let mut env = self.child(&path, dir, root, ms);
        env.st.scopes.push(false);
        let content = env.rest_of_input()?;
        self.steps = env.steps;
        let names = env.st.scopes.0.as_ref().map(|f| f.names.to_map()).unwrap_or_default();
        Ok(Module { content: Rc::new(content), name: id.into(), names: Rc::new(names) })
    }
}

struct Module {
    content: Cs,
    name: Ident,
    names: Rc<Map>,
}

/// Parses a file, turning syntax errors into evaluation failures.
pub fn parse(src: &str, file: &str) -> Res<Vec<Markup>> {
    match parse_typst(src, file) {
        Ok(ms) => Ok(ms),
        Err(ParseError::Unsupported(m)) => Err(Fault::Unsupported(m)),
        Err(ParseError::At(offset)) => {
            let (line, col) = line_column(src, offset);
            fail(format!("\"{file}\" (line {line}, column {col}): syntax error"))
        }
    }
}

fn literal(l: &Literal) -> Res<Val> {
    let length = |x, u| Val::length(Length::Exact(x, u));
    Ok(match l {
        Literal::String(s) => Val::Str(s.clone()),
        Literal::Boolean(b) => Val::Bool(*b),
        Literal::Float(x) => Val::Float(*x),
        Literal::Int(i) => Val::Int(*i),
        Literal::None => Val::None,
        Literal::Auto => Val::Auto,
        Literal::Numeric(x, unit) => match unit {
            Unit::Fr => Val::Fraction(*x),
            Unit::Percent => Val::ratio(rational(*x)? / rational(100.0)?),
            Unit::Deg => Val::Angle(*x),
            Unit::Rad => Val::Angle(x * (180.0 / std::f64::consts::PI)),
            Unit::Pt => length(*x, LUnit::Pt),
            Unit::Em => length(*x, LUnit::Em),
            Unit::Mm => length(*x, LUnit::Mm),
            Unit::Cm => length(*x, LUnit::Cm),
            Unit::In => length(*x, LUnit::In),
        },
    })
}

fn contains(x: &Val, y: &Val) -> Res<bool> {
    let in_text = |t: &str| match x {
        Val::Str(s) => Ok(t.contains(&**s)),
        Val::Regex(r) => Ok(r.is_match(t)),
        _ => fail(format!("Can't apply 'in' to {} and string", repr(x))),
    };
    match y {
        Val::Str(t) => in_text(t),
        Val::Type(t) => in_text(t.name()),
        Val::Array(a) => Ok(a.contains(x)),
        Val::Dict(d) => Ok(matches!(x, Val::Str(k) if d.contains_key(&**k))),
        Val::Module(_, m) => Ok(matches!(x, Val::Str(k) if m.contains_key(&**k))),
        _ => fail(format!("Can't apply 'in' to {}", repr(y))),
    }
}

fn field_access(v: &Val, field: &Ident, e: &Rc<Expr>) -> Res<Val> {
    if let Some(m) = methods::get(v, field, e) {
        return Ok(m);
    }
    let from_map = |m: &Map, what: &str| match m.get(field) {
        Some(v) => Ok(v.clone()),
        None => fail(format!("{what} does not contain {field}")),
    };
    match v {
        Val::Symbol(s) => {
            let variants: Vec<_> = s.variants.iter().filter(|(names, _)| names.contains(field)).cloned().collect();
            let variants = sort_by(&variants, &|a, b| a.0.len().cmp(&b.0.len()));
            match variants.first() {
                Some((_, t)) => {
                    let default = t.clone();
                    Ok(Val::Symbol(Rc::new(Symbol { default, accent: s.accent, variants })))
                }
                None => fail(format!("Symbol does not have variant {field}")),
            }
        }
        Val::Module(_, m) => from_map(m, "Module"),
        Val::Func(f) => from_map(&f.scope, "Function scope"),
        Val::Type(t) => match constructors::constructor(*t) {
            Some(Val::Func(f)) => from_map(&f.scope, "Type"),
            _ => fail(format!("Type {} does not contain {field}", t.name())),
        },
        Val::Dict(_) => fail(format!("{field} not found")),
        Val::Content(cs) => match cs.as_slice() {
            [Content::Elt(e)] => match builtins::element_default(&e.name, field) {
                Some(v) => Ok(v),
                None => fail(format!("Content does not have a method {field}")),
            },
            _ => fail(format!("Content does not have a method {field}")),
        },
        _ => fail("FieldAccess requires a dictionary"),
    }
}

/// Reinterprets an array or dictionary expression as a pattern.
fn expr_to_bind(e: &Expr) -> Res<Bind> {
    fn sink<T>(s: &Spreadable<T>) -> Option<BindPart> {
        match s {
            Spreadable::Spr(Expr::Ident(k)) => Some(BindPart::Sink(Some(k.clone()))),
            Spreadable::Spr(e) => Some(BindPart::ExprSink(e.clone())),
            Spreadable::Reg(_) => None,
        }
    }
    Ok(match e {
        Expr::Binding(b) => (**b).clone(),
        Expr::Underscore => Bind::Basic(None),
        Expr::Ident(k) => Bind::Basic(Some(k.clone())),
        Expr::Array(items) => {
            let part = |i: &Spreadable<Expr>| match i {
                Spreadable::Reg(e) => Ok(BindPart::Simple(expr_to_bind(e)?)),
                s => sink(s).map_or_else(|| fail("expected pattern"), Ok),
            };
            Bind::Destructuring(items.iter().map(part).collect::<Res<_>>()?)
        }
        Expr::Dict(items) => {
            let part = |i: &Spreadable<(Expr, Expr)>| match i {
                Spreadable::Reg((Expr::Ident(k), e)) => Ok(BindPart::WithKey(k.clone(), expr_to_bind(e)?)),
                Spreadable::Reg(_) => fail("expected identifier"),
                s => sink(s).map_or_else(|| fail("expected pattern"), Ok),
            };
            Bind::Destructuring(items.iter().map(part).collect::<Res<_>>()?)
        }
        e => Bind::Expr(e.clone()),
    })
}
