//! Complex fields: the instruction language and the begin/separate/end states.

use crate::citations::Citation;
use crate::model::Part;

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    /// A field shown as its result.
    Other,
    Link(String),
    /// `XE`: attributes of the index entry.
    IndexEntry(Vec<(String, String)>),
    Citation(Citation),
    /// A bibliography, which is left out: it can be generated again.
    Bibliography,
}

/// An instruction that breaks off inside something pandoc started to
/// recognize. Such a field never gets past its instruction.
#[derive(Debug, PartialEq)]
pub struct Malformed;

/// Parses a field instruction. Unknown fields are [`Field::Other`].
pub fn parse_instruction(instr: &str, citations: bool, warnings: &mut Vec<String>) -> Result<Field, Malformed> {
    let s = instr.trim_start();
    if let Some(rest) = s.strip_prefix("HYPERLINK") {
        let (url, switches) = arguments(rest)?;
        let mut url = url.unwrap_or_default();
        if let Some(anchor) = switch(&switches, 'l') {
            url.push('#');
            url.push_str(anchor);
        }
        return Ok(Field::Link(url));
    }
    if let Some(rest) = s.strip_prefix("PAGEREF").or_else(|| s.strip_prefix("REF")) {
        let (bookmark, switches) = arguments(rest)?;
        return Ok(match bookmark {
            Some(b) if switches.iter().any(|(c, _)| *c == 'h') => Field::Link(format!("#{b}")),
            _ => Field::Other,
        });
    }
    if let Some(rest) = s.strip_prefix("XE") {
        let (entry, switches) = arguments(rest)?;
        if entry.is_none() && !rest.trim().is_empty() {
            return Err(Malformed);
        }
        let mut attrs = vec![("entry".to_string(), entry.unwrap_or_default())];
        for (c, name) in [('t', "crossref"), ('y', "yomi"), ('b', "bold"), ('i', "italic")] {
            if let Some((_, value)) = switches.iter().find(|(k, _)| *k == c) {
                let value = if matches!(c, 'b' | 'i') { String::new() } else { value.clone() };
                attrs.push((name.to_string(), value));
            }
        }
        return Ok(Field::IndexEntry(attrs));
    }
    if let Some(rest) = s.strip_prefix("ADDIN") {
        return add_in(rest.trim_start(), citations, warnings);
    }
    // The keywords above are matched letter by letter without going back.
    if s.starts_with(['H', 'P', 'R', 'X', 'A']) {
        return Err(Malformed);
    }
    Ok(Field::Other)
}

/// Fields of the reference managers Zotero, Mendeley and EndNote.
fn add_in(s: &str, citations: bool, warnings: &mut Vec<String>) -> Result<Field, Malformed> {
    let known = ["CSL_CITATION", "EN.CITE", "ZOTERO_BIBL", "Mendeley Bibliography CSL_BIBLIOGRAPHY", "EN.REFLIST"];
    let s = s.strip_prefix("ZOTERO_ITEM").map_or(s, str::trim_start);
    if !known.iter().any(|k| s.starts_with(k)) {
        return Err(Malformed);
    }
    if !citations {
        return Ok(Field::Other);
    }
    if let Some(csl) = s.strip_prefix("CSL_CITATION") {
        return Ok(Citation::from_csl(csl).map_or(Field::Other, Field::Citation));
    }
    if let Some(xml) = s.strip_prefix("EN.CITE") {
        return Ok(match Citation::from_endnote(xml) {
            Ok(citation) => citation.map_or(Field::Other, Field::Citation),
            Err(e) => {
                warnings.push(format!("Docx parser warning: Cannot parse EndNote citation: {e}"));
                Field::Other
            }
        });
    }
    Ok(Field::Bibliography)
}

/// Value of a switch that is given exactly once.
fn switch(switches: &[(char, String)], name: char) -> Option<&str> {
    let mut it = switches.iter().filter(|(c, _)| *c == name);
    it.next().filter(|_| it.next().is_none()).map(|(_, v)| v.as_str())
}

type Arguments = (Option<String>, Vec<(char, String)>);

/// An optional argument followed by switches such as `\l "anchor"`. Parsing
/// stops at the first thing that is neither.
fn arguments(s: &str) -> Result<Arguments, Malformed> {
    let mut rest = s;
    let first = argument(&mut rest)?;
    let mut switches = Vec::new();
    while let Some(after) = rest.trim_start().strip_prefix('\\') {
        let mut chars = after.chars();
        let Some(name) = chars.next().filter(|c| c.is_alphanumeric()) else { break };
        rest = chars.as_str();
        let Ok(value) = argument(&mut rest) else { break };
        switches.push((name, value.unwrap_or_default()));
    }
    Ok((first, switches))
}

/// Takes a quoted string or a word, if there is one. Backslash escapes are
/// kept as they are; an unclosed quote is an error.
fn argument(rest: &mut &str) -> Result<Option<String>, Malformed> {
    let s = rest.trim_start();
    if let Some(quoted) = s.strip_prefix('"') {
        let mut escaped = false;
        let close = |c| {
            let close = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            close
        };
        let end = quoted.find(close).ok_or(Malformed)?;
        *rest = &quoted[end + 1..];
        return Ok(Some(quoted[..end].to_string()));
    }
    if s.is_empty() || s.starts_with('\\') {
        return Ok(None);
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    *rest = &s[end..];
    Ok(Some(s[..end].to_string()))
}

#[derive(Debug)]
enum State {
    /// After `begin`. Pandoc ignores everything but an instruction.
    Begin,
    /// The instruction so far. A malformed instruction keeps
    /// the field here even after `separate`.
    Instruction(String),
    /// The result of a field.
    Result(Field, Vec<Part>),
}

/// The fields open at some point of the document. They may span paragraphs.
#[derive(Debug, Default)]
pub struct FieldStack {
    open: Vec<State>,
    pub warnings: Vec<String>,
}

/// Fields set aside by [`FieldStack::suspend`].
pub struct Suspended(Vec<State>);

impl FieldStack {
    /// Sets the open fields aside if the innermost one is taking parts.
    pub fn suspend(&mut self) -> Option<Suspended> {
        matches!(self.open.last(), Some(State::Result(..))).then(|| Suspended(std::mem::take(&mut self.open)))
    }

    /// Restores the open fields and adds parts to the innermost one.
    pub fn resume(&mut self, outer: Suspended, new: Vec<Part>) {
        self.open = outer.0;
        if let Some(State::Result(_, parts)) = self.open.last_mut() {
            parts.extend(new);
        }
    }

    pub fn instruction(&mut self, text: &str) {
        match self.open.last_mut() {
            Some(State::Instruction(s)) => s.push_str(text),
            Some(begin @ State::Begin) => *begin = State::Instruction(text.to_string()),
            _ => {}
        }
    }

    pub fn begin(&mut self) {
        self.open.push(State::Begin);
    }

    pub fn separate(&mut self, citations: bool) {
        if let Some(State::Instruction(s)) = self.open.last() {
            if let Ok(field) = parse_instruction(s, citations, &mut self.warnings) {
                self.open.pop();
                self.open.push(State::Result(field, Vec::new()));
            }
        }
    }

    pub fn end(&mut self, citations: bool, out: &mut Vec<Part>) {
        if matches!(self.open[..], [.., State::Begin] | [.., State::Begin | State::Instruction(_), State::Result(..)]) {
            // Pandoc does not close a field inside another one's instruction.
            return;
        }
        match self.open.pop() {
            Some(State::Result(field, parts)) => match self.open.last_mut() {
                Some(State::Result(_, outer)) => outer.push(Part::Field(field, parts)),
                _ => out.push(Part::Field(field, parts)),
            },
            Some(State::Instruction(s)) => match parse_instruction(&s, citations, &mut self.warnings) {
                Ok(Field::Other) | Err(Malformed) => {}
                Ok(field) => out.push(Part::Field(field, Vec::new())),
            },
            Some(State::Begin) | None => {}
        }
    }

    /// At the end of a paragraph, every open field shows what it has collected.
    /// All of them go directly into the outermost one.
    pub fn flush(&mut self, out: &mut Vec<Part>) {
        let mut fields = self.open.iter_mut().filter_map(|state| match state {
            State::Result(field, parts) => Some((field.clone(), std::mem::take(parts))),
            _ => None,
        });
        if let Some((outer, mut parts)) = fields.next() {
            parts.extend(fields.map(|(field, parts)| Part::Field(field, parts)));
            out.push(Part::Field(outer, parts));
        }
    }
}
