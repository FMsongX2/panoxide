//! Embedding of images and other media.

use panoxide_core::ast::{Attr, Block, Inline, MathType, Pandoc, Target};
use panoxide_core::media::extension_for_mime;
use panoxide_core::resource::{fetch, FetchError};
use panoxide_core::walk::{map_blocks, map_inlines};
use panoxide_core::{Env, HtmlMathMethod};
use panoxide_html_reader::tags::{self, Tag, Token};
use panoxide_native::value::show_string;
use std::collections::HashMap;

/// Files of a book, collected from the document.
#[derive(Default)]
pub struct Media {
    /// Path below the root of the book, and contents.
    pub files: Vec<(String, Vec<u8>)>,
    paths: HashMap<String, String>,
}

impl Media {
    /// Points everything embeddable in the document at files of the book.
    pub fn embed(&mut self, doc: &mut Pandoc, math: &HtmlMathMethod, env: &mut Env) {
        map_inlines(doc, |i| match i {
            Inline::Image(Attr(_, _, kvs), _, Target(src, _)) => {
                if !kvs.iter().any(|(k, _)| k == "external") {
                    *src = self.link(src, env);
                }
            }
            Inline::Math(kind, tex) => {
                if let HtmlMathMethod::WebTeX(url) = math {
                    let src = self.link(&format!("{url}{}", percent_encode(tex)), env);
                    let class = if matches!(kind, MathType::DisplayMath) { "display" } else { "inline" };
                    let image = Inline::Image(
                        Attr::default(),
                        vec![Inline::Str(std::mem::take(tex))],
                        Target(src, String::new()),
                    );
                    let classes = vec!["math".to_string(), class.to_string()];
                    *i = Inline::Span(Attr(String::new(), classes, Vec::new()), vec![image]);
                }
            }
            Inline::RawInline(f, html) if is_html(f) => self.raw(html, env),
            _ => {}
        });
        map_blocks(doc, |b| {
            if let Block::RawBlock(f, html) = b {
                if is_html(f) {
                    self.raw(html, env);
                }
            }
        });
    }

    /// Source to use in a page for the resource `src`.
    fn link(&mut self, src: &str, env: &mut Env) -> String {
        let path = match self.paths.get(src) {
            Some(path) => path,
            None => match self.add(src, env) {
                Ok(path) => &*self.paths.entry(src.to_string()).or_insert(path),
                Err(e) => {
                    let reason = match &e {
                        FetchError::NotFound(p) => format!("PandocResourceNotFound {}", show_string(p)),
                        FetchError::Http(url, m) => format!("PandocHttpError {} {}", show_string(url), show_string(m)),
                        FetchError::Io(_, m) => m.clone(),
                    };
                    env.warn(format!("Could not fetch resource {src}: {reason}"));
                    src
                }
            },
        };
        format!("../{path}")
    }

    /// Adds a resource under a new name.
    pub fn add(&mut self, src: &str, env: &mut Env) -> Result<String, FetchError> {
        let (contents, mime) = fetch(src, env)?;
        let mime = mime.unwrap_or_default();
        let mime = mime.split(';').next().unwrap_or_default();
        let ext = match extension_for_mime(mime) {
            Some(ext) => format!(".{ext}"),
            None => String::new(),
        };
        let path = format!("media/file{}{ext}", self.files.len());
        self.files.push((path.clone(), contents));
        Ok(path)
    }

    /// Replaces the sources in raw HTML, which is otherwise only normalized.
    fn raw(&mut self, html: &mut String, env: &mut Env) {
        let mut tokens = tags::parse_verbatim(html);
        for Token { tag, .. } in &mut tokens {
            let Tag::Open(name, attrs) = tag else { continue };
            let embedded = matches!(name.as_str(), "img" | "audio" | "video" | "source");
            if !embedded || attrs.iter().any(|(k, _)| k == "data-external") {
                continue;
            }
            let get = |attr: &str| attrs.iter().find(|(k, v)| k == attr && !v.is_empty()).map(|(_, v)| v.clone());
            let found: Vec<(String, String)> = ["src", "poster"]
                .iter()
                .filter_map(|&k| Some((k.to_string(), get(k)?)))
                .map(|(k, src)| (k, self.link(&src, env)))
                .collect();
            attrs.retain(|(k, _)| k != "src" && k != "poster");
            attrs.extend(found);
        }
        *html = tags::render(tokens.iter().map(|t| &t.tag), &["script", "style"]);
    }
}

fn is_html(format: &str) -> bool {
    matches!(format, "html" | "html4" | "html5" | "epub" | "epub2" | "epub3")
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
