//! `panoxide install-syntax`: installs the syntax definitions whose licenses
//! do not allow bundling them, and the warning that points to it.

use crate::opts::Opts;
use crate::{defaults, http};
use panoxide_core::{Env, Error, Result};
use panoxide_highlight::{unbundled_definitions, UnbundledDefinition};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const SOURCE: &str = "https://raw.githubusercontent.com/KDE/syntax-highlighting";
const PARALLEL: usize = 8;
const ATTEMPTS: usize = 3;
const SHOWN_ERRORS: usize = 5;

const USAGE: &str = "\
Usage: panoxide install-syntax [DIR]

Downloads the syntax definitions that panoxide needs for highlighting code but
cannot bundle because of their licenses, from KDE's syntax-highlighting project.

DIR defaults to $PANOXIDE_SYNTAX_DIR or the folder `syntax` in the user data
directory, where panoxide looks for them. $PANOXIDE_SYNTAX_URL names a mirror
of the repository's raw files.
";

/// Adds one warning naming the languages whose definitions were missing.
pub fn warn_missing(env: &mut Env) {
    let missing = panoxide_highlight::take_missing_languages();
    if !missing.is_empty() {
        env.warn(format!("No syntax definition installed for {}; run panoxide install-syntax", missing.join(", ")));
    }
}

/// Runs the subcommand with the arguments after its name.
pub fn install(args: &[String]) -> Result<()> {
    let dir: PathBuf = match args {
        [a] if a == "--help" || a == "-h" => {
            print!("{USAGE}");
            return Ok(());
        }
        [a, ..] if a.starts_with('-') => return Err(Error::Option(format!("Unknown option {a}.\n{USAGE}"))),
        [dir] => dir.into(),
        [] => {
            if let Some(d) = defaults::data_dir(&Opts::default()) {
                panoxide_highlight::set_syntax_directory(&d.join("syntax"));
            }
            panoxide_highlight::syntax_directory()
                .ok_or_else(|| Error::Other(1, "No user data directory; name a directory to install to.".into()))?
        }
        _ => return Err(Error::Option(format!("Too many arguments.\n{USAGE}"))),
    };
    let failed = |e: std::io::Error| Error::Other(1, format!("{}: {e}", dir.display()));
    std::fs::create_dir_all(&dir).map_err(failed)?;

    let all: Vec<_> = unbundled_definitions().collect();
    let mut wanted = Vec::new();
    for d in &all {
        match std::fs::read(dir.join(d.file)) {
            Ok(data) if sha256(&data) == d.sha256 => {}
            Ok(_) => wanted.push(*d),
            Err(e) if e.kind() == ErrorKind::NotFound => wanted.push(*d),
            Err(e) => return Err(failed(e)),
        }
    }
    if wanted.is_empty() {
        println!("All {} syntax definitions are already installed in {}", all.len(), dir.display());
        return Ok(());
    }

    println!("Downloading {} from KDE's syntax-highlighting project.", definitions(wanted.len()));
    println!("They are not covered by panoxide's license. Licenses as stated in the files:");
    let mut licenses: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for d in &wanted {
        licenses.entry(d.license).or_default().push(d.file.trim_end_matches(".xml"));
    }
    for (license, files) in licenses {
        println!("  {license}: {}", files.join(", "));
    }

    let mut errors = Vec::new();
    for (d, data) in wanted.iter().zip(download(&wanted)) {
        if let Err(e) = data.and_then(|data| place(&dir, d.file, &data)) {
            errors.push(format!("{}: {e}", d.file));
        }
    }
    println!("Installed {} in {}", definitions(wanted.len() - errors.len()), dir.display());
    if errors.is_empty() {
        return Ok(());
    }
    let count = errors.len();
    if count > SHOWN_ERRORS {
        errors.truncate(SHOWN_ERRORS);
        errors.push(format!("and {} more", count - SHOWN_ERRORS));
    }
    Err(Error::Other(1, format!("Could not install {}:\n{}", definitions(count), errors.join("\n"))))
}

fn definitions(n: usize) -> String {
    format!("{n} syntax definition{}", if n == 1 { "" } else { "s" })
}

/// Fetches and verifies files, in the order given.
fn download(files: &[UnbundledDefinition]) -> Vec<std::result::Result<Vec<u8>, String>> {
    let base = std::env::var("PANOXIDE_SYNTAX_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| SOURCE.into());
    let next = AtomicUsize::new(0);
    let worker = || {
        let env = Env::default();
        let mut done = Vec::new();
        while let Some(d) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push((d.file, fetch(&base, d, &env)));
        }
        done
    };
    let mut results: BTreeMap<&str, _> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..PARALLEL).map(|_| s.spawn(worker)).collect();
        workers.into_iter().filter_map(|w| w.join().ok()).flatten().collect()
    });
    files.iter().map(|d| results.remove(d.file).unwrap_or_else(|| Err("download aborted".into()))).collect()
}

fn fetch(base: &str, d: &UnbundledDefinition, env: &Env) -> std::result::Result<Vec<u8>, String> {
    let url = format!("{}/{}/data/syntax/{}", base.trim_end_matches('/'), d.revision, d.file);
    let mut result = http::get(&url, env);
    for _ in 1..ATTEMPTS {
        if result.is_ok() {
            break;
        }
        result = http::get(&url, env);
    }
    let (data, _) = result?;
    if sha256(&data) != d.sha256 {
        return Err(format!("{url} does not have the expected checksum"));
    }
    Ok(data)
}

/// Writes a file completely or not at all. A different file of that name is
/// kept as `NAME.orig`, which is not read as a definition.
fn place(dir: &Path, name: &str, data: &[u8]) -> std::result::Result<(), String> {
    let path = dir.join(name);
    let part = dir.join(format!("{name}.part"));
    let write = || {
        std::fs::write(&part, data)?;
        if path.exists() {
            std::fs::rename(&path, dir.join(format!("{name}.orig")))?;
        }
        std::fs::rename(&part, &path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

fn sha256(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("panoxide-syntax-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        place(&dir, "a.xml", b"own").unwrap();
        place(&dir, "a.xml", b"new").unwrap();
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
        assert_eq!((read("a.xml"), read("a.xml.orig")), (b"new".to_vec(), b"own".to_vec()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn checksums() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(unbundled_definitions().count() > 100);
        assert!(unbundled_definitions().all(|d| d.sha256.len() == 64 && d.revision.len() == 40));
    }
}
