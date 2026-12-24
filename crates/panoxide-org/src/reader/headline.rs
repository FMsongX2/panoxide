//! Headlines, the tree they form, and its conversion to blocks.

use super::block::{is_comment, Context};
use super::source::{indent, is_blank, Source, trim};
use super::{Archived, Reader};
use panoxide_core::ast::*;
use panoxide_core::builder::push_inline;
use panoxide_core::util::is_alnum;

/// A headline with everything below it.
#[derive(Default)]
struct Node {
    level: usize,
    todo: Option<(String, bool)>,
    title: Vec<Inline>,
    tags: Vec<String>,
    properties: Vec<(String, String)>,
    /// Kind and time of `CLOSED`, `DEADLINE` and `SCHEDULED` entries.
    planning: Vec<(&'static str, String)>,
    /// Not shown at all; in a list only an empty item remains.
    commented: bool,
    /// Always shown as a heading, and usually without contents.
    archived: bool,
    contents: Vec<Block>,
    children: Vec<Node>,
}

/// Planning entries in the order they are shown.
const PLANNING: [&str; 3] = ["CLOSED:", "DEADLINE:", "SCHEDULED:"];

pub(super) fn is_headline(line: &str) -> bool {
    let rest = line.trim_start_matches('*');
    rest.len() < line.len() && rest.starts_with([' ', '\t'])
}

impl Reader<'_> {
    /// Parses a whole file.
    pub(super) fn document(&mut self, src: &Source, ctx: Context) -> Vec<Block> {
        let end = src.lines.len();
        let mut i = src
            .lines
            .iter()
            .take_while(|l| is_comment(l.trim_start()))
            .count();
        if let Some((properties, next)) = properties(src, i) {
            self.document_properties.extend(properties);
            i = next;
        }
        let (mut out, mut i) = self.blocks(src, i, end, ctx);
        let nodes = self.nodes(src, &mut i, 0, ctx);
        let (nodes, selected) = self.exported(nodes);
        if selected {
            out.clear();
        }
        self.children(nodes, 0, &mut out);
        out
    }

    /// The headlines from line `i` on that are below `level`.
    fn nodes(&mut self, src: &Source, i: &mut usize, level: usize, ctx: Context) -> Vec<Node> {
        let mut out = Vec::new();
        while let Some(line) = src.lines.get(*i).filter(|_| self.error.is_none()) {
            let stars = line.len() - line.trim_start_matches('*').len();
            if stars <= level {
                break;
            }
            if src.open_line == Some(*i) {
                self.broken_include = true;
            }
            let mut node = self.headline(stars, trim(&line[stars..]));
            *i += 1;
            if let Some(planning) = src.lines.get(*i).and_then(|l| planning(l)) {
                node.planning = planning;
                *i += 1;
            }
            if let Some((properties, next)) = properties(src, *i) {
                node.properties = properties;
                *i = next;
            }
            (node.contents, *i) = self.blocks(src, *i, src.lines.len(), ctx);
            node.children = self.nested(|r| r.nodes(src, i, stars, ctx));
            out.push(node);
        }
        out
    }

    fn headline(&mut self, level: usize, text: &str) -> Node {
        let (mut text, tags) = split_tags(text);
        let word = |text: &str| text.split([' ', '\t']).next().map_or(0, str::len);
        let mut todo = None;
        let n = word(text);
        if n < text.len() || !tags.is_empty() && text.ends_with([' ', '\t']) {
            // States defined later win.
            if let Some(state) = self.todo_states.iter().rev().find(|s| s.0 == text[..n]) {
                todo = Some(state.clone());
                text = text[n..].trim_start();
            }
        }
        let commented = text[..word(text)] == *"COMMENT";
        let title = self.inlines_of(trim(text));
        Node {
            level,
            todo,
            title,
            tags,
            commented,
            ..Node::default()
        }
    }

    /// Drops trees that are not exported. Also returns whether only trees with
    /// certain tags are.
    fn exported(&self, nodes: Vec<Node>) -> (Vec<Node>, bool) {
        fn has(node: &Node, tags: &[String]) -> bool {
            node.tags.iter().any(|t| tags.contains(t))
        }
        // An excluded tree that is also selected still makes its parents appear.
        fn any_selected(nodes: &[Node], tags: &[String]) -> bool {
            nodes
                .iter()
                .any(|n| has(n, tags) || any_selected(&n.children, tags))
        }
        fn filter(r: &Reader, nodes: Vec<Node>, selected_tags: &[String], select: bool) -> Vec<Node> {
            let default = ["noexport".to_string()];
            let excluded = r.exclude_tags.as_deref().unwrap_or(&default);
            nodes
                .into_iter()
                .filter_map(|mut n| {
                    let archived = n.tags.iter().any(|t| t == "ARCHIVE");
                    if has(&n, excluded) {
                        return None;
                    }
                    let selected = !select || has(&n, selected_tags);
                    if !selected && !any_selected(&n.children, selected_tags) {
                        return None;
                    }
                    if archived {
                        n.archived = true;
                        // The tag decides alone whether the tree is shown.
                        n.commented = r.settings.archived == Archived::No;
                    }
                    n.children = filter(r, std::mem::take(&mut n.children), selected_tags, !selected);
                    if archived && r.settings.archived == Archived::HeadlineOnly {
                        n.children.clear();
                        n.contents.clear();
                        n.planning.clear();
                    }
                    Some(n)
                })
                .collect()
        }
        let default = ["export".to_string()];
        let selected = self.select_tags.as_deref().unwrap_or(&default);
        let select = any_selected(&nodes, selected);
        (filter(self, nodes, selected, select), select)
    }

    /// Appends the trees below a headline of `level`. Those too deep to be
    /// headings become the items of a list.
    fn children(&mut self, nodes: Vec<Node>, level: usize, out: &mut Vec<Block>) {
        if level < self.settings.headline_levels {
            nodes.into_iter().for_each(|n| self.tree(n, out));
        } else if !nodes.is_empty() {
            let item = |n| {
                let mut item = Vec::new();
                self.tree(n, &mut item);
                item
            };
            let items = nodes.into_iter().map(item).collect();
            let attrs = ListAttributes(
                1,
                ListNumberStyle::DefaultStyle,
                ListNumberDelim::DefaultDelim,
            );
            out.push(Block::OrderedList(attrs, items));
        }
    }

    fn tree(&mut self, node: Node, out: &mut Vec<Block>) {
        if node.commented {
            return;
        }
        let attr = self.heading_attr(&node);
        let mut title = Vec::new();
        if let Some((state, done)) = node.todo.filter(|_| self.settings.todo) {
            let class = if done { "done" } else { "todo" };
            let attr = Attr(String::new(), vec![class.into(), state.clone()], vec![]);
            title.extend([Inline::Span(attr, vec![Inline::Str(state)]), Inline::Space]);
        }
        title.extend(node.title);
        if self.settings.tags && !node.tags.is_empty() {
            push_inline(&mut title, Inline::Space);
            for (i, tag) in node.tags.into_iter().enumerate() {
                if i > 0 {
                    title.push(Inline::Str("\u{a0}".into()));
                }
                let attr = Attr(
                    String::new(),
                    vec!["tag".into()],
                    vec![("tag-name".into(), tag.clone())],
                );
                title.push(Inline::Span(
                    attr,
                    vec![Inline::SmallCaps(vec![Inline::Str(tag)])],
                ));
            }
        }
        out.push(match node.level > self.settings.headline_levels && !node.archived {
            true => Block::Para(title),
            false => Block::Header(node.level as i64, attr, title),
        });
        if self.settings.planning && !node.planning.is_empty() {
            let mut line = Vec::new();
            for kind in PLANNING {
                for (_, time) in node.planning.iter().filter(|p| p.0 == kind) {
                    if !line.is_empty() {
                        line.push(Inline::Space);
                    }
                    line.extend([
                        Inline::Strong(vec![Inline::Str(kind.into())]),
                        Inline::Space,
                        Inline::Emph(vec![Inline::Str(time.clone())]),
                    ]);
                }
            }
            out.push(Block::Plain(line));
        }
        out.extend(node.contents);
        self.children(node.children, node.level, out);
    }

    fn heading_attr(&mut self, node: &Node) -> Attr {
        let property = |name: &str| {
            node.properties
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        };
        let id = match property("custom_id").or_else(|| property("id")) {
            Some(id) => {
                self.claim_id(id);
                id.to_string()
            }
            // Headlines that are too deep use up identifiers as well.
            None => self.heading_id(&node.title),
        };
        let mut classes: Vec<String> = property("class")
            .map(|c| c.split_whitespace().map(String::from).collect())
            .unwrap_or_default();
        if property("unnumbered").is_some_and(|v| v != "nil") {
            classes.push("unnumbered".into());
        }
        let special = |k: &str| {
            ["custom_id", "id", "class", "unnumbered"]
                .iter()
                .any(|s| k.eq_ignore_ascii_case(s))
        };
        let kvs = node
            .properties
            .iter()
            .filter(|(k, _)| !special(k))
            .map(|(k, v)| (k.to_lowercase(), v.clone()));
        Attr(id, classes, kvs.collect())
    }
}

/// Splits `text :tag:tag:` into text and tags.
fn split_tags(text: &str) -> (&str, Vec<String>) {
    let Some(mut rest) = text.strip_suffix(':') else {
        return (text, Vec::new());
    };
    let mut tags = Vec::new();
    let mut end = text.len();
    while let Some((before, tag)) = rest.rsplit_once(':') {
        if tag.is_empty() || !tag.chars().all(is_tag_char) {
            break;
        }
        tags.push(tag.to_string());
        end = before.len();
        rest = before;
    }
    tags.reverse();
    (&text[..end], tags)
}

pub(super) fn is_tag_char(c: char) -> bool {
    is_alnum(c) || matches!(c, '_' | '@' | '#' | '%')
}

/// `SCHEDULED: <2020-01-01> DEADLINE: <2020-01-02>`
fn planning(line: &str) -> Option<Vec<(&'static str, String)>> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    loop {
        let kind = PLANNING.into_iter().find(|k| rest.starts_with(k))?;
        let time = rest[kind.len()..].trim_start();
        let close = match time.as_bytes().first()? {
            b'<' => '>',
            b'[' => ']',
            _ => return None,
        };
        let n = time.find(close)? + 1;
        out.push((kind, time[..n].to_string()));
        rest = &time[n..];
        if rest.is_empty() {
            return Some(out);
        }
        rest = rest.strip_prefix([' ', '\t'])?.trim_start();
    }
}

/// Reads a property drawer at line `i`. A malformed one has no properties.
fn properties(src: &Source, i: usize) -> Option<(Vec<(String, String)>, usize)> {
    let is = |l: &&str, name: &str| l.trim().eq_ignore_ascii_case(name);
    src.lines.get(i).filter(|l| is(l, ":properties:"))?;
    let n = src.lines[i + 1..]
        .iter()
        .take_while(|l| !is_headline(l))
        .position(|l| is(l, ":end:"))?;
    let property = |line: &&str| {
        // Keys may contain colons.
        let line = line[indent(line)..].strip_prefix(':')?;
        let (key, value) = line.split_at(line.find([' ', '\t'])?);
        let key = key.strip_suffix(':')?;
        let valid =
            !key.is_empty() && !is_blank(value);
        valid.then(|| (key.to_string(), trim(value).to_string()))
    };
    let found = src.lines[i + 1..i + 1 + n]
        .iter()
        .map(property)
        .collect::<Option<Vec<_>>>();
    Some((found.unwrap_or_default(), i + n + 2))
}
