//! List definitions and the running item counters.

use crate::dom::{Elem, Ns};
use crate::package::for_each_child;
use crate::styles::NumRef;
use std::collections::hash_map::{Entry, HashMap};

/// One level of a list definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub format: String,
    pub text: String,
    pub start: Option<i64>,
}

impl Level {
    pub fn is_bullet(&self) -> bool {
        self.format == "bullet"
    }

    fn parse(lvl: &Elem) -> Option<Self> {
        let val = |n| lvl.child(Ns::W, n).and_then(|c| c.val());
        Some(Level {
            format: val("numFmt")?.to_string(),
            text: val("lvlText")?.to_string(),
            start: val("start").and_then(|s| s.parse().ok()),
        })
    }
}

#[derive(Debug)]
struct Override {
    start: Option<i64>,
    level: Option<Level>,
}

#[derive(Debug)]
struct Num {
    definition: String,
    overrides: HashMap<String, Override>,
}

/// The list level an item belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemLevel {
    pub definition: String,
    pub depth: i64,
    pub level: Level,
    /// Number given by a start override, which restarts the list at every
    /// item; only the first item of a run shows it.
    restart: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Numbering {
    nums: HashMap<String, Num>,
    definitions: HashMap<String, HashMap<String, Level>>,
}

impl Numbering {
    pub fn parse(src: Option<&str>) -> Self {
        let mut out = Numbering::default();
        for_each_child(src, |e| {
            let levels = |name: &'static str| e.children().filter(move |c| c.is(Ns::W, name));
            if e.is(Ns::W, "abstractNum") {
                let Some(id) = e.attr(Ns::W, "abstractNumId") else { return };
                let levels = levels("lvl")
                    .filter_map(|l| Some((l.attr(Ns::W, "ilvl")?.to_string(), Level::parse(l)?)))
                    .collect();
                out.definitions.insert(id.to_string(), levels);
            } else if e.is(Ns::W, "num") {
                let Some(id) = e.attr(Ns::W, "numId") else { return };
                let Some(definition) = e.child(Ns::W, "abstractNumId").and_then(|a| a.val()) else { return };
                let overrides = levels("lvlOverride")
                    .filter_map(|o| {
                        let start = o.child(Ns::W, "startOverride").and_then(|s| s.val()?.parse().ok());
                        let level = o.child(Ns::W, "lvl").and_then(Level::parse);
                        Some((o.attr(Ns::W, "ilvl")?.to_string(), Override { start, level }))
                    })
                    .collect();
                out.nums.insert(id.to_string(), Num { definition: definition.to_string(), overrides });
            }
        });
        out
    }

    /// The level a paragraph refers to, if it is defined.
    pub fn level(&self, item: &NumRef) -> Option<ItemLevel> {
        let num = self.nums.get(&item.num)?;
        let change = num.overrides.get(&item.level);
        let level = change
            .and_then(|o| o.level.as_ref())
            .or_else(|| self.definitions.get(&num.definition)?.get(&item.level))?;
        Some(ItemLevel {
            definition: num.definition.clone(),
            depth: item.level.parse().ok()?,
            level: level.clone(),
            restart: change.and_then(|o| o.start.map(|s| o.level.as_ref().map_or(s, |l| l.start.unwrap_or(1)))),
        })
    }
}

/// Numbers of the last items by definition and depth.
#[derive(Debug, Default)]
pub struct Counters(HashMap<(String, i64), i64>);

impl Counters {
    /// Number of the next item on a level. Deeper levels start again.
    pub fn next(&mut self, item: &ItemLevel) -> i64 {
        self.count(&item.definition, item.depth, item.restart, item.level.start.unwrap_or(1))
    }

    /// Counts a heading whose list does not exist. Pandoc then takes the id of
    /// the list for that of a definition.
    pub fn count_heading(&mut self, num: &NumRef) {
        if let Ok(depth) = num.level.parse() {
            self.count(&num.num, depth, None, 1);
        }
    }

    fn count(&mut self, definition: &str, depth: i64, restart: Option<i64>, start: i64) -> i64 {
        self.0.retain(|(_, d), _| *d <= depth);
        let counter = self.0.entry((definition.to_string(), depth));
        let number = match (restart, &counter) {
            (Some(n), _) => n,
            (None, Entry::Occupied(last)) => last.get().saturating_add(1),
            (None, Entry::Vacant(_)) => start,
        };
        counter.insert_entry(number);
        number
    }
}
