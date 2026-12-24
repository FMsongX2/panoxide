//! The JSON form of messages written by `--log`.

use panoxide_core::Env;
use serde_json::Value;

/// A message and its fields: type, template with `{field}` placeholders. A
/// field name ending in `#` is an integer. `{pos}` stands for a source position.
const MESSAGES: &[(&str, &str)] = &[
    ("SkippedContent", "Skipped '{contents}' at {pos}"),
    ("IgnoredElement", "Ignored element {contents}"),
    ("DuplicateLinkReference", "Duplicate link reference '{contents}' at {pos}"),
    ("DuplicateNoteReference", "Duplicate note reference '{contents}' at {pos}"),
    ("DuplicateIdentifier", "Duplicate identifier '{contents}' at {pos}"),
    ("ReferenceNotFound", "Reference not found for '{contents}' at {pos}"),
    ("CircularReference", "Circular reference '{contents}' at {pos}"),
    ("UndefinedToggle", "Undefined toggle '{contents}' at {pos}"),
    ("ParsingUnescaped", "Parsing unescaped '{contents}' at {pos}"),
    ("CouldNotLoadIncludeFile", "Could not load include file {path} at {pos}"),
    ("CouldNotParseIncludeFile", "Could not parse include file {path} at {pos}"),
    ("CouldNotFetchResource", "Could not fetch resource {path}: {message}"),
    ("CouldNotFetchResource", "Could not fetch resource {path}"),
    ("CouldNotDetermineImageSize", "Could not determine image size for {path}: {message}"),
    ("CouldNotDetermineImageSize", "Could not determine image size for {path}"),
    ("CouldNotConvertImage", "Could not convert image {path}: {message}"),
    ("CouldNotConvertImage", "Could not convert image {path}"),
    ("CouldNotDetermineMimeType", "Could not determine mime type for {path}"),
    ("CouldNotConvertTeXMath", "Could not convert TeX math {contents}, rendering as TeX:\n{message}"),
    ("CouldNotConvertTeXMath", "Could not convert TeX math {contents}, rendering as TeX"),
    ("CouldNotParseCSS", "Could not parse CSS:\n{message}"),
    ("CouldNotDeduceFormat", "Could not deduce format from file extension {extension}\nDefaulting to {format}"),
    ("MissingCharacter", "Missing character: {message}"),
    ("LoadedResource", "Loaded {for} from {from}"),
    ("MakePDFInfo", "[makePDF] {description}:\n{contents}"),
    ("MakePDFInfo", "[makePDF] {description}"),
    ("RunningFilter", "Running filter {path}"),
    ("FilterCompleted", "Completed filter {path} in {milliseconds} ms"),
    ("Extracting", "Extracting {path}..."),
    ("NotUTF8Encoded", "{source} is not UTF-8 encoded: falling back to latin1."),
    ("ScriptingWarning", "Scripting warning at {pos}: {message}"),
    ("ScriptingInfo", "Scripting info at {pos}: {message}"),
    ("CiteprocWarning", "Citeproc: {message}"),
    ("NoTranslation", "The term {term} has no translation defined."),
    ("CouldNotLoadTranslations", "Could not load translations for {lang}\n{message}"),
    ("InvalidLang", "Invalid 'lang' value '{lang}'.\nUse an IETF language tag like 'en-US'."),
    ("UnusualConversion", "Unusual conversion: {message}"),
    ("NoTitleElement", "This document format requires a nonempty <title> element.\nDefaulting to '{fallback}' as the title.\nTo specify a title, use --variable pagetitle=\"...\"."),
    ("NoLangSpecified", "No value for 'lang' was specified in the metadata.\nIt is recommended that lang be specified for this format."),
    ("EnvironmentVariableUndefined", "Undefined environment variable {name} in defaults file."),
];

/// Fields in the order in which pandoc writes them.
type Fields = Vec<(String, Item)>;

enum Item {
    Value(Value),
    Position(Fields),
}

impl From<&str> for Item {
    fn from(s: &str) -> Item {
        Item::Value(s.into())
    }
}

/// Fields extracted from `text` by a message template.
fn matches(template: &str, text: &str) -> Option<Fields> {
    let mut fields = Fields::new();
    let (mut template, mut text) = (template, text);
    while let Some(open) = template.find('{') {
        text = text.strip_prefix(&template[..open])?;
        let close = open + template[open..].find('}')?;
        let name = &template[open + 1..close];
        template = &template[close + 1..];
        let literal = &template[..template.find('{').unwrap_or(template.len())];
        let end = if literal.is_empty() { text.len() } else { text.find(literal)? };
        let value = &text[..end];
        text = &text[end..];
        if name == "pos" {
            fields.append(&mut position(value)?);
        } else {
            fields.push((name.into(), value.into()));
        }
    }
    (text == template).then_some(fields)
}

/// `FILE line 3 column 1`; the file name may be missing.
fn position(s: &str) -> Option<Fields> {
    let (rest, column) = s.rsplit_once(" column ")?;
    let (source, line) = rest.rsplit_once(" line ").or_else(|| Some(("", rest.strip_prefix("line ")?)))?;
    let number = |n: &str| Some(Item::Value(n.parse::<i64>().ok()?.into()));
    Some(vec![("source".into(), source.into()), ("line".into(), number(line)?), ("column".into(), number(column)?)])
}

fn unclosed_div(text: &str) -> Option<Fields> {
    let (open, close) = text.strip_prefix("Div at ")?.split_once(" unclosed at ")?;
    Some(vec![
        ("closepos".into(), Item::Position(position(close.strip_suffix(", closing implicitly.")?)?)),
        ("openpos".into(), Item::Position(position(open)?)),
    ])
}

fn entry(text: &str, verbosity: &str) -> Fields {
    // Continuation lines are only indented when printed.
    let text = text.replace("\n  ", "\n");
    let (mut kind, mut fields) = unclosed_div(&text)
        .map(|f| ("UnclosedDiv", f))
        .or_else(|| MESSAGES.iter().find_map(|(kind, t)| matches(t, &text).map(|f| (*kind, f))))
        .unwrap_or_default();
    match kind {
        "CouldNotDeduceFormat" => {
            if let Some((name, Item::Value(v))) = fields.first_mut() {
                *name = "extensions".into();
                *v = v.as_str().unwrap_or("").split(" or ").collect();
            }
        }
        "MakePDFInfo" => {
            if fields.len() == 1 {
                fields.push(("contents".into(), "".into()));
            } else if let Some((_, Item::Value(Value::String(d)))) = fields.first_mut() {
                d.push(':');
            }
        }
        "" if text.starts_with("Not rendering RawInline") => kind = "InlineNotRendered",
        "" if text.starts_with("Not rendering ") => kind = "BlockNotRendered",
        _ => {}
    }
    fields.sort_by_key(|f| !matches!(f.0.as_str(), "message" | "contents"));
    let mut out = Fields::new();
    if !kind.is_empty() {
        out.push(("type".into(), kind.into()));
    }
    out.push(("verbosity".into(), verbosity.into()));
    out.append(&mut fields);
    out.push(("pretty".into(), text.as_str().into()));
    out
}

/// A message as a compact JSON object with sorted keys, the form Lua scripts get.
pub fn message_json(text: &str, is_warning: bool) -> String {
    fn value(fields: Fields) -> Value {
        let item = |i| match i {
            Item::Value(v) => v,
            Item::Position(f) => value(f),
        };
        Value::Object(fields.into_iter().map(|(k, i)| (k, item(i))).collect())
    }
    value(entry(text, if is_warning { "WARNING" } else { "INFO" })).to_string()
}

fn write_fields(fields: &Fields, indent: usize, out: &mut String) {
    let pad = "    ".repeat(indent);
    out.push('{');
    for (i, (k, item)) in fields.iter().enumerate() {
        out.push_str(if i > 0 { ",\n" } else { "\n" });
        out.push_str(&format!("{pad}    \"{k}\": "));
        match item {
            Item::Position(f) => write_fields(f, indent + 1, out),
            Item::Value(Value::Array(l)) if !l.is_empty() => {
                let items: Vec<String> = l.iter().map(|v| format!("{pad}        {v}")).collect();
                out.push_str(&format!("[\n{}\n{pad}    ]", items.join(",\n")));
            }
            Item::Value(v) => out.push_str(&v.to_string()),
        }
    }
    out.push_str(&format!("\n{pad}}}"));
}

/// Verbosity and text of all messages in order.
pub fn messages(env: &Env) -> Vec<(&'static str, String)> {
    // Continuation lines are only indented when printed.
    let text = |m: &str| m.replace("\n  ", "\n");
    let mut infos = env.infos.iter().peekable();
    let mut all = Vec::with_capacity(env.infos.len() + env.warnings.len());
    for n in 0..=env.warnings.len() {
        while let Some(i) = infos.next_if(|i| i.0 <= n) {
            all.push(("INFO", text(&i.1)));
        }
        all.extend(env.warnings.get(n).map(|w| ("WARNING", text(w))));
    }
    all
}

/// All messages of the conversion as an indented JSON array.
pub fn to_json(env: &Env) -> String {
    let entries: Vec<Fields> = messages(env).iter().map(|(v, m)| entry(m, v)).collect();
    if entries.is_empty() {
        return "[]".into();
    }
    let mut out = String::from("[");
    for (i, e) in entries.iter().enumerate() {
        out.push_str(if i > 0 { ",\n    " } else { "\n    " });
        write_fields(e, 1, &mut out);
    }
    out + "\n]"
}

/// Prints the messages reported since the last call.
#[derive(Default)]
pub struct Printer {
    warnings: usize,
    infos: usize,
}

impl Printer {
    pub fn flush(&mut self, env: &Env) {
        use panoxide_core::Verbosity;
        // Lua code can remove messages from the log.
        self.warnings = self.warnings.min(env.warnings.len());
        self.infos = self.infos.min(env.infos.len());
        let info = env.verbosity >= Verbosity::Info;
        for n in self.warnings..=env.warnings.len() {
            while let Some(i) = env.infos.get(self.infos).filter(|i| i.0 <= n) {
                if info {
                    eprintln!("[INFO] {}", i.1);
                }
                self.infos += 1;
            }
            if let Some(w) = env.warnings.get(n).filter(|_| env.verbosity >= Verbosity::Warning) {
                eprintln!("[WARNING] {w}");
            }
        }
        self.warnings = env.warnings.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_have_their_fields() {
        let mut env = Env::default();
        env.info("Loaded a.png from b/a.png");
        env.warn("Duplicate link reference '[x]' at w.md line 2 column 1");
        let v: Value = serde_json::from_str(&to_json(&env)).unwrap();
        assert_eq!(
            v[0],
            json!({"type": "LoadedResource", "verbosity": "INFO", "for": "a.png",
            "from": "b/a.png", "pretty": "Loaded a.png from b/a.png"})
        );
        assert!(to_json(&env).starts_with("[\n    {\n        \"type\": \"LoadedResource\",\n        \"verbosity\""));
        assert_eq!((&v[1]["contents"], &v[1]["source"], &v[1]["line"]), (&json!("[x]"), &json!("w.md"), &json!(2)));
    }
}
