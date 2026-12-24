//! `--extract-media`: images as files.

use panoxide_ast::*;
use panoxide_core::resource::{fetch, FetchError};
use panoxide_core::walk::map_inlines;
use panoxide_core::{Env, Error, Result};
use std::collections::HashSet;
use std::path::Path;

/// Loads all images of a document into the media bag. Images that cannot be
/// found are replaced by spans with their description.
pub fn fill(mut doc: Pandoc, env: &mut Env) -> Result<Pandoc> {
    let mut failed: HashSet<String> = HashSet::new();
    map_inlines(&mut doc, |i| {
        let Inline::Image(attr, text, target) = i else { return };
        if env.media.get(&target.0).is_some() {
            return;
        }
        if !failed.contains(&target.0) {
            match fetch(&target.0, env) {
                Ok((data, mime)) => {
                    env.media.insert(&target.0, mime.unwrap_or_default(), data);
                    return;
                }
                Err(e) => {
                    env.warn(e.image_warning(env));
                    failed.insert(target.0.clone());
                }
            }
        }
        let Attr(id, mut classes, mut kvs) = std::mem::take(attr);
        classes.splice(0..0, ["image".to_string(), "placeholder".to_string()]);
        let original = [("original-image-src", &target.0), ("original-image-title", &target.1)];
        kvs.splice(0..0, original.map(|(k, v)| (k.to_string(), v.clone())));
        *i = Inline::Span(Attr(id, classes, kvs), std::mem::take(text));
    });
    Ok(doc)
}

/// Writes the media bag to a directory or `.zip` archive and points images to the new files.
pub fn extract(doc: Pandoc, target: &str, env: &mut Env) -> Result<Pandoc> {
    let mut doc = fill(doc, env)?;
    let zip = target.to_lowercase().ends_with(".zip");
    let dir = if zip {
        match target.rsplit_once('/') {
            Some((d, _)) => d,
            None => ".",
        }
    } else {
        target.strip_suffix('/').unwrap_or(target)
    };
    let items: Vec<(String, String)> = env
        .media
        .iter()
        .filter_map(|(k, _)| Some((k.clone(), env.media.output_path(k)?)))
        .collect();
    if zip {
        env.info(format!("Extracting {target}..."));
        let entries = items.iter().filter_map(|(k, name)| Some((name.clone(), env.media.get(k)?.contents.clone())));
        let bytes = panoxide_lua::zip_archive(entries.collect());
        write(target, &bytes)?;
    } else {
        for (key, name) in &items {
            let path = format!("{dir}/{name}");
            env.info(format!("Extracting {path}..."));
            if let Some(item) = env.media.get(key) {
                write(&path, &item.contents)?;
            }
        }
    }
    map_inlines(&mut doc, |i| {
        if let Inline::Image(_, _, t) = i {
            if let Some(name) = env.media.output_path(&t.0) {
                t.0 = format!("{dir}/{name}");
            }
        }
    });
    Ok(doc)
}

/// Writes a file, creating its directory.
fn write(path: &str, data: &[u8]) -> Result<()> {
    if let Some(d) = Path::new(path).parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, data).map_err(|e| crate::input::io_error(path, &e))
}

/// Contents of a resource that must exist.
pub fn require(src: &str, env: &mut Env) -> Result<Vec<u8>> {
    fetch(src, env).map(|r| r.0).map_err(|e| match e {
        FetchError::Io(p, _) => Error::Other(99, format!("File '{p}' not found in resource path")),
        e => e.into(),
    })
}
