//! Compresses the bundled syntax definitions into one Rust table.

use flate2::{write::DeflateEncoder, Compression};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let dir = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("syntaxes");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed=build.rs");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "xml"))
        .collect();
    files.sort();
    let mut table = String::from("static BUNDLED: &[(&str, &[u8])] = &[\n");
    for f in files {
        let name = f.file_name().unwrap().to_str().unwrap().to_owned();
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&fs::read(&f).unwrap()).unwrap();
        let packed = out.join(format!("{name}.z"));
        fs::write(&packed, enc.finish().unwrap()).unwrap();
        table.push_str(&format!("    ({name:?}, include_bytes!({:?})),\n", packed.to_str().unwrap()));
    }
    table.push_str("];\n");
    fs::write(out.join("bundled.rs"), table).unwrap();
}
