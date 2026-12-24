// Ported from unicode-collation 0.1.3.7 (Haskell), module Text.Collate.Lang.
// Copyright (c) 2021, John MacFarlane. BSD-2-Clause; see licenses/unicode-collation.txt.

//! BCP 47 language tags.

/// Extension singleton and its keywords.
pub type LangExtension = (String, Vec<(String, String)>);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Lang {
    pub language: String,
    pub script: Option<String>,
    pub region: Option<String>,
    pub variants: Vec<String>,
    pub extensions: Vec<LangExtension>,
    pub private_use: Vec<String>,
}

impl Lang {
    pub fn new(language: &str, region: Option<&str>) -> Self {
        Lang { language: language.into(), region: region.map(Into::into), ..Default::default() }
    }

    /// Value of a keyword of the `u` (Unicode locale) extension.
    pub fn unicode_keyword(&self, key: &str) -> Option<&str> {
        let (_, kws) = self.extensions.iter().find(|(c, _)| c == "u")?;
        kws.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Parses a tag; anything after the last recognized subtag is ignored.
    pub fn parse(tag: &str) -> Option<Lang> {
        let tag = tag.split(char::is_whitespace).next().unwrap_or("");
        let toks: Vec<&str> = tag.split(['-', '_']).collect();
        let mut p = Toks { toks: &toks, pos: 0 };
        let language = match p.take(|t| alpha(t, 2, 3)) {
            Some(base) => {
                let mut l = base.to_ascii_lowercase();
                for _ in 0..3 {
                    match p.take(|t| alpha(t, 3, 3)) {
                        Some(e) => {
                            l.push('-');
                            l.push_str(&e.to_ascii_lowercase());
                        }
                        None => break,
                    }
                }
                l
            }
            None => p.take(|t| alpha(t, 4, 8))?.to_ascii_lowercase(),
        };
        let script = p.take(|t| alpha(t, 4, 4)).map(|s| {
            let s = s.to_ascii_lowercase();
            s[..1].to_ascii_uppercase() + &s[1..]
        });
        let region = p
            .take(|t| alpha(t, 2, 2) || (t.len() == 3 && t.bytes().all(|b| b.is_ascii_digit())))
            .map(|r| r.to_ascii_uppercase());
        let mut variants = Vec::new();
        while let Some(v) =
            p.take(|t| alnum(t, 5, 8) || (alnum(t, 4, 4) && t.as_bytes()[0].is_ascii_digit()))
        {
            variants.push(v.to_ascii_lowercase());
        }
        let mut extensions = Vec::new();
        while let Some(c) = p.take(|t| alnum(t, 1, 1)) {
            let mut kws = Vec::new();
            while let Some(a) = p.take(|t| alnum(t, 3, 8)) {
                kws.push((a.to_ascii_lowercase(), String::new()));
            }
            while let Some(k) = p.take(|t| alpha(t, 2, 2)) {
                let mut types = Vec::new();
                while let Some(t) = p.take(|t| alnum(t, 3, 8)) {
                    types.push(t);
                }
                kws.push((k.to_string(), types.join("-")));
            }
            extensions.push((c.to_ascii_lowercase(), kws));
        }
        Some(Lang { language, script, region, variants, extensions, private_use: Vec::new() })
    }

    /// Best match in an association list, preferring exact script and region.
    pub fn lookup<'a, T>(&self, table: &'a [(Lang, T)]) -> Option<&'a (Lang, T)> {
        fn maybe_match(l: Option<&str>, wanted: Option<&str>) -> Option<bool> {
            match (l, wanted) {
                (None, None) => Some(true),
                (None, Some(_)) => Some(false),
                (Some(x), Some(y)) if x == y => Some(true),
                _ => None,
            }
        }
        let mut best = None;
        for entry in table {
            let l = &entry.0;
            if l.language != self.language {
                continue;
            }
            let score = (|| {
                Some((
                    maybe_match(l.script.as_deref(), self.script.as_deref())?,
                    maybe_match(l.region.as_deref(), self.region.as_deref())?,
                    maybe_match(l.unicode_keyword("co"), self.unicode_keyword("co"))?,
                ))
            })();
            if let Some(s) = score {
                if best.is_none_or(|(b, _)| s > b) {
                    best = Some((s, entry));
                }
            }
        }
        best.map(|(_, e)| e)
    }
}

impl std::fmt::Display for Lang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.language)?;
        for part in self.script.iter().chain(&self.region).chain(&self.variants) {
            write!(f, "-{part}")?;
        }
        for (c, kws) in &self.extensions {
            write!(f, "-{c}")?;
            for (k, v) in kws {
                write!(f, "-{k}")?;
                if !v.is_empty() {
                    write!(f, "-{v}")?;
                }
            }
        }
        if !self.private_use.is_empty() {
            write!(f, "-x-{}", self.private_use.join("-"))?;
        }
        Ok(())
    }
}

struct Toks<'a> {
    toks: &'a [&'a str],
    pos: usize,
}

impl<'a> Toks<'a> {
    fn take(&mut self, f: impl Fn(&str) -> bool) -> Option<&'a str> {
        let t = *self.toks.get(self.pos)?;
        f(t).then(|| {
            self.pos += 1;
            t
        })
    }
}

fn alpha(t: &str, lo: usize, hi: usize) -> bool {
    (lo..=hi).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphabetic())
}

fn alnum(t: &str, lo: usize, hi: usize) -> bool {
    (lo..=hi).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric())
}
