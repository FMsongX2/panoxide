//! Font table, style sheet and list tables.

use super::lexer::Tok;
use panoxide_core::ast::ListNumberStyle;
use std::collections::HashMap;

/// `None` is a bullet list.
pub type ListLevel = Option<(i64, ListNumberStyle)>;

/// Calls `f` for every group directly inside `from..to`.
fn each_group(toks: &[Tok], from: usize, to: usize, mut f: impl FnMut(usize, usize)) {
    let mut i = from;
    while i < to {
        if let Tok::Open(end) = toks[i] {
            f(i + 1, end);
            i = end;
        }
        i += 1;
    }
}

/// The control words directly inside `from..to`.
fn words<'t, 'a>(toks: &'t [Tok<'a>], from: usize, to: usize) -> impl Iterator<Item = (&'a str, Option<i64>)> + 't {
    let mut i = from;
    std::iter::from_fn(move || {
        while i < to {
            let t = &toks[i];
            i += 1;
            match t {
                Tok::Open(end) => i = end + 1,
                Tok::Word(w, n) => return Some((*w, *n)),
                _ => {}
            }
        }
        None
    })
}

/// Records for every font whether its family is `\fmodern`.
pub fn read_fonts(toks: &[Tok], from: usize, to: usize, fonts: &mut HashMap<i64, bool>) {
    let mut current = None;
    for t in &toks[from..to] {
        match t {
            Tok::Word("f", Some(n)) => {
                current = Some(*n);
                fonts.insert(*n, false);
            }
            Tok::Word("fmodern", _) => {
                if let Some(n) = current {
                    fonts.insert(n, true);
                }
            }
            _ => {}
        }
    }
}

/// A paragraph style: the token range that is replayed to apply it.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub start: usize,
    pub end: usize,
    pub based_on: Option<i64>,
}

/// Collects the styles by number. Those that do not start with their number,
/// such as the starred character styles, count as style 0.
pub fn read_styles(toks: &[Tok], from: usize, to: usize) -> HashMap<i64, Style> {
    let mut styles = HashMap::new();
    each_group(toks, from, to, |start, end| {
        let number = match toks[start] {
            Tok::Word("s", Some(n)) => n,
            Tok::Word("cs" | "ds" | "ts", _) => return,
            _ => 0,
        };
        // The last item is the style's name and not replayed.
        let mut last = end - 1;
        if toks[last] == Tok::Close {
            last = (start..end).rev().find(|&i| toks[i] == Tok::Open(end - 1)).unwrap_or(start);
        }
        let based_on = words(toks, start, end).find(|w| w.0 == "sbasedon").and_then(|w| w.1);
        styles.insert(number, Style { start, end: last.max(start), based_on });
    });
    styles
}

#[derive(Default)]
pub struct ListTables {
    /// Levels by list id.
    lists: HashMap<i64, Vec<ListLevel>>,
    /// Levels by the number used in `\ls`, then by level.
    levels: HashMap<i64, HashMap<i64, ListLevel>>,
}

impl ListTables {
    /// Attributes of the list `ls` at `level`; undefined lists are bullet lists.
    pub fn level(&self, ls: i64, level: i64) -> ListLevel {
        self.levels.get(&ls)?.get(&level).copied().flatten()
    }

    pub fn read_lists(&mut self, toks: &[Tok], from: usize, to: usize) {
        each_group(toks, from, to, |start, end| {
            if !matches!(toks[start], Tok::Word("list", _)) {
                return;
            }
            let mut levels = Vec::new();
            each_group(toks, start, end, |s, e| {
                if matches!(toks[s], Tok::Word("listlevel", _)) {
                    levels.push(list_level(toks, s, e));
                }
            });
            if let Some((_, Some(id))) = words(toks, start, end).find(|w| w.0 == "listid") {
                self.lists.insert(id, levels);
            }
        });
    }

    pub fn read_overrides(&mut self, toks: &[Tok], from: usize, to: usize) {
        each_group(toks, from, to, |start, end| {
            if !matches!(toks[start], Tok::Word("listoverride", _)) {
                return;
            }
            let find = |name| words(toks, start, end).find(|w| w.0 == name).and_then(|w| w.1);
            let (Some(id), Some(ls)) = (find("listid"), find("ls")) else { return };
            if let Some(levels) = self.lists.get(&id) {
                self.levels.insert(ls, (0..).zip(levels.iter().copied()).collect());
            }
        });
    }

    /// An old-style `\pn` group defines a list level unless it exists already.
    pub fn read_legacy(&mut self, toks: &[Tok], from: usize, to: usize) {
        use ListNumberStyle::*;
        let (mut ls, mut level, mut start, mut bullet, mut style) = (0, 0, 1, false, None);
        for (w, n) in words(toks, from, to) {
            let named = match w {
                "pndec" => Decimal,
                "pnucltr" => UpperAlpha,
                "pnlcltr" => LowerAlpha,
                "pnucrm" => UpperRoman,
                "pnlcrm" => LowerRoman,
                _ => {
                    match w {
                        "ls" => ls = n.unwrap_or(0),
                        "ilvl" => level = n.unwrap_or(0),
                        "pnstart" => start = n.unwrap_or(1),
                        "pnlvlblt" => bullet = true,
                        _ => {}
                    }
                    continue;
                }
            };
            style.get_or_insert(named);
        }
        let def = if bullet { None } else { Some((start, style.unwrap_or(Decimal))) };
        self.levels.entry(ls).or_default().entry(level).or_insert(def);
    }
}

fn list_level(toks: &[Tok], from: usize, to: usize) -> ListLevel {
    use ListNumberStyle::*;
    let find = |name| words(toks, from, to).find(|w| w.0 == name).and_then(|w| w.1);
    let style = match find("levelnfc")? {
        0 => Decimal,
        1 => UpperRoman,
        2 => LowerRoman,
        3 => UpperAlpha,
        4 => LowerAlpha,
        23 | 255 => return None,
        _ => DefaultStyle,
    };
    Some((find("levelstartat").unwrap_or(1), style))
}
