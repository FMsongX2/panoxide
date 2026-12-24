//! `panoxide`: a pandoc-compatible command-line converter.

mod args;
mod convert;
mod defaults;
mod embed;
mod filters;
mod formats;
mod host;
mod http;
mod info;
mod input;
mod json;
mod log;
mod media;
mod opts;
mod pdf;
mod registry;
mod server;
mod syntax;
mod transform;

use panoxide_core::{Env, Error, Result};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().map(|a| a.to_string_lossy().into_owned());
    let program = args.next().unwrap_or_default();
    let argv: Vec<String> = args.collect();
    // Deeply nested documents need more stack than the main thread has.
    let worker = std::thread::Builder::new().stack_size(512 << 20).spawn(move || run(&program, &argv));
    let result = match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => return ExitCode::from(101),
        Err(e) => Err(Error::from(e)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(e.exit_code().clamp(1, 255) as u8)
        }
    }
}

/// What the program does, given by a subcommand or its own name.
enum Mode {
    Convert,
    Lua,
    Server { cgi: bool },
    InstallSyntax,
}

fn run(program: &str, argv: &[String]) -> Result<()> {
    host::register();
    let mut env = Env::default();
    let program = program.rsplit(['/', '\\']).next().unwrap_or_default().trim_end_matches(std::env::consts::EXE_SUFFIX);
    let (mode, args) = match (argv.first().map(String::as_str), program) {
        (Some("lua"), _) => (Mode::Lua, &argv[1..]),
        (Some("install-syntax"), _) => (Mode::InstallSyntax, &argv[1..]),
        (Some("server"), _) => (Mode::Server { cgi: false }, &argv[1..]),
        (_, "pandoc-lua" | "panoxide-lua") => (Mode::Lua, argv),
        (_, "pandoc-server" | "panoxide-server") => (Mode::Server { cgi: false }, argv),
        (_, "pandoc-server.cgi" | "panoxide-server.cgi") => (Mode::Server { cgi: true }, argv),
        _ => (Mode::Convert, argv),
    };
    match mode {
        Mode::Lua => {
            env.resource_path = vec![".".into()];
            env.http = Some(http::get);
            let mut printer = log::Printer::default();
            let result = panoxide_lua::run_interpreter(args, &mut env);
            syntax::warn_missing(&mut env);
            printer.flush(&env);
            return result.map_err(|e| match e {
                Error::Lua(m) => Error::Lua(format!("Error running Lua:\n{m}")),
                e => e,
            });
        }
        Mode::Server { cgi } => return server::run(program, args, cgi),
        Mode::InstallSyntax => return syntax::install(args),
        Mode::Convert => {}
    }
    // Warnings about options are not part of the conversion's log.
    let parsed = args::parse(argv, &mut env);
    log::Printer::default().flush(&env);
    let Some(mut o) = parsed? else { return Ok(()) };
    if o.ignore_args {
        o.inputs = None;
    }
    if o.dump_args {
        println!("{}", o.output.as_deref().unwrap_or("-"));
        o.inputs.iter().flatten().for_each(|i| println!("{i}"));
        return Ok(());
    }
    convert::run(o)
}
