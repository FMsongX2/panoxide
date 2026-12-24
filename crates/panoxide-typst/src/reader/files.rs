//! Paths, packages and data files.
//!
//! Ported from typst-hs 0.12 (modules `Typst.Evaluate` and
//! `Typst.Module.Standard`).
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use super::value::{fail, Dict, Fault, Res, Val};
use panoxide_core::yaml::{self, Yaml};
use panoxide_core::Env;
use std::rc::Rc;

pub fn read(core: &Env, path: &str) -> Res<Vec<u8>> {
    core.read_file(path).map_err(|e| {
        if core.sandbox.is_some() {
            return Fault::Resource(format!("File '{path}' not found in resource path"));
        }
        let what = match e.kind() {
            std::io::ErrorKind::NotFound => "does not exist (No such file or directory)".to_string(),
            std::io::ErrorKind::PermissionDenied => "permission denied (Permission denied)".to_string(),
            _ => e.to_string(),
        };
        Fault::Io(format!("{path}: withBinaryFile: {what}"))
    })
}

pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// Removes `.` components and duplicate slashes.
pub fn normalise(p: &str) -> String {
    let abs = p.starts_with('/');
    let parts: Vec<&str> = p.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    let mut out = String::from(if abs { "/" } else { "" });
    out.push_str(&parts.join("/"));
    if parts.is_empty() && !abs {
        out.push('.');
    } else if p.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    out
}

pub fn parent_dir(p: &str) -> String {
    match p.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = p[..i].trim_end_matches('/');
            if d.is_empty() { "/" } else { d }.into()
        }
    }
}

pub fn file_name(p: &str) -> String {
    p.rsplit('/').next().unwrap_or("").into()
}

/// File name without its last extension.
pub fn base_name(p: &str) -> String {
    let f = file_name(p);
    match f.rfind('.') {
        Some(i) => f[..i].into(),
        None => f,
    }
}

fn env_dir(var: &str) -> Res<String> {
    std::env::var(var).or_else(|_| fail(format!("{var} not defined")))
}

/// Entry file of a package such as `@preview/example:0.1.0`.
pub fn package_entry_point(core: &Env, name: &str) -> Res<String> {
    let rest = &name[1..];
    let (namespace, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let (pkg, version) = rest.split_once(':').unwrap_or((rest, ""));
    let (local, cache) = if cfg!(target_os = "macos") {
        let home = env_dir("HOME")?;
        (format!("{home}/Library/Application Support/typst"), format!("{home}/Library/Caches/typst"))
    } else if cfg!(windows) {
        (format!("{}/typst", env_dir("APPDATA")?), format!("{}/typst", env_dir("LOCALAPPDATA")?))
    } else {
        let home = env_dir("HOME")?;
        let xdg = |var: &str, default: &str| std::env::var(var).unwrap_or_else(|_| format!("{home}/{default}"));
        (
            format!("{}/typst", xdg("XDG_DATA_HOME", ".local/share")),
            format!("{}/typst", xdg("XDG_CACHE_HOME", ".cache")),
        )
    };
    let sub = format!("packages/{namespace}/{pkg}/{version}");
    let candidates = [join(&local, &sub), join(&cache, &sub)];
    let Some(dir) = candidates.iter().find(|d| core.read_file(join(d, "typst.toml")).is_ok()) else {
        return fail(format!(
            "Could not find package in local packages or cache. Looked in\n{}\n{}\n\
             Compile with typst compile to bring the package into your local cache.",
            candidates[0], candidates[1]
        ));
    };
    let manifest = String::from_utf8_lossy(&read(core, &join(dir, "typst.toml"))?).into_owned();
    match load_toml(&manifest)? {
        Val::Dict(d) => match d.get("package") {
            Some(Val::Dict(p)) => match p.get("entrypoint") {
                Some(Val::Str(e)) => Ok(join(dir, e)),
                _ => fail("Failure loading typst.toml: no entrypoint"),
            },
            _ => fail("Failure loading typst.toml: no package"),
        },
        _ => fail("Failure loading typst.toml"),
    }
}

/// Closest directory above `entry` with a package manifest.
pub fn package_root(core: &Env, entry: &str) -> Res<String> {
    let mut dir = parent_dir(entry);
    loop {
        if core.read_file(join(&dir, "typst.toml")).is_ok() {
            return Ok(dir);
        }
        let up = parent_dir(&dir);
        if up == dir {
            return fail(format!("Could not find package root for {entry}"));
        }
        dir = up;
    }
}

// ---- data formats ----

fn dict(entries: impl IntoIterator<Item = (String, Val)>) -> Val {
    Val::Dict(Rc::new(entries.into_iter().map(|(k, v)| (k.into(), v)).collect::<Dict>()))
}

fn number(x: f64) -> Val {
    if x.fract() == 0.0 && x.abs() < 1e18 {
        Val::Int(x as i128)
    } else {
        Val::Float(x)
    }
}

pub fn load_json(src: &[u8]) -> Res<Val> {
    fn go(v: serde_json::Value) -> Val {
        use serde_json::Value::*;
        match v {
            Null => Val::None,
            Bool(b) => Val::Bool(b),
            Number(n) => match (n.as_i64(), n.as_u64()) {
                (Some(i), _) => Val::Int(i as i128),
                (_, Some(u)) => Val::Int(u as i128),
                _ => number(n.as_f64().unwrap_or(f64::NAN)),
            },
            String(s) => Val::string(s),
            Array(a) => Val::array(a.into_iter().map(go).collect()),
            Object(o) => {
                let mut entries: Vec<_> = o.into_iter().map(|(k, v)| (k, go(v))).collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                dict(entries)
            }
        }
    }
    match serde_json::from_slice(src) {
        Ok(v) => Ok(go(v)),
        Err(e) => fail(e.to_string()),
    }
}

pub fn load_yaml(src: &str) -> Res<Val> {
    fn go(v: Yaml) -> Val {
        match v {
            Yaml::Null => Val::None,
            Yaml::Bool(b) => Val::Bool(b),
            Yaml::Num(n) => match (n.parse::<i128>(), n.parse::<f64>()) {
                (Ok(i), _) => Val::Int(i),
                (_, Ok(x)) => number(x),
                _ => Val::string(n),
            },
            Yaml::Str(s) => Val::string(s),
            Yaml::Seq(s) => Val::array(s.into_iter().map(go).collect()),
            Yaml::Map(m) => {
                let mut entries: Vec<_> = m.into_iter().map(|(k, v)| (k, go(v))).collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                dict(entries)
            }
        }
    }
    match yaml::parse(src) {
        Ok(p) => Ok(go(p.value)),
        Err(e) => fail(e.to_string()),
    }
}

pub fn load_toml(src: &str) -> Res<Val> {
    fn go(v: toml::Value) -> Val {
        match v {
            toml::Value::String(s) => Val::string(s),
            toml::Value::Integer(i) => Val::Int(i as i128),
            toml::Value::Float(x) => Val::Float(x),
            toml::Value::Boolean(b) => Val::Bool(b),
            toml::Value::Datetime(d) => {
                if d.offset.is_some() {
                    return Val::string(d.to_string());
                }
                let date =
                    d.date.map(|d| super::datetime::days(d.year as i64, d.month as i64, d.day as i64));
                let time = d.time.map(|t| {
                    t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second.unwrap_or(0) as i64
                });
                Val::DateTime(date, time)
            }
            toml::Value::Array(a) => Val::array(a.into_iter().map(go).collect()),
            toml::Value::Table(t) => {
                let mut entries: Vec<_> = t.into_iter().map(|(k, v)| (k, go(v))).collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                dict(entries)
            }
        }
    }
    match src.parse::<toml::Table>() {
        Ok(t) => Ok(go(toml::Value::Table(t))),
        Err(e) => fail(format!("toml errors:\n{e}")),
    }
}

pub fn load_csv(src: &str) -> Res<Val> {
    let mut rows = Vec::new();
    let mut rest = src;
    while !rest.is_empty() {
        let mut row = Vec::new();
        loop {
            let field;
            if let Some(quoted) = rest.strip_prefix('"') {
                let mut s = String::new();
                let mut q = quoted;
                loop {
                    let Some(i) = q.find('"') else { return fail("csv: unterminated quoted field") };
                    s.push_str(&q[..i]);
                    q = &q[i + 1..];
                    match q.strip_prefix('"') {
                        Some(r) => {
                            s.push('"');
                            q = r;
                        }
                        None => break,
                    }
                }
                field = s;
                rest = q;
            } else {
                let end = rest.find([',', '\n', '\r', '"']).unwrap_or(rest.len());
                field = rest[..end].to_string();
                rest = &rest[end..];
            }
            row.push(field);
            match rest.strip_prefix(',') {
                Some(r) => rest = r,
                None => break,
            }
        }
        if !rest.is_empty() {
            let after = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix(['\n', '\r']));
            let Some(r) = after else { return fail("csv: unexpected character after field") };
            rest = r;
        }
        // Blank lines are skipped.
        if row.len() > 1 || !row[0].is_empty() {
            rows.push(Val::array(row.into_iter().map(Val::string).collect()));
        }
    }
    Ok(Val::array(rows))
}

pub fn load_xml(src: &str) -> Res<Val> {
    fn node(n: roxmltree::Node) -> Option<Val> {
        if n.is_text() {
            return n.text().map(Val::from);
        }
        if !n.is_element() {
            return None;
        }
        let mut attrs: Vec<_> = n.attributes().map(|a| (a.name().to_string(), Val::from(a.value()))).collect();
        attrs.sort_by(|a, b| a.0.cmp(&b.0));
        Some(dict([
            ("tag".to_string(), Val::from(n.tag_name().name())),
            ("attrs".to_string(), dict(attrs)),
            ("children".to_string(), Val::array(n.children().filter_map(node).collect())),
        ]))
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    match roxmltree::Document::parse_with_options(src, options) {
        Ok(d) => Ok(Val::array(node(d.root_element()).into_iter().collect())),
        Err(e) => fail(e.to_string()),
    }
}
