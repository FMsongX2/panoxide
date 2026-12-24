//! The endpoints of the server and the conversions behind them.

use super::params::Params;
use crate::{convert, log};
use panoxide_core::format_data::REFERENCE_PANDOC_VERSION;
use panoxide_core::resource::base64_encode;
use panoxide_core::*;
use panoxide_data::json::{self, Decoded, Json};

const OCTETS: &str = "application/octet-stream";
const TEXT: &str = "text/plain;charset=utf-8";
const JSON: &str = "application/json;charset=utf-8";

pub struct Request<'a> {
    pub method: &'a str,
    /// Without the query.
    pub path: &'a str,
    pub query: &'a str,
    pub accept: Option<&'a str>,
    pub content_type: Option<&'a str>,
}

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn empty(status: u16) -> Reply {
        Reply { status, content_type: None, body: Vec::new() }
    }

    fn error(status: u16, message: impl Into<String>) -> Reply {
        Reply { body: message.into().into_bytes(), ..Reply::empty(status) }
    }

    fn ok(content_type: &str, body: impl Into<Vec<u8>>) -> Reply {
        Reply { status: 200, content_type: Some(content_type.into()), body: body.into() }
    }

    /// The reply to a request whose handling crashed.
    pub fn crash() -> Reply {
        Reply {
            status: 500,
            content_type: Some("text/plain; charset=utf-8".into()),
            body: b"Something went wrong".into(),
        }
    }

    /// The form in which a worker process hands a reply to the server.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = format!("{} {}\n", self.status, self.content_type.as_deref().unwrap_or("")).into_bytes();
        out.extend(&self.body);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Reply> {
        let end = bytes.iter().position(|&b| b == b'\n')?;
        let (status, content_type) = std::str::from_utf8(&bytes[..end]).ok()?.split_once(' ')?;
        Some(Reply {
            status: status.parse().ok()?,
            content_type: Some(content_type.to_string()).filter(|c| !c.is_empty()),
            body: bytes[end + 1..].to_vec(),
        })
    }
}

/// What to do about a request.
#[derive(Debug, PartialEq)]
pub enum Action {
    Reply(Reply),
    /// Run a conversion job with the body of the request, or with other input.
    Convert(&'static str, Option<String>),
}

/// Decides everything that does not need a conversion.
pub fn route(r: &Request) -> Action {
    let status = |s| Action::Reply(Reply::empty(s));
    let path = decode(&r.path.replace('+', "%2B"));
    let path = path.strip_prefix('/').unwrap_or(&path);
    let name = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    let (post, offers): (bool, &[(&str, &'static str)]) = match name {
        "" => (true, &[(OCTETS, "octets"), (TEXT, "text"), (JSON, "json")]),
        "batch" => (true, &[(JSON, "batch")]),
        "babelmark" => (false, &[(JSON, "babelmark")]),
        "version" => (false, &[(TEXT, ""), (JSON, "")]),
        _ => return status(404),
    };
    if (post && r.method != "POST") || (!post && !matches!(r.method, "GET" | "HEAD")) {
        return status(405);
    }
    let Some(&(content_type, job)) = accepted(r.accept, offers) else { return status(406) };
    if post {
        let kind = r.content_type.unwrap_or(OCTETS).split(';').next().unwrap_or_default();
        if kind.trim().eq_ignore_ascii_case("application/json") {
            return Action::Convert(job, None);
        }
        // Each content type offered counts as a resource, and this is the more important error.
        let all_accepted = offers.iter().all(|o| accepted(r.accept, std::slice::from_ref(o)).is_some());
        return status(if all_accepted { 415 } else { 406 });
    }
    if name == "version" {
        let quote = if content_type == JSON { "\"" } else { "" };
        return Action::Reply(Reply::ok(content_type, format!("{quote}{REFERENCE_PANDOC_VERSION}{quote}")));
    }
    match babelmark(r.query) {
        Some(params) => Action::Convert(job, Some(params)),
        None => Action::Reply(Reply::error(400, "Query parameter text is required")),
    }
}

/// The first offer that an `Accept` header allows. A malformed header allows nothing.
fn accepted<'a, T>(header: Option<&str>, offers: &'a [(&str, T)]) -> Option<&'a (&'a str, T)> {
    let parts = |s: &str| -> Option<(String, String, Vec<String>)> {
        let mut parts = s.split(';').map(|p| p.trim().to_ascii_lowercase());
        let (main, sub) = parts.next()?.split_once('/').map(|(a, b)| (a.to_string(), b.to_string()))?;
        let valid = !main.is_empty() && !sub.is_empty() && (main != "*" || sub == "*");
        valid.then(|| (main, sub, parts.collect()))
    };
    let ranges = header.unwrap_or("*/*").split(',').map(parts).collect::<Option<Vec<_>>>()?;
    offers.iter().find(|(offer, _)| {
        let Some((main, sub, params)) = parts(offer) else { return false };
        ranges.iter().any(|(m, s, p)| {
            let allows = |p: &String| match p.strip_prefix("q=") {
                Some(q) => q.parse::<f64>().is_ok_and(|q| q > 0.0),
                None => params.contains(p),
            };
            (m == "*" || (*m == main && (s == "*" || *s == sub))) && p.iter().all(allows)
        })
    })
}

/// The job described by the query of `/babelmark`; `None` without a text.
fn babelmark(query: &str) -> Option<String> {
    let find = |name: &str| {
        let mut items = query.split('&').map(|p| p.split_once('=').map_or((p, None), |(k, v)| (k, Some(v))));
        items.find(|(k, _)| decode(k) == name).map(|(_, v)| v.map(decode))
    };
    let mut params = json::Object::from([("text".to_string(), Json::String(find("text")??))]);
    for key in ["from", "to"] {
        if let Some(Some(v)) = find(key) {
            params.insert(key.into(), Json::String(v));
        }
    }
    let standalone = find("standalone").is_some_and(|v| matches!(v.as_deref(), None | Some("" | "1" | "true")));
    params.insert("standalone".into(), Json::Bool(standalone));
    Some(Json::Object(params).encode())
}

/// Resolves `+` and `%XX` in a query.
fn decode(s: &str) -> String {
    String::from_utf8_lossy(&resource::percent_decode_bytes(&s.replace('+', " "))).into_owned()
}

/// The result of a conversion.
struct Converted {
    output: Output,
    messages: Vec<(&'static str, String)>,
}

/// Runs a conversion job in this process.
pub fn perform(job: &str, body: &[u8]) -> Reply {
    let bad = |m: String| Reply::error(400, m);
    let value = match json::parse(&String::from_utf8_lossy(body)) {
        Ok((v, true)) if std::str::from_utf8(body).is_ok() => v,
        Ok((_, false)) => return bad("Trailing garbage".into()),
        Ok(_) => return bad("Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream".into()),
        Err(m) => return bad(m),
    };
    if job == "batch" {
        let all: Decoded<Vec<Params>> = value.to_list(Params::from_json);
        return match all {
            Ok(all) => {
                let items: Vec<String> = all.iter().map(|p| describe(convert(p))).collect();
                Reply::ok(JSON, format!("[{}]", items.join(",")))
            }
            Err(e) => bad(e.describe()),
        };
    }
    let params = match Params::from_json(&value) {
        Ok(p) => p,
        Err(e) => return bad(e.describe()),
    };
    let result = convert(&params);
    if job == "json" {
        return Reply::ok(JSON, describe(result));
    }
    match (job, result) {
        (_, Err(e)) => Reply::error(500, e.to_string()),
        ("octets", Ok(Converted { output: Output::Bytes(b), .. })) => Reply::ok(OCTETS, b),
        ("octets", Ok(c)) => Reply::ok(OCTETS, text(c.output).0),
        ("babelmark", Ok(c)) => {
            Reply::ok(JSON, format!(r#"{{"html":{},"version":"{REFERENCE_PANDOC_VERSION}"}}"#, quote(text(c.output).0)))
        }
        (_, Ok(c)) => Reply::ok(TEXT, text(c.output).0),
    }
}

/// Output as text, and whether it is base64.
fn text(output: Output) -> (String, bool) {
    match output {
        Output::Text(s) => (s, false),
        Output::Bytes(b) => (base64_encode(&b), true),
    }
}

fn quote(s: String) -> String {
    Json::String(s).encode()
}

/// The JSON form of a result.
fn describe(result: Result<Converted>) -> String {
    let c = match result {
        Ok(c) => c,
        Err(e) => return format!(r#"{{"error":{}}}"#, quote(e.to_string())),
    };
    let (output, base64) = text(c.output);
    let message = |(verbosity, m)| format!(r#"{{"verbosity":"{verbosity}","message":{}}}"#, quote(m));
    let messages: Vec<String> = c.messages.into_iter().map(message).collect();
    format!(r#"{{"output":{},"base64":{base64},"messages":[{}]}}"#, quote(output), messages.join(","))
}

/// Converts without access to files or the network.
fn convert(p: &Params) -> Result<Converted> {
    let o = &p.opts;
    let mut env = Env { sandbox: Some(p.files.clone()), ..Default::default() };
    let reader = convert::Format::known(o.from.as_deref().unwrap_or("markdown"), true)?;
    let writer = convert::Format::known(o.to.as_deref().unwrap_or("html"), false)?;
    let ropts = convert::reader_options(o, &reader, &mut env)?;
    let mut wopts = convert::basic_writer_options(o, &writer, &mut env)?;
    if o.standalone {
        (wopts.template, wopts.template_path) = match &o.template {
            Some(t) => (Some(t.clone()), Some(format!("custom.{}", writer.name()))),
            None => convert::default_template(&writer, &mut env)?,
        };
    }
    wopts.variables = o.variables.clone();
    // The option holds the metadata itself, not the name of a file.
    if let (Some(xml), Some(files)) = (o.epub_metadata.clone(), &mut env.sandbox) {
        let name = "\0epub-metadata";
        files.insert(name.into(), xml.into_bytes());
        wopts.epub_metadata = Some(name.into());
    }
    wopts.epub_cover_image = None;
    if let Some(t) = &wopts.template {
        let read = |name: &str| String::from_utf8(env.read_file(name).ok()?).ok();
        let path = wopts.template_path.as_deref().unwrap_or_default();
        for (name, _) in panoxide_template::partials(path, t, None, &read)? {
            env.info(format!("Loaded {name} from {name}"));
        }
    }

    let input = if convert::BINARY_READERS.contains(&reader.name()) {
        Input::Bytes(super::params::decode_base64(&p.text))
    } else {
        Input::Text(p.text.replace('\r', ""))
    };
    let mut doc = convert::known_reader(&reader)?(&input, &ropts, &mut env)?;
    convert::drop_comments(&ropts, &mut doc);
    doc.meta.extend(o.metadata.clone());
    convert::add_citation_metadata(o, &mut doc.meta);
    if p.citeproc {
        panoxide_citeproc::process_citations(&mut doc, &mut env)?;
    }
    convert::transform(o, &ropts, writer.name(), &mut doc);
    let mut output = convert::known_writer(&writer)?(&doc, &wopts, &mut env)?;
    if let Output::Text(s) = output {
        let s = panoxide_lua::writer_text(s, &doc, &wopts);
        let embed = o.embed_resources && convert::HTML_FORMATS.contains(&writer.name());
        output = Output::Text(if embed { crate::embed::make_self_contained(&s, &mut env)? } else { s });
    }
    Ok(Converted { output, messages: log::messages(&env) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(method: &'a str, path: &'a str, accept: Option<&'a str>) -> Request<'a> {
        Request { method, path, query: "", accept, content_type: Some("application/json; charset=utf-8") }
    }

    #[test]
    fn requests_are_checked_before_conversion() {
        let status = |r: &Request| match route(r) {
            Action::Reply(r) => r.status,
            Action::Convert(..) => 0,
        };
        assert_eq!(route(&request("POST", "/", None)), Action::Convert("octets", None));
        assert_eq!(
            route(&request("POST", "/", Some("text/plain;q=0.1, application/json"))),
            Action::Convert("text", None)
        );
        assert_eq!(status(&request("GET", "/foo", Some("x"))), 404);
        assert_eq!(status(&request("GET", "/", Some("x"))), 405);
        for accept in ["text/html", "foo, application/json", "application/json;q=0", "text/plain;charset=latin1"] {
            assert_eq!(status(&request("POST", "/", Some(accept))), 406, "{accept}");
        }
        assert_eq!(status(&Request { content_type: None, ..request("POST", "/batch", None) }), 415);
        assert_eq!(status(&request("GET", "/version/", Some("text/*"))), 200);
        assert_eq!(status(&request("GET", "/babelmark", None)), 400);
    }

    #[test]
    fn conversions_see_only_the_given_files() {
        let run = |job, body: &str| String::from_utf8(perform(job, body.as_bytes()).body).unwrap();
        assert_eq!(run("octets", r#"{"text":"*a*"}"#), "<p><em>a</em></p>");
        assert_eq!(run("batch", r#"[{"text":"a"}]"#), r#"[{"output":"<p>a</p>","base64":false,"messages":[]}]"#);
        let include = |files: &str| format!(r#"{{"text":"include::/etc/hosts[]","from":"asciidoc","files":{files}}}"#);
        assert!(run("json", &include("{}")).starts_with(r#"{"error":"#));
        assert!(run("text", &include(r#"{"/etc/hosts":"aGk="}"#)).contains("<p>hi</p>"));
    }
}
