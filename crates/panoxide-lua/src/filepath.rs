//! POSIX file path operations.
//!
//! Behaves like the module System.FilePath.Posix of the Haskell package
//! filepath 1.4 (Copyright Neil Mitchell 2005-2018, BSD-3-Clause), whose
//! documentation defines the results.

fn split_drive(p: &str) -> (&str, &str) {
    let n = p.len() - p.trim_start_matches('/').len();
    p.split_at(n)
}

/// Directory part (with trailing slash) and file name.
fn split_file(p: &str) -> (&str, &str) {
    p.split_at(p.rfind('/').map_or(0, |i| i + 1))
}

fn drop_trailing(p: &str) -> &str {
    if !p.ends_with('/') || split_drive(p).1.is_empty() {
        return p;
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        "/"
    } else {
        t
    }
}

pub fn directory(p: &str) -> String {
    match split_file(p).0 {
        "" => ".".into(),
        d => drop_trailing(d).to_string(),
    }
}

pub fn filename(p: &str) -> &str {
    split_file(p).1
}

pub fn is_absolute(p: &str) -> bool {
    p.starts_with('/')
}

pub fn combine(a: &str, b: &str) -> String {
    if is_absolute(b) || a.is_empty() {
        b.to_string()
    } else if b.is_empty() {
        a.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

pub fn join(parts: &[String]) -> String {
    parts.iter().rev().fold(String::new(), |acc, p| combine(p, &acc))
}

pub fn split_directories(p: &str) -> Vec<String> {
    let (drive, mut rest) = split_drive(p);
    let mut out = Vec::new();
    if !drive.is_empty() {
        out.push(drop_trailing(drive).to_string());
    }
    while !rest.is_empty() {
        let end = rest.find('/').unwrap_or(rest.len());
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start_matches('/');
    }
    out
}

pub fn normalise(p: &str) -> String {
    let (drive, rest) = split_drive(p);
    let is_dir = rest.ends_with('/') || rest.ends_with("/.");
    let body = split_directories(rest).into_iter().filter(|c| c != ".").collect::<Vec<_>>().join("/");
    let mut out = String::from(if drive.is_empty() { "" } else { "/" });
    out.push_str(&body);
    if out.is_empty() {
        out.push('.');
    }
    if is_dir && !out.ends_with('/') {
        out.push('/');
    }
    out
}

pub fn equal(a: &str, b: &str) -> bool {
    drop_trailing(&normalise(a)) == drop_trailing(&normalise(b))
}

pub fn split_extension(p: &str) -> (&str, &str) {
    let start = split_file(p).0.len();
    match p[start..].rfind('.') {
        Some(i) => p.split_at(start + i),
        None => (p, ""),
    }
}

pub fn add_extension(p: &str, ext: &str) -> String {
    match ext.chars().next() {
        None => p.to_string(),
        Some('.') => format!("{p}{ext}"),
        Some(_) => format!("{p}.{ext}"),
    }
}

pub fn split_search_path(p: &str) -> Vec<String> {
    p.split(':').map(|x| if x.is_empty() { "." } else { x }.to_string()).collect()
}

pub fn make_relative(root: &str, path: &str) -> String {
    if equal(root, path) {
        return ".".into();
    }
    if is_absolute(root) != is_absolute(path) {
        return path.to_string();
    }
    let step = |s: &str| -> (String, String) {
        let s = s.trim_start_matches('/');
        let end = s.find('/').unwrap_or(s.len());
        (s[..end].to_string(), s[end..].trim_start_matches('/').to_string())
    };
    let mut x = root.strip_prefix('/').unwrap_or(root).to_string();
    let mut y = path.strip_prefix('/').unwrap_or(path).to_string();
    while !x.is_empty() {
        let (x1, x2) = step(&x);
        let (y1, y2) = step(&y);
        if !equal(&x1, &y1) {
            return path.to_string();
        }
        (x, y) = (x2, y2);
    }
    y.trim_start_matches('/').to_string()
}

/// Like [`make_relative`], but may introduce `..`.
pub fn make_relative_unsafe(root: &str, path: &str) -> String {
    if equal(root, path) {
        return ".".into();
    }
    if split_drive(root).0 != split_drive(path).0 {
        return path.to_string();
    }
    let a = split_directories(&normalise(path));
    let b = split_directories(&normalise(root));
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts = vec!["..".to_string(); b.len() - common];
    parts.extend_from_slice(&a[common..]);
    join(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_filepath_package() {
        assert_eq!(directory("foo"), ".");
        assert_eq!(directory("/foo"), "/");
        assert_eq!(directory("foo//bar"), "foo");
        assert_eq!(normalise("./a//b/./c/"), "a/b/c/");
        assert_eq!(normalise(""), ".");
        assert_eq!(normalise("//a"), "/a");
        assert_eq!(split_directories("/a//b/"), ["/", "a", "b"]);
        assert_eq!(split_extension(".bashrc"), ("", ".bashrc"));
        assert_eq!(split_extension("a.b/c"), ("a.b/c", ""));
        assert_eq!(make_relative("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(make_relative("/a/x", "/a/b"), "/a/b");
        assert_eq!(make_relative_unsafe("/a/x", "/a/b"), "../b");
    }
}
