//! `panoxide server`: conversions over HTTP or CGI.
//!
//! Each conversion runs in a process of its own, which is killed when it
//! exceeds the time limit and which cannot take the server down.

mod api;
mod params;

use api::{Action, Reply, Request};
use panoxide_core::{Error, Result};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// First argument of the processes that carry out conversions.
pub const WORKER: &str = "--worker";

const USAGE: &str = "  -p NUMBER  --port=NUMBER     port number
  -t NUMBER  --timeout=NUMBER  timeout (seconds)
  -h         --help            help message
  -v         --version         version info
";

struct Settings {
    port: u16,
    timeout: Duration,
}

/// Runs the server, or answers a single request if `cgi`. `program` is the name for the help text.
pub fn run(program: &str, args: &[String], cgi: bool) -> Result<()> {
    if let [flag, job] = args {
        if flag == WORKER {
            return work(job);
        }
    }
    let Some(settings) = parse(program, args)? else { return Ok(()) };
    if cgi {
        answer_cgi(&settings)
    } else {
        listen(&settings)
    }
}

/// Reads the options; `None` if they only ask for information.
fn parse(program: &str, args: &[String]) -> Result<Option<Settings>> {
    const LONG: [(&str, char); 4] = [("port", 'p'), ("timeout", 't'), ("help", 'h'), ("version", 'v')];
    let mut settings = Settings { port: 3030, timeout: Duration::from_secs(2) };
    let mut errors: Vec<String> = Vec::new();
    let mut other: Vec<&str> = Vec::new();
    let mut found: Vec<(char, String)> = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            other.extend(args.by_ref().map(String::as_str));
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v.to_string())));
            let Some((name, option)) = LONG.iter().find(|(l, _)| l.starts_with(name)) else {
                errors.push(format!("Unknown option: --{name}"));
                continue;
            };
            match (matches!(option, 'p' | 't'), value) {
                (true, value) => match value.or_else(|| args.next().cloned()) {
                    Some(v) => found.push((*option, v)),
                    None => errors.push(format!("option `--{name}' requires an argument NUMBER")),
                },
                (false, Some(_)) => errors.push(format!("option `--{name}' doesn't allow an argument")),
                (false, None) => found.push((*option, String::new())),
            }
        } else if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            let mut chars = short.chars();
            while let Some(c) = chars.next() {
                match c {
                    'h' | 'v' => found.push((c, String::new())),
                    'p' | 't' => {
                        let rest = Some(chars.as_str().to_string()).filter(|r| !r.is_empty());
                        chars = "".chars();
                        match rest.or_else(|| args.next().cloned()) {
                            Some(v) => found.push((c, v)),
                            None => errors.push(format!("option `-{c}' requires an argument NUMBER")),
                        }
                    }
                    c => errors.push(format!("Unknown option: -{c}")),
                }
            }
        } else {
            other.push(arg);
        }
    }
    if found.iter().any(|f| f.0 == 'v') {
        print!("{}", crate::info::version(&Default::default()));
        return Ok(None);
    }
    if !errors.is_empty() {
        return Err(Error::Option(format!("{}\nTry --help for more information.", errors.join("\n"))));
    }
    if !other.is_empty() {
        return Err(Error::Option(format!("Unknown arguments: {}", other.join(" "))));
    }
    if found.iter().any(|f| f.0 == 'h') {
        println!("Usage: {program} [OPTION...]\n{USAGE}");
        return Ok(None);
    }
    for (option, value) in found {
        let n: i64 = value.trim().parse().map_err(|_| Error::Option(format!("{value} is not a number")))?;
        if option == 'p' {
            settings.port = u16::try_from(n).map_err(|_| Error::Option(format!("{value} is not a valid port")))?;
        } else {
            settings.timeout = Duration::from_secs(u64::try_from(n).unwrap_or(0));
        }
    }
    Ok(Some(settings))
}

/// Carries out the job whose description is on standard input.
fn work(job: &str) -> Result<()> {
    panoxide_core::time::freeze(0);
    let mut body = Vec::new();
    std::io::stdin().read_to_end(&mut body)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&api::perform(job, &body).to_bytes())?;
    Ok(out.flush()?)
}

/// Has a new process carry out a job.
fn delegate(job: &str, body: &[u8], timeout: Duration) -> Reply {
    let child = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .args(["server", WORKER, job])
            // The result must not depend on the system.
            .env_remove("LANG")
            .env_remove("SOURCE_DATE_EPOCH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    });
    let Ok(mut child) = child else { return Reply::crash() };
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let (done, result) = mpsc::channel();
    std::thread::scope(|s| {
        // Failures to write or read show up as an incomplete reply.
        s.spawn(move || stdin.map(|mut i| i.write_all(body)));
        s.spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.map(|mut o| o.read_to_end(&mut out));
            let _ = done.send(out);
        });
        let reply = match result.recv_timeout(timeout) {
            Ok(out) => Reply::from_bytes(&out).unwrap_or_else(Reply::crash),
            Err(_) => {
                let _ = child.kill();
                Reply::empty(503)
            }
        };
        let _ = child.wait();
        reply
    })
}

/// Limits the number of conversions that run at the same time.
struct Gate {
    free: Mutex<usize>,
    changed: Condvar,
}

impl Gate {
    fn pass<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        while *free == 0 {
            free = self.changed.wait(free).unwrap_or_else(PoisonError::into_inner);
        }
        *free -= 1;
        drop(free);
        let result = f();
        *self.free.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.changed.notify_one();
        result
    }
}

fn listen(settings: &Settings) -> Result<()> {
    println!("Starting server on port {}...", settings.port);
    std::io::stdout().flush()?;
    let server = tiny_http::Server::http(("0.0.0.0", settings.port)).map_err(|e| Error::Io(e.to_string()))?;
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let gate = Gate { free: Mutex::new(workers), changed: Condvar::new() };
    std::thread::scope(|s| {
        for mut request in server.incoming_requests() {
            let gate = &gate;
            s.spawn(move || {
                let reply = answer(&mut request, |job, body| gate.pass(|| delegate(job, body, settings.timeout)));
                let mut response = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
                if let Some(c) = reply.content_type {
                    response.add_header(header("Content-Type", &c));
                }
                // The client may be gone.
                let _ = request.respond(response);
            });
        }
    });
    Ok(())
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name, value).expect("headers of replies are ASCII")
}

fn answer(request: &mut tiny_http::Request, convert: impl Fn(&str, &[u8]) -> Reply) -> Reply {
    let find = |name: &'static str| {
        request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
    };
    let (accept, content_type) = (find("Accept"), find("Content-Type"));
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let method = request.method().to_string();
    let action = api::route(&Request {
        method: &method,
        path,
        query,
        accept: accept.as_deref(),
        content_type: content_type.as_deref(),
    });
    match action {
        Action::Reply(r) => r,
        Action::Convert(job, Some(input)) => convert(job, input.as_bytes()),
        Action::Convert(job, None) => {
            let mut body = Vec::new();
            match request.as_reader().read_to_end(&mut body) {
                Ok(_) => convert(job, &body),
                Err(_) => Reply::empty(400),
            }
        }
    }
}

/// Answers the request described by the environment of a CGI program.
fn answer_cgi(settings: &Settings) -> Result<()> {
    let var = |name| std::env::var(name).ok();
    let timeout = var("PANDOC_SERVER_TIMEOUT").and_then(|t| t.trim().parse().ok()).map(Duration::from_secs);
    let timeout = timeout.unwrap_or(settings.timeout);
    let query = var("QUERY_STRING").unwrap_or_default();
    let action = api::route(&Request {
        method: &var("REQUEST_METHOD").unwrap_or_default(),
        path: &var("PATH_INFO").unwrap_or_default(),
        query: query.strip_prefix('?').unwrap_or(&query),
        accept: var("HTTP_ACCEPT").as_deref(),
        content_type: var("CONTENT_TYPE").as_deref(),
    });
    let mut reply = match action {
        Action::Reply(r) => r,
        Action::Convert(job, Some(input)) => delegate(job, input.as_bytes(), timeout),
        Action::Convert(job, None) => {
            let length = var("CONTENT_LENGTH").and_then(|l| l.trim().parse().ok()).unwrap_or(0);
            let mut body = Vec::new();
            std::io::stdin().take(length).read_to_end(&mut body)?;
            delegate(job, &body, timeout)
        }
    };
    if var("REQUEST_METHOD").as_deref() == Some("HEAD") {
        reply.body.clear();
    }
    let reason = tiny_http::StatusCode(reply.status).default_reason_phrase();
    let content_type = reply.content_type.as_deref().unwrap_or("text/html; charset=utf-8");
    let mut out = std::io::stdout().lock();
    write!(out, "Status: {} {reason}\nContent-Type: {content_type}\n\n", reply.status)?;
    out.write_all(&reply.body)?;
    Ok(out.flush()?)
}
