//! `--embed-resources`: turns an HTML page into a file without external
//! dependencies by replacing the resources it names with `data:` URIs.

use panoxide_core::media::is_uri;
use panoxide_core::resource::{base64_encode, fetch, FetchError};
use panoxide_core::sha1::sha1_hex;
use panoxide_core::{Env, Result};
use panoxide_html_reader::tags::{parse_verbatim, render, Tag};
use std::collections::HashMap;

type Attrs = Vec<(String, String)>;

pub fn make_self_contained(html: &str, env: &mut Env) -> Result<String> {
    let tags: Vec<Tag> = parse_verbatim(html).into_iter().map(|t| t.tag).collect();
    let mut e = Embedder { env, cache: HashMap::new(), svgs: HashMap::new(), output: Vec::with_capacity(tags.len()) };
    e.convert(tags)?;
    let Embedder { mut output, svgs, .. } = e;
    // Only the last use of an inline SVG contains the drawing, the others refer to it.
    for svg in svgs.into_values() {
        for at in &svg.uses[..svg.uses.len() - 1] {
            output[*at].truncate(1);
            let size = |k: &str| (k.to_string(), "100%".to_string());
            let attrs = vec![("href".into(), format!("#{}", svg.id)), size("width"), size("height")];
            output[*at].extend([Tag::Open("use".into(), attrs), Tag::Close("use".into()), Tag::Close("svg".into())]);
        }
    }
    Ok(render(output.iter().flatten(), &["style", "script"]))
}

struct Svg {
    /// Identifier of the last use.
    id: String,
    /// Positions in the output.
    uses: Vec<usize>,
}

struct Embedder<'a> {
    env: &'a mut Env,
    /// Contents and MIME type by address; `None` if unavailable.
    cache: HashMap<String, Option<(Vec<u8>, String)>>,
    svgs: HashMap<String, Svg>,
    output: Vec<Vec<Tag>>,
}

fn get<'a>(attrs: &'a Attrs, name: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
}

fn contains_ignore_case(s: &[u8], pattern: &[u8]) -> bool {
    s.windows(pattern.len()).any(|w| w.eq_ignore_ascii_case(pattern))
}

impl Embedder<'_> {
    fn convert(&mut self, tags: Vec<Tag>) -> Result<()> {
        let mut it = tags.into_iter().peekable();
        while let Some(tag) = it.next() {
            let (name, attrs) = match tag {
                Tag::Open(n, a) => (n, a),
                other => {
                    self.output.push(vec![other]);
                    continue;
                }
            };
            if get(&attrs, "data-external") == Some("1") {
                self.output.push(vec![Tag::Open(name, attrs)]);
                continue;
            }
            match name.as_str() {
                "style" => {
                    self.output.push(vec![Tag::Open(name, attrs)]);
                    if let Some(Tag::Text(css)) = it.next_if(|t| matches!(t, Tag::Text(_))) {
                        let css = self.css(&css, "");
                        self.output.push(vec![Tag::Text(css)]);
                    }
                }
                "script" => {
                    let empty = matches!(it.peek(), Some(Tag::Close(n)) if n == "script");
                    let out = self.script(attrs, empty);
                    self.output.push(out);
                }
                "link" => {
                    let out = self.link(attrs);
                    if matches!(out[0], Tag::Open(ref n, _) if n == "style") {
                        it.next_if(|t| matches!(t, Tag::Close(n) if n == "link"));
                    }
                    self.output.push(out);
                }
                _ => {
                    let inline = get(&attrs, "class").is_some_and(|c| c.split_whitespace().any(|c| c == "inline-svg"));
                    let out = match get(&attrs, "src") {
                        Some(src) if name == "img" && inline && !src.starts_with("data:") => {
                            let src = src.to_string();
                            self.inline_svg(&src, &attrs)
                        }
                        _ => None,
                    };
                    match out {
                        Some(svg) => {
                            it.next_if(|t| matches!(t, Tag::Close(n) if n == "img"));
                            self.output.push(svg);
                        }
                        None => {
                            let attrs = self.attributes(attrs, &["src", "data-src", "poster", "data-background-image"]);
                            self.output.push(vec![Tag::Open(name, attrs)]);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Replaces the values of the attributes in `names` by data URIs.
    fn attributes(&mut self, mut attrs: Attrs, names: &[&str]) -> Attrs {
        for (k, v) in &mut attrs {
            if names.contains(&k.as_str()) {
                if let Some(uri) = self.data_uri(v) {
                    *v = uri;
                }
            }
        }
        attrs
    }

    fn script(&mut self, attrs: Attrs, empty: bool) -> Vec<Tag> {
        if let Some((data, mime)) = get(&attrs, "src").map(str::to_string).and_then(|s| self.resource(&s)) {
            if empty && mime.starts_with("text/javascript") && !contains_ignore_case(&data, b"</script") {
                if let Ok(code) = String::from_utf8(data) {
                    let kept = attrs.into_iter().filter(|a| a.0 == "type").collect();
                    return vec![Tag::Open("script".into(), kept), Tag::Text(code)];
                }
            }
        }
        vec![Tag::Open("script".into(), self.attributes(attrs, &["src"]))]
    }

    fn link(&mut self, mut attrs: Attrs) -> Vec<Tag> {
        let Some(at) = attrs.iter().position(|a| a.0 == "href") else { return vec![Tag::Open("link".into(), attrs)] };
        let href = attrs[at].1.clone();
        let stylesheet = get(&attrs, "rel").is_some_and(|r| r.split_whitespace().any(|r| r == "stylesheet"));
        if stylesheet && get(&attrs, "media").is_none() {
            if let Some(css) = self.stylesheet(&href).filter(|c| !contains_ignore_case(c.as_bytes(), b"</")) {
                let attrs = vec![("type".into(), "text/css".into())];
                return vec![Tag::Open("style".into(), attrs), Tag::Text(css), Tag::Close("style".into())];
            }
        }
        if let Some(uri) = self.data_uri(&href) {
            attrs.remove(at);
            attrs.insert(0, ("href".into(), uri));
        }
        vec![Tag::Open("link".into(), attrs)]
    }

    /// Contents and type of the resource at `src`. CSS is made self-contained as well.
    fn resource(&mut self, src: &str) -> Option<(Vec<u8>, String)> {
        if src.starts_with('#') || src.starts_with("data:") {
            return None;
        }
        if let Some(known) = self.cache.get(src) {
            return known.clone();
        }
        // Avoids endless recursion of style sheets that import each other.
        self.cache.insert(src.to_string(), None);
        let address =
            if is_uri(src) || src.starts_with("//") { src } else { src.split(['?', '#']).next().unwrap_or(src) };
        let result = match fetch(address, self.env) {
            Ok((data, mime)) => {
                let mime = mime.unwrap_or_else(|| "application/octet-stream".into());
                let data = match std::str::from_utf8(&data) {
                    Ok(css) if mime.starts_with("text/css") => {
                        let css = css.trim_start_matches('\u{feff}').to_string();
                        self.css(&css, directory(src)).into_bytes()
                    }
                    _ => data,
                };
                Some((data, mime))
            }
            Err(e) => {
                let reason = match e {
                    FetchError::Http(_, m) => format!(": {m}"),
                    FetchError::NotFound(_) | FetchError::Io(..) => String::new(),
                };
                let address = if src.starts_with("//") { format!("http:{src}") } else { src.to_string() };
                self.env.warn(format!("Could not fetch resource {address}{reason}"));
                None
            }
        };
        self.cache.insert(src.to_string(), result.clone());
        result
    }

    fn data_uri(&mut self, src: &str) -> Option<String> {
        let (data, mime) = self.resource(src)?;
        Some(data_uri(&mime, &data))
    }

    /// The text of a style sheet with its own resources embedded.
    fn stylesheet(&mut self, src: &str) -> Option<String> {
        let (data, mime) = self.resource(src)?;
        let text = String::from_utf8(data).ok()?;
        Some(if mime.starts_with("text/css") { text } else { self.css(&text, directory(src)) })
    }

    /// Embeds the resources of a style sheet located in `base`. Comments are
    /// removed and runs of white space shortened.
    fn css(&mut self, css: &str, base: &str) -> String {
        let resolve = |url: &str| {
            let relative =
                !base.is_empty() && !is_uri(url) && !url.starts_with(['/', '#']) && !url.starts_with("data:");
            if relative {
                format!("{base}/{url}")
            } else {
                url.to_string()
            }
        };
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(c) = rest.chars().next() {
            if let Some(comment) = rest.strip_prefix("/*") {
                rest = comment.find("*/").map_or("", |i| &comment[i + 2..]);
            } else if c.is_whitespace() {
                out.push(if c == '\n' { '\n' } else { ' ' });
                rest = rest.trim_start();
            } else if let Some((url, after)) = import(rest) {
                match self.stylesheet(&resolve(url)) {
                    Some(text) => out.push_str(&text),
                    None => out.push_str(&rest[..rest.len() - after.len()]),
                }
                rest = after;
            } else if let Some((url, quote, after)) = css_url(rest) {
                out.push_str("url(");
                match self.data_uri(&resolve(url)) {
                    Some(uri) => out.push_str(&uri),
                    None => {
                        out.extend(quote);
                        out.push_str(url);
                        out.extend(quote);
                    }
                }
                out.push(')');
                rest = after;
            } else {
                // Copies up to the next place where one of the above may start.
                let next = rest.char_indices().skip(1).find(|(_, c)| c.is_whitespace() || matches!(c, '/' | '@' | 'u'));
                let end = next.map_or(rest.len(), |n| n.0);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
            }
        }
        out
    }

    /// An `<svg>` element in place of an image, if `src` is an SVG drawing.
    fn inline_svg(&mut self, src: &str, attrs: &Attrs) -> Option<Vec<Tag>> {
        let (data, mime) = self.resource(src)?;
        if !mime.starts_with("image/svg+xml") {
            return None;
        }
        let text = String::from_utf8_lossy(&data);
        let mut tags = parse_verbatim(&text)
            .into_iter()
            .map(|t| t.tag)
            .skip_while(|t| !matches!(t, Tag::Open(n, _) if n == "svg"));
        let Some(Tag::Open(_, own)) = tags.next() else { return None };
        let hash = sha1_hex(&data);
        let id = get(attrs, "id").or(get(&own, "id")).map_or_else(|| format!("svg_{}", &hash[..20]), str::to_string);

        let mut out: Attrs = vec![("role".into(), "img".into())];
        out.extend(get(attrs, "alt").map(|a| ("aria-label".to_string(), a.to_string())));
        out.extend(
            attrs.iter().filter(|a| !["src", "class", "id", "role", "aria-label"].contains(&a.0.as_str())).cloned(),
        );
        for (k, v) in &own {
            let skipped = k.starts_with("xmlns") || ["id", "version", "class"].contains(&k.as_str());
            if !skipped && get(&out, k).is_none() {
                out.push((k.clone(), v.clone()));
            }
        }
        let class = get(attrs, "class").zip(get(&own, "class"));
        out.extend(class.map(|(a, b)| ("class".to_string(), format!("{a} {b}"))));
        // Size and view box determine each other.
        let pixels = |out: &Attrs, k: &str| {
            let v = get(out, k)?;
            let v = v.strip_suffix("px").unwrap_or(v);
            v.parse::<f64>().is_ok().then(|| v.to_string())
        };
        match get(&out, "viewBox").map(str::to_string) {
            None => {
                if let (Some(w), Some(h)) = (pixels(&out, "width"), pixels(&out, "height")) {
                    let own_size = get(&own, "width").is_some_and(|w| w.ends_with("px"))
                        || get(&own, "height").is_some_and(|h| h.ends_with("px"));
                    if !own_size {
                        out.push(("viewBox".into(), format!("0 0 {w} {h}")));
                    }
                }
            }
            Some(b) => {
                let b: Vec<&str> = b.split_whitespace().collect();
                if let [_, _, w, h] = b[..] {
                    let given = (get(attrs, "width").is_some(), get(attrs, "height").is_some());
                    if get(&out, "width").is_none() && !given.1 {
                        out.push(("width".into(), w.into()));
                    }
                    if get(&out, "height").is_none() {
                        out.push(("height".into(), h.into()));
                    }
                }
            }
        }
        let mut svg = vec![];
        let mut with_id = out;
        with_id.insert(0, ("id".into(), id.clone()));
        svg.push(Tag::Open("svg".into(), with_id));
        let mut depth = 1;
        for t in tags {
            match t {
                Tag::Open(n, a) => {
                    depth += usize::from(n == "svg");
                    svg.push(Tag::Open(n, prefix_ids(a, &id)));
                }
                Tag::Close(n) => {
                    depth -= usize::from(n == "svg");
                    svg.push(Tag::Close(n));
                    if depth == 0 {
                        break;
                    }
                }
                Tag::Comment(_) => {}
                Tag::Text(s) => svg.push(Tag::Text(s)),
            }
        }
        let at = self.output.len();
        let known = self.svgs.entry(hash).or_insert_with(|| Svg { id: String::new(), uses: vec![] });
        known.id = id;
        if let Some(previous) = known.uses.last() {
            // The former last use no longer defines the identifier.
            if let Some(Tag::Open(_, a)) = self.output[*previous].first_mut() {
                a.retain(|a| a.0 != "id");
            }
        }
        known.uses.push(at);
        Some(svg)
    }
}

/// Makes the identifiers inside an SVG drawing unique by prefixing them.
fn prefix_ids(mut attrs: Attrs, id: &str) -> Attrs {
    for (k, v) in &mut attrs {
        if k == "id" {
            *v = format!("{id}_{v}");
        } else if let Some(target) = v.strip_prefix('#').filter(|_| k == "href" || k == "xlink:href") {
            *v = format!("#{id}_{target}");
        } else if v.contains("url(#") {
            *v = v.replace("url(#", &format!("url(#{id}_"));
        }
    }
    attrs
}

fn directory(path: &str) -> &str {
    path.split(['?', '#']).next().unwrap_or(path).rsplit_once('/').map_or("", |p| p.0)
}

/// `@import "x";` or `@import url(x);` without media queries: address and rest.
fn import(s: &str) -> Option<(&str, &str)> {
    let s = s.strip_prefix("@import")?.trim_start();
    let (url, rest) = match css_url(s) {
        Some((url, _, rest)) => (url, rest),
        None => {
            let quote = s.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            s[1..].split_once(quote)?
        }
    };
    Some((url, rest.trim_start().strip_prefix(';')?))
}

/// `url(x)`: address, quotation mark and rest.
fn css_url(s: &str) -> Option<(&str, Option<char>, &str)> {
    let s = s.strip_prefix("url(")?.trim_start();
    if let Some(quote) = s.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let (url, rest) = s[1..].split_once(quote)?;
        return Some((url, Some(quote), rest.trim_start().strip_prefix(')')?));
    }
    let (url, rest) = s.split_once(')')?;
    Some((url.trim_end(), None, rest))
}

/// Text is percent-encoded, everything else base64-encoded.
pub fn data_uri(mime: &str, data: &[u8]) -> String {
    if !mime.starts_with("text/") {
        return format!("data:{mime};base64,{}", base64_encode(data));
    }
    let mut out = format!("data:{mime}{},", if mime.contains(';') { "" } else { ";charset=utf-8" });
    for &b in data {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_sheets_are_inlined_with_their_images() {
        let mut env = Env::default();
        env.media.insert("a/s.css", "text/css", b"@import 'u.css';  p { x: url( \"i.png\" ) } /* c */\n".to_vec());
        env.media.insert("a/u.css", "text/css", b"b{}".to_vec());
        env.media.insert("a/i.png", "image/png", b"abc".to_vec());
        let page = "<LINK><link rel=stylesheet href=a/s.css><link media=print rel=stylesheet href=a/u.css><br/>";
        assert_eq!(
            make_self_contained(page, &mut env).unwrap(),
            "<LINK><style type=\"text/css\">b{} p { x: url(data:image/png;base64,YWJj) } \n</style>\
             <link href=\"data:text/css;charset=utf-8,b%7B%7D\" media=\"print\" rel=\"stylesheet\"><br />"
        );
    }
}
