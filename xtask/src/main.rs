//! Differential test runner: compares the `panoxide` binary with the reference `pandoc`.
//!
//! ```text
//! cargo xtask fetch                      # download pandoc's test corpus, the CommonMark spec and syntax definitions
//! cargo xtask test [--suite S] [--filter TEXT] [--from F] [--to T] [--show N] [--jobs N] [--scoreboard]
//! ```
//!
//! Suites: `spec` (CommonMark spec examples), `command` (pandoc's test/command
//! cases), `reader` (reader samples to JSON), `writer` (sample ASTs to every
//! writer, fragment and standalone). A case passes when exit code and output
//! are identical; output from zip-based formats is compared entry by entry.
//! The corpus lives in `target/upstream/` and is never committed.

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const PANDOC_TAG: &str = "3.12.1";
const SPEC_URL: &str = "https://raw.githubusercontent.com/commonmark/commonmark-spec/0.31.2/spec.txt";
const SOURCE_DATE_EPOCH: &str = "1700000000";

#[derive(Clone)]
struct Case {
    id: String,
    suite: &'static str,
    args: Vec<String>,
    stdin: Vec<u8>,
    cwd: PathBuf,
    from: String,
    to: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Status {
    Pass,
    /// Same exit code and output, other messages on standard error.
    Messages,
    Fail,
    Missing,
}

/// Exit code, standard output and standard error of a process.
type Run = (i32, Vec<u8>, Vec<u8>);

struct Outcome {
    case: Case,
    status: Status,
    expected: Run,
    actual: Run,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// The main checkout, so that every git worktree shares one corpus and one reference cache.
static MAIN_CHECKOUT: LazyLock<PathBuf> = LazyLock::new(|| {
    Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(root())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).parent().map(Path::to_path_buf))
        .unwrap_or_else(root)
});

fn upstream() -> PathBuf {
    MAIN_CHECKOUT.join("target/upstream")
}

fn test_dir() -> PathBuf {
    upstream().join(format!("pandoc-{PANDOC_TAG}/test"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fetch") => fetch(),
        Some("test") => test(&args[1..]),
        _ => {
            eprintln!("usage: cargo xtask fetch | cargo xtask test [--suite S] [--filter T] [--from F] [--to T] [--show N] [--scoreboard]");
            std::process::exit(2);
        }
    }
}

fn sh(cmd: &str) {
    let ok = Command::new("sh").arg("-c").arg(cmd).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "command failed: {cmd}");
}

fn fetch() {
    let up = upstream();
    fs::create_dir_all(&up).unwrap();
    if !test_dir().exists() {
        // Only test inputs and the manual are extracted; pandoc's source code is not needed.
        sh(&format!(
            "cd '{}' && curl -sSfL https://github.com/jgm/pandoc/archive/refs/tags/{PANDOC_TAG}.tar.gz -o pandoc.tgz && \
             if tar --version | grep -q GNU; then globs=--wildcards; else globs=; fi && \
             tar xzf pandoc.tgz $globs '*/test/*' '*/MANUAL.txt' '*/COPYRIGHT' && rm pandoc.tgz",
            up.display()
        ));
    }
    let spec = up.join("commonmark-spec-0.31.2.txt");
    if !spec.exists() {
        sh(&format!("curl -sSfL -o '{}' {SPEC_URL}", spec.display()));
    }
    fetch_syntax();
    println!("corpus ready in {}", up.display());
}

/// Installs the syntax definitions that cannot be bundled, unless they are up to date.
fn fetch_syntax() {
    sh(&format!("cd '{}' && cargo build -q --release -p panoxide-cli", root().display()));
    let out = Command::new(panoxide()).arg("install-syntax").arg(syntax_dir()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.starts_with("All ") {
        print!("{text}");
    }
}

fn panoxide() -> PathBuf {
    root().join("target/release/panoxide")
}

/// The binary under the name `pandoc`, the way a drop-in replacement is
/// installed. Messages and completion scripts name the program.
fn panoxide_as_pandoc() -> PathBuf {
    let bin = panoxide();
    #[cfg(unix)]
    {
        let dir = root().join("target/difftest/bin");
        let link = dir.join("pandoc");
        fs::create_dir_all(&dir).unwrap();
        if fs::read_link(&link).ok().as_deref() != Some(bin.as_path()) {
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(&bin, &link).unwrap();
        }
        link
    }
    #[cfg(not(unix))]
    bin
}

fn syntax_dir() -> PathBuf {
    MAIN_CHECKOUT.join("target/syntax")
}

/// pandoc's default data files are GPL and never shipped with panoxide. The
/// tests take them from the reference binary, so that differences in output
/// come from the code and not from different default documents.
fn fetch_data_files() {
    let dir = data_dir();
    fs::create_dir_all(&dir).unwrap();
    for name in ["reference.docx", "reference.odt", "reference.pptx", "epub.css", "dzslides/template.html"] {
        let path = dir.join(name);
        if !path.exists() {
            let out = Command::new("pandoc").args(["--print-default-data-file", name]).output().unwrap();
            assert!(out.status.success(), "pandoc has no data file {name}");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, out.stdout).unwrap();
        }
    }
}

fn data_dir() -> PathBuf {
    upstream().join("data-files")
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn test(args: &[String]) {
    fetch();
    fetch_data_files();
    let suite = flag(args, "--suite").unwrap_or("all");
    let filter = flag(args, "--filter");
    let from = flag(args, "--from");
    let to = flag(args, "--to");
    let show: usize = flag(args, "--show").map(|s| s.parse().unwrap()).unwrap_or(0);
    let scoreboard = args.iter().any(|a| a == "--scoreboard");

    let mut cases = Vec::new();
    if suite == "all" || suite == "spec" {
        cases.extend(spec_cases());
    }
    if suite == "all" || suite == "command" {
        cases.extend(command_cases());
    }
    if suite == "all" || suite == "reader" {
        cases.extend(reader_cases());
    }
    if suite == "all" || suite == "writer" {
        cases.extend(writer_cases());
    }
    cases.retain(|c| {
        filter.is_none_or(|f| c.id.contains(f)) && from.is_none_or(|f| c.from == f) && to.is_none_or(|t| c.to == t)
    });
    let jobs = flag(args, "--jobs").map_or(DEFAULT_JOBS, |j| j.parse().unwrap());
    let outcomes = run_all(&cases, jobs);
    report(&outcomes, show, scoreboard && suite == "all" && filter.is_none() && from.is_none() && to.is_none());
}

// ---------------------------------------------------------------- cases

fn spec_cases() -> Vec<Case> {
    let text = fs::read_to_string(upstream().join("commonmark-spec-0.31.2.txt")).unwrap();
    let fence = "`".repeat(32);
    let mut out = Vec::new();
    let mut lines = text.lines();
    let mut n = 0;
    while let Some(line) = lines.next() {
        if line.starts_with(&fence) && line.ends_with("example") {
            let mut md = String::new();
            for l in lines.by_ref() {
                if l == "." {
                    break;
                }
                md.push_str(&l.replace('\u{2192}', "\t"));
                md.push('\n');
            }
            for l in lines.by_ref() {
                if l.starts_with(&fence) {
                    break;
                }
            }
            n += 1;
            for (to, extra) in [("json", vec![]), ("html", vec!["--wrap=preserve", "--syntax-highlighting=none"])] {
                let mut a = vec!["-f".to_string(), "commonmark".into(), "-t".into(), to.into()];
                a.extend(extra.iter().map(|s| s.to_string()));
                out.push(Case {
                    id: format!("spec/{n}/{to}"),
                    suite: "spec",
                    args: a,
                    stdin: md.clone().into_bytes(),
                    cwd: test_dir(),
                    from: "commonmark".into(),
                    to: to.into(),
                });
            }
        }
    }
    out
}

/// Splits a command line the way a POSIX shell would for simple quoting.
fn shell_split(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for d in chars.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    cur.push(d);
                }
            }
            '"' => {
                in_word = true;
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '\\' => {
                            if let Some(e) = chars.next() {
                                cur.push(e);
                            }
                        }
                        _ => cur.push(d),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(e) = chars.next() {
                    cur.push(e);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

/// Reader and writer names implied by pandoc arguments.
fn formats_of(args: &[String]) -> (String, String) {
    let mut from = None;
    let mut to = None;
    let mut output = None;
    let mut inputs = Vec::new();
    let mut i = 0;
    let base = |s: &str| s.split(['+', '-']).next().unwrap_or(s).to_string();
    while i < args.len() {
        let a = &args[i];
        let next = args.get(i + 1).cloned();
        let take = |v: Option<String>, i: &mut usize| {
            *i += 1;
            v.unwrap_or_default()
        };
        match a.as_str() {
            "-f" | "-r" | "--from" | "--read" => from = Some(base(&take(next, &mut i))),
            "-t" | "-w" | "--to" | "--write" => to = Some(base(&take(next, &mut i))),
            "-o" | "--output" => output = Some(take(next, &mut i)),
            s if s.starts_with("--from=") || s.starts_with("--read=") => {
                from = Some(base(s.split_once('=').unwrap().1))
            }
            s if s.starts_with("--to=") || s.starts_with("--write=") => to = Some(base(s.split_once('=').unwrap().1)),
            s if s.starts_with("-f") && s.len() > 2 && !s.starts_with("--") => from = Some(base(&s[2..])),
            s if s.starts_with("-t") && s.len() > 2 && !s.starts_with("--") => to = Some(base(&s[2..])),
            s if !s.starts_with('-') => inputs.push(s.to_string()),
            _ => {}
        }
        i += 1;
    }
    let ext = |p: &str| -> Option<String> {
        let e = Path::new(p).extension()?.to_str()?.to_string();
        Some(
            match e.as_str() {
                "md" | "markdown" | "txt" => "markdown",
                "html" | "htm" => "html",
                "tex" | "latex" => "latex",
                "native" => "native",
                "json" => "json",
                "docx" => "docx",
                "odt" => "odt",
                "epub" => "epub",
                "rst" => "rst",
                "org" => "org",
                "typ" => "typst",
                "pptx" => "pptx",
                "xlsx" => "xlsx",
                "ipynb" => "ipynb",
                "csv" => "csv",
                "bib" => "biblatex",
                "pdf" => "pdf",
                other => other,
            }
            .to_string(),
        )
    };
    let from = from.or_else(|| inputs.iter().find_map(|i| ext(i))).unwrap_or_else(|| "markdown".into());
    let to = to.or_else(|| output.as_deref().and_then(ext)).unwrap_or_else(|| "html".into());
    (from, to)
}

fn command_cases() -> Vec<Case> {
    let dir = test_dir().join("command");
    let mut files: Vec<_> = fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "md"));
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        let mut n = 0;
        while i < lines.len() {
            let l = lines[i];
            if l.starts_with("```")
                && lines
                    .get(i + 1)
                    .is_some_and(|n| n.trim_start_matches('%').trim_start().starts_with("pandoc") && n.starts_with('%'))
            {
                let fence = l.chars().take_while(|&c| c == '`').count();
                let cmd = lines[i + 1].trim_start_matches('%').trim();
                let mut j = i + 2;
                let mut input = String::new();
                while j < lines.len() && lines[j] != "^D" {
                    input.push_str(lines[j]);
                    input.push('\n');
                    j += 1;
                }
                // Skip the expected output; the reference binary is the judge.
                while j < lines.len()
                    && !(lines[j].starts_with(&"`".repeat(fence)) && lines[j].trim_matches('`').is_empty())
                {
                    j += 1;
                }
                i = j + 1;
                n += 1;
                let words = shell_split(cmd);
                if words.first().map(String::as_str) != Some("pandoc") || cmd.contains('|') || cmd.contains('>') {
                    continue;
                }
                let args: Vec<String> = words[1..].to_vec();
                let (from, to) = formats_of(&args);
                out.push(Case {
                    id: format!("command/{name}/{n}"),
                    suite: "command",
                    args,
                    stdin: input.into_bytes(),
                    cwd: test_dir(),
                    from,
                    to,
                });
                continue;
            }
            i += 1;
        }
    }
    out
}

fn reader_format_for(file: &str) -> Option<&'static str> {
    let stem = file.split("-reader").next()?;
    const KNOWN: &[&str] = &[
        "asciidoc",
        "creole",
        "djot",
        "docbook",
        "dokuwiki",
        "endnotexml",
        "haddock",
        "html",
        "jats",
        "jira",
        "latex",
        "man",
        "mediawiki",
        "opml",
        "pod",
        "rst",
        "textile",
        "tikiwiki",
        "twiki",
        "typst",
        "vimwiki",
    ];
    if file.contains("-reader.") {
        return KNOWN.iter().find(|k| **k == stem).copied();
    }
    None
}

fn reader_cases() -> Vec<Case> {
    let td = test_dir();
    let mut inputs: Vec<(String, String)> = Vec::new();
    for e in fs::read_dir(&td).unwrap().filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".native") {
            continue;
        }
        if let Some(f) = reader_format_for(&name) {
            inputs.push((f.into(), name));
        }
    }
    for f in ["testsuite.txt", "markdown-reader-more.txt", "markdown-citations.txt", "pipe-tables.txt", "tables.txt"] {
        inputs.push(("markdown".into(), f.into()));
    }
    for (f, name) in [
        ("org", "org-select-tags.org"),
        ("t2t", "txt2tags.t2t"),
        ("muse", "muse-reader.muse"),
        ("native", "testsuite.native"),
        ("docbook", "docbook-chapter.docbook"),
        ("docbook", "docbook-xref.docbook"),
    ] {
        if td.join(name).exists() {
            inputs.push((f.into(), name.into()));
        }
    }
    for (dir, fmt, ext) in [
        ("docx", "docx", "docx"),
        ("epub", "epub", "epub"),
        ("odt/odt", "odt", "odt"),
        ("pptx-reader", "pptx", "pptx"),
        ("xlsx-reader", "xlsx", "xlsx"),
        ("ipynb", "ipynb", "ipynb"),
        ("fb2/reader", "fb2", "fb2"),
        ("rtf", "rtf", "rtf"),
        ("org", "org", "org"),
    ] {
        if let Ok(rd) = fs::read_dir(td.join(dir)) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                if p.extension().is_some_and(|x| x == ext) {
                    inputs.push((fmt.into(), format!("{dir}/{}", e.file_name().to_string_lossy())));
                }
            }
        }
    }
    inputs.sort();
    inputs
        .into_iter()
        .map(|(f, file)| Case {
            id: format!("reader/{f}/{file}"),
            suite: "reader",
            args: vec!["-f".into(), f.clone(), "-t".into(), "json".into(), file.clone()],
            stdin: Vec::new(),
            cwd: td.clone(),
            from: f,
            to: "json".into(),
        })
        .collect()
}

const WRITER_SOURCES: &[&str] = &[
    "testsuite.native",
    "tables.native",
    "writers-lang-and-dir.native",
    "markdown-citations.native",
    "pipe-tables.native",
    "html-reader.native",
    "latex-reader.native",
    "rst-reader.native",
];

fn writer_cases() -> Vec<Case> {
    let td = test_dir();
    let writers = pandoc_list("--list-output-formats");
    let mut out = Vec::new();
    for src in WRITER_SOURCES {
        let path = td.join(src);
        if !path.exists() {
            continue;
        }
        // Writers are fed JSON produced by pandoc itself, so they do not depend on the native reader.
        let json = reference(&["-f".into(), "native".into(), "-t".into(), "json".into(), src.to_string()], &[], &td).1;
        for w in &writers {
            if w == "pdf" {
                continue;
            }
            for standalone in [false, true] {
                let mut args = vec!["-f".to_string(), "json".into(), "-t".into(), w.clone()];
                if standalone {
                    args.push("-s".into());
                }
                if ["docx", "odt", "epub", "epub2", "epub3", "pptx"].contains(&w.as_str()) {
                    args.extend(["-o".into(), "-".into()]);
                }
                out.push(Case {
                    id: format!("writer/{w}/{src}{}", if standalone { "/s" } else { "" }),
                    suite: "writer",
                    args,
                    stdin: json.clone(),
                    cwd: td.clone(),
                    from: "json".into(),
                    to: w.clone(),
                });
            }
        }
    }
    out
}

fn pandoc_list(flag: &str) -> Vec<String> {
    let out = Command::new("pandoc").arg(flag).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect()
}

// ---------------------------------------------------------------- running

/// Exit code reported for processes killed after [`TIMEOUT`].
const TIMED_OUT: i32 = -2;
const TIMEOUT: Duration = Duration::from_secs(60);
/// Processes run at the same time unless `--jobs` says otherwise.
const DEFAULT_JOBS: usize = 4;

fn exec(bin: &str, args: &[String], stdin: &[u8], cwd: &Path) -> Run {
    let mut child = match Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH)
        .env("PANOXIDE_DATA_DIR", data_dir())
        // Definitions that cannot be bundled, see fetch_syntax.
        .env("PANOXIDE_SYNTAX_DIR", syntax_dir())
        // Heap limit and a single thread for the reference binary (a GHC program).
        .env("GHCRTS", "-M2g -N1")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return (-1, Vec::new(), Vec::new()),
    };
    let mut sin = child.stdin.take().unwrap();
    let data = stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = sin.write_all(&data);
    });
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let mut stderr = child.stderr.take().unwrap();
    let messages = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stderr.read_to_end(&mut out);
        out
    });
    let start = Instant::now();
    let mut pause = Duration::from_micros(200);
    let code = loop {
        match child.try_wait().unwrap() {
            Some(status) => break status.code().unwrap_or(-1),
            None if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                break TIMED_OUT;
            }
            None => std::thread::sleep(pause),
        }
        pause = (pause * 2).min(Duration::from_millis(10));
    };
    let _ = writer.join();
    (code, reader.join().unwrap(), messages.join().unwrap())
}

static CACHE_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    let v = pandoc_list("--version").first().cloned().unwrap_or_default().replace(' ', "-");
    let d = MAIN_CHECKOUT.join("target/difftest/cache").join(v + "-messages");
    fs::create_dir_all(&d).unwrap();
    d
});

fn reference(args: &[String], stdin: &[u8], cwd: &Path) -> Run {
    let mut h = DefaultHasher::new();
    (args, stdin, cwd).hash(&mut h);
    let path = CACHE_DIR.join(format!("{:016x}", h.finish()));
    if let Ok(b) = fs::read(&path) {
        let code = i32::from_le_bytes(b[..4].try_into().unwrap());
        let n = u64::from_le_bytes(b[4..12].try_into().unwrap()) as usize;
        return (code, b[12..12 + n].to_vec(), b[12 + n..].to_vec());
    }
    let (code, out, err) = exec("pandoc", args, stdin, cwd);
    let mut b = code.to_le_bytes().to_vec();
    b.extend_from_slice(&(out.len() as u64).to_le_bytes());
    b.extend_from_slice(&out);
    b.extend_from_slice(&err);
    // Rename into place: other worktrees may read the same entry concurrently.
    let tmp = path.with_extension(format!("{}-{:?}", std::process::id(), std::thread::current().id()));
    fs::write(&tmp, b).unwrap();
    fs::rename(&tmp, &path).unwrap();
    (code, out, err)
}

fn zip_entries(bytes: &[u8]) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut m = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).ok()?;
        let mut v = Vec::new();
        f.read_to_end(&mut v).ok()?;
        m.insert(f.name().to_string(), mask_uuids(v));
    }
    Some(m)
}

/// Replaces random (version 4) UUIDs, which pandoc puts into EPUB and ipynb files, by zeros.
fn mask_uuids(mut v: Vec<u8>) -> Vec<u8> {
    const LEN: usize = 36;
    let is_uuid = |w: &[u8]| {
        w.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            14 => *b == b'4',
            _ => b.is_ascii_hexdigit(),
        })
    };
    let mut i = 0;
    while i + LEN <= v.len() {
        if is_uuid(&v[i..i + LEN]) {
            v[i..i + LEN].fill(b'0');
            i += LEN;
        } else {
            i += 1;
        }
    }
    v
}

fn equivalent(case: &Case, e: &Run, a: &Run) -> bool {
    if e.0 != a.0 {
        return false;
    }
    if e.1 == a.1 {
        return true;
    }
    if case.to == "ipynb" {
        return mask_uuids(e.1.clone()) == mask_uuids(a.1.clone());
    }
    if e.1.starts_with(b"PK") {
        return zip_entries(&e.1).is_some() && zip_entries(&e.1) == zip_entries(&a.1);
    }
    false
}

fn run_all(cases: &[Case], jobs: usize) -> Vec<Outcome> {
    let bin = panoxide_as_pandoc().to_string_lossy().to_string();
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(c) = cases.get(i) else { break };
                let expected = reference(&c.args, &c.stdin, &c.cwd);
                let actual = exec(&bin, &c.args, &c.stdin, &c.cwd);
                let status = if equivalent(c, &expected, &actual) {
                    if expected.2 == actual.2 {
                        Status::Pass
                    } else {
                        Status::Messages
                    }
                } else if actual.0 == 99 {
                    Status::Missing
                } else {
                    Status::Fail
                };
                results.lock().unwrap().push(Outcome { case: c.clone(), status, expected, actual });
            });
        }
    });
    let mut r = results.into_inner().unwrap();
    r.sort_by(|a, b| a.case.id.cmp(&b.case.id));
    r
}

// ---------------------------------------------------------------- reporting

/// Cases that differ on purpose: shell completion scripts name the program.
const INTENDED: &[&str] = &["command/completion/1", "command/completion/2", "command/completion/3"];

#[derive(Default, Clone, Copy)]
struct Tally {
    pass: usize,
    fail: usize,
    missing: usize,
}

impl Tally {
    fn add(&mut self, s: Status) {
        match s {
            Status::Pass => self.pass += 1,
            Status::Fail | Status::Messages => self.fail += 1,
            Status::Missing => self.missing += 1,
        }
    }
    fn total(&self) -> usize {
        self.pass + self.fail + self.missing
    }
    fn pct(&self) -> f64 {
        100.0 * self.pass as f64 / self.total().max(1) as f64
    }
}

fn snippet(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let s: String = s.chars().take(1500).collect();
    s
}

fn report(outcomes: &[Outcome], show: usize, scoreboard: bool) {
    let mut suites: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut readers: BTreeMap<String, Tally> = BTreeMap::new();
    let mut writers: BTreeMap<String, Tally> = BTreeMap::new();
    let mut total = Tally::default();
    for o in outcomes {
        suites.entry(o.case.suite).or_default().add(o.status);
        total.add(o.status);
        // Reader cases are attributed to the reader, writer cases to the writer; others to both.
        if o.case.suite != "writer" {
            readers.entry(o.case.from.clone()).or_default().add(o.status);
        }
        if o.case.suite != "reader" {
            writers.entry(o.case.to.clone()).or_default().add(o.status);
        }
    }
    let mut md = String::new();
    md.push_str(&format!(
        "# panoxide scoreboard\n\nIdentical to pandoc {PANDOC_TAG}: **{}/{} cases ({:.1}%)**. Missing = format or option not implemented yet; fail = implemented but output differs.\n\n",
        total.pass,
        total.total(),
        total.pct()
    ));
    let intended =
        outcomes.iter().filter(|o| o.status == Status::Fail && INTENDED.contains(&o.case.id.as_str())).count();
    if intended > 0 {
        md.push_str(&format!(
            "{intended} of the {} failures are intended: shell completion scripts name the program.\n\n",
            total.fail
        ));
    }
    md.push_str("| Suite | Pass | Fail | Missing | Total | % |\n|---|---:|---:|---:|---:|---:|\n");
    for (s, t) in &suites {
        md.push_str(&format!("| {s} | {} | {} | {} | {} | {:.1} |\n", t.pass, t.fail, t.missing, t.total(), t.pct()));
    }
    for (title, map) in [("Readers", &readers), ("Writers", &writers)] {
        md.push_str(&format!(
            "\n## {title}\n\n| Format | Pass | Fail | Missing | Total | % |\n|---|---:|---:|---:|---:|---:|\n"
        ));
        let mut rows: Vec<_> = map.iter().collect();
        rows.sort_by(|a, b| b.1.total().cmp(&a.1.total()).then(a.0.cmp(b.0)));
        for (f, t) in rows {
            md.push_str(&format!(
                "| {f} | {} | {} | {} | {} | {:.1} |\n",
                t.pass,
                t.fail,
                t.missing,
                t.total(),
                t.pct()
            ));
        }
    }
    let dir = root().join("target/difftest");
    fs::create_dir_all(&dir).unwrap();
    let mut failures = String::new();
    for o in outcomes.iter().filter(|o| o.status == Status::Fail) {
        failures.push_str(&format!(
            "\n### {}\n\n`pandoc {}`\n\ninput:\n```\n{}\n```\nexpected (exit {}):\n```\n{}\n```\nactual (exit {}):\n```\n{}\n```\n",
            o.case.id,
            o.case.args.join(" "),
            snippet(&o.case.stdin),
            o.expected.0,
            snippet(&o.expected.1),
            o.actual.0,
            snippet(&o.actual.1)
        ));
    }
    let mut messages = String::new();
    for o in outcomes.iter().filter(|o| o.status == Status::Messages) {
        messages.push_str(&format!(
            "\n### {}\n\n`pandoc {}`\n\ninput:\n```\n{}\n```\nexpected (exit {}):\n```\n{}\n```\nactual:\n```\n{}\n```\n",
            o.case.id,
            o.case.args.join(" "),
            snippet(&o.case.stdin),
            o.expected.0,
            snippet(&o.expected.2),
            snippet(&o.actual.2)
        ));
    }
    fs::write(dir.join("messages.md"), messages).unwrap();
    fs::write(dir.join("failures.md"), failures).unwrap();
    let list: Vec<String> = outcomes.iter().map(|o| format!("{:?}\t{}", o.status, o.case.id)).collect();
    fs::write(dir.join("results.tsv"), list.join("\n") + "\n").unwrap();
    fs::write(dir.join("scoreboard.md"), &md).unwrap();
    if scoreboard {
        fs::write(root().join("SCOREBOARD.md"), &md).unwrap();
    }

    for o in outcomes.iter().filter(|o| o.status == Status::Fail).take(show) {
        println!(
            "\n--- {}  (pandoc {})\nexpected (exit {}):\n{}\nactual (exit {}):\n{}",
            o.case.id,
            o.case.args.join(" "),
            o.expected.0,
            snippet(&o.expected.1),
            o.actual.0,
            snippet(&o.actual.1)
        );
    }
    for (s, t) in &suites {
        println!("{s:>8}: {:>5} pass {:>5} fail {:>5} missing  ({:.1}%)", t.pass, t.fail, t.missing, t.pct());
    }
    println!(
        "   total: {}/{} ({:.1}%) identical to pandoc {PANDOC_TAG}; details in target/difftest/",
        total.pass,
        total.total(),
        total.pct()
    );
    if intended > 0 {
        println!("          {intended} of the {} failures are intended", total.fail);
    }
}
