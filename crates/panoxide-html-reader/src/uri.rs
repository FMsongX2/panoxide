//! Resolution of relative URI references (RFC 3986, section 5.2).

/// A URI reference split into its components; each keeps its delimiters
/// (`http:`, `//host`, `/path`, `?query`, `#fragment`).
#[derive(Debug, Clone, PartialEq)]
pub struct UriRef<'a> {
    scheme: &'a str,
    authority: &'a str,
    path: &'a str,
    query: &'a str,
    fragment: &'a str,
}

fn valid(s: &str, extra: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if !(b.len() > i + 2 && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit()) {
                return false;
            }
            i += 3;
            continue;
        }
        let c = b[i] as char;
        if !(c.is_ascii_alphanumeric() || "-_.~!$&'()*+,;=:@".contains(c) || extra.contains(c)) {
            return false;
        }
        i += 1;
    }
    true
}

impl<'a> UriRef<'a> {
    /// Parses a URI or relative reference; `None` when it has characters not allowed there.
    pub fn parse(s: &'a str) -> Option<Self> {
        let (rest, fragment) = s.split_at(s.find('#').unwrap_or(s.len()));
        let (rest, query) = rest.split_at(rest.find('?').unwrap_or(rest.len()));
        let colon = rest.find(':').filter(|&n| {
            rest.as_bytes()[0].is_ascii_alphabetic()
                && rest[..n].bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c))
        });
        let (scheme, rest) = rest.split_at(colon.map_or(0, |n| n + 1));
        if scheme.is_empty() && rest.split('/').next().is_some_and(|seg| seg.contains(':')) {
            return None;
        }
        let (authority, path) = match rest.strip_prefix("//") {
            Some(r) => rest.split_at(2 + r.find('/').unwrap_or(r.len())),
            None => ("", rest),
        };
        let ok = valid(authority, "/[]")
            && valid(path, "/")
            && valid(query, "/?")
            && valid(fragment.strip_prefix('#').unwrap_or(""), "/?");
        ok.then_some(UriRef { scheme, authority, path, query, fragment })
    }

    /// Neither scheme nor host is given.
    pub fn is_relative_path(&self) -> bool {
        self.scheme.is_empty() && self.authority.is_empty()
    }

    pub fn path(&self) -> &'a str {
        self.path
    }

    /// The query with its `?`, or an empty string.
    pub fn query(&self) -> &'a str {
        self.query
    }

    /// The fragment without its `#`.
    pub fn fragment(&self) -> Option<&'a str> {
        self.fragment.strip_prefix('#')
    }

    /// Resolves `self` against `base`; a scheme equal to the base's is ignored.
    pub fn resolve(&self, base: &UriRef) -> String {
        let scheme = if self.scheme == base.scheme { "" } else { self.scheme };
        let merged;
        let (scheme, authority, path, query) = if !scheme.is_empty() {
            (scheme, self.authority, self.path, self.query)
        } else if !self.authority.is_empty() {
            (base.scheme, self.authority, self.path, self.query)
        } else if self.path.is_empty() {
            let query = if self.query.is_empty() { base.query } else { self.query };
            return format!("{}{}{}{}{}", base.scheme, base.authority, base.path, query, self.fragment);
        } else if self.path.starts_with('/') {
            (base.scheme, base.authority, self.path, self.query)
        } else {
            merged = if base.path.is_empty() && !base.authority.is_empty() {
                format!("/{}", self.path)
            } else {
                format!("{}{}", &base.path[..base.path.rfind('/').map_or(0, |n| n + 1)], self.path)
            };
            (base.scheme, base.authority, merged.as_str(), self.query)
        };
        format!("{scheme}{authority}{}{query}{}", remove_dots(path), self.fragment)
    }
}

/// Removes `.` and `..` segments.
fn remove_dots(path: &str) -> String {
    let (lead, body) = match path.strip_prefix('/') {
        Some(r) => ("/", r),
        None => ("", path),
    };
    let mut out: Vec<&str> = Vec::new();
    let mut open = false;
    for seg in body.split('/') {
        open = matches!(seg, "." | "..");
        match seg {
            "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    let mut s = format!("{lead}{}", out.join("/"));
    if open && !out.is_empty() {
        s.push('/');
    }
    s
}
