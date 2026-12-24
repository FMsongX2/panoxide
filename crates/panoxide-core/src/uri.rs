//! Bare URIs and e-mail addresses in running text, and URI escaping.

use crate::entity_data::ENTITIES;
use crate::util::is_alnum;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

/// URI schemes pandoc recognizes in running text, sorted.
const SCHEMES: &[&str] = &[
    "aaa",
    "aaas",
    "about",
    "acap",
    "acct",
    "acr",
    "adiumxtra",
    "afp",
    "afs",
    "aim",
    "appdata",
    "apt",
    "attachment",
    "aw",
    "barion",
    "beshare",
    "bitcoin",
    "blob",
    "bolo",
    "browserext",
    "callto",
    "cap",
    "chrome",
    "chrome-extension",
    "cid",
    "coap",
    "coaps",
    "com-eventbrite-attendee",
    "content",
    "crid",
    "cvs",
    "data",
    "dav",
    "dict",
    "dis",
    "dlna-playcontainer",
    "dlna-playsingle",
    "dns",
    "dntp",
    "doi",
    "dtn",
    "dvb",
    "ed2k",
    "example",
    "facetime",
    "fax",
    "feed",
    "feedready",
    "file",
    "filesystem",
    "finger",
    "fish",
    "ftp",
    "gemini",
    "geo",
    "gg",
    "git",
    "gizmoproject",
    "go",
    "gopher",
    "graph",
    "gtalk",
    "h323",
    "ham",
    "hcp",
    "http",
    "https",
    "hxxp",
    "hxxps",
    "hydrazone",
    "iax",
    "icap",
    "icon",
    "im",
    "imap",
    "info",
    "iotdisco",
    "ipn",
    "ipp",
    "ipps",
    "irc",
    "irc6",
    "ircs",
    "iris",
    "iris.beep",
    "iris.lwz",
    "iris.xpc",
    "iris.xpcs",
    "isbn",
    "isostore",
    "itms",
    "jabber",
    "jar",
    "javascript",
    "jms",
    "keyparc",
    "lastfm",
    "ldap",
    "ldaps",
    "lvlt",
    "magnet",
    "mailserver",
    "mailto",
    "maps",
    "market",
    "message",
    "mid",
    "mms",
    "modem",
    "mongodb",
    "moz",
    "ms-access",
    "ms-browser-extension",
    "ms-drive-to",
    "ms-enrollment",
    "ms-excel",
    "ms-gamebarservices",
    "ms-getoffice",
    "ms-help",
    "ms-infopath",
    "ms-media-stream-id",
    "ms-officeapp",
    "ms-powerpoint",
    "ms-project",
    "ms-publisher",
    "ms-search-repair",
    "ms-secondary-screen-controller",
    "ms-secondary-screen-setup",
    "ms-settings",
    "ms-settings-airplanemode",
    "ms-settings-bluetooth",
    "ms-settings-camera",
    "ms-settings-cellular",
    "ms-settings-cloudstorage",
    "ms-settings-connectabledevices",
    "ms-settings-displays-topology",
    "ms-settings-emailandaccounts",
    "ms-settings-language",
    "ms-settings-location",
    "ms-settings-lock",
    "ms-settings-nfctransactions",
    "ms-settings-notifications",
    "ms-settings-power",
    "ms-settings-privacy",
    "ms-settings-proximity",
    "ms-settings-screenrotation",
    "ms-settings-wifi",
    "ms-settings-workplace",
    "ms-spd",
    "ms-sttoverlay",
    "ms-transit-to",
    "ms-virtualtouchpad",
    "ms-visio",
    "ms-walk-to",
    "ms-whiteboard",
    "ms-whiteboard-cmd",
    "ms-word",
    "msnim",
    "msrp",
    "msrps",
    "mtqp",
    "mumble",
    "mupdate",
    "mvn",
    "news",
    "nfs",
    "ni",
    "nih",
    "nntp",
    "notes",
    "ocf",
    "oid",
    "onenote",
    "onenote-cmd",
    "opaquelocktoken",
    "pack",
    "palm",
    "paparazzi",
    "pkcs11",
    "platform",
    "pmid",
    "pop",
    "pres",
    "prospero",
    "proxy",
    "psyc",
    "pwid",
    "qb",
    "query",
    "redis",
    "rediss",
    "reload",
    "res",
    "resource",
    "rmi",
    "rsync",
    "rtmfp",
    "rtmp",
    "rtsp",
    "rtsps",
    "rtspu",
    "secondlife",
    "service",
    "session",
    "sftp",
    "sgn",
    "shttp",
    "sieve",
    "sip",
    "sips",
    "skype",
    "smb",
    "sms",
    "smtp",
    "snews",
    "snmp",
    "soap.beep",
    "soap.beeps",
    "soldat",
    "spotify",
    "ssh",
    "steam",
    "stun",
    "stuns",
    "submit",
    "svn",
    "tag",
    "teamspeak",
    "tel",
    "teliaeid",
    "telnet",
    "tftp",
    "things",
    "thismessage",
    "tip",
    "tn3270",
    "tool",
    "turn",
    "turns",
    "tv",
    "udp",
    "unreal",
    "urn",
    "ut2004",
    "v-event",
    "vemmi",
    "ventrilo",
    "videotex",
    "view-source",
    "vnc",
    "wais",
    "webcal",
    "wpid",
    "ws",
    "wss",
    "wtai",
    "wyciwyg",
    "xcon",
    "xcon-userid",
    "xfire",
    "xmlrpc.beep",
    "xmlrpc.beeps",
    "xmpp",
    "xri",
    "ymsgr",
    "z39.50",
    "z39.50r",
    "z39.50s",
];

/// Whether `scheme` (without the colon) is a known URI scheme, ignoring case.
pub fn is_known_scheme(scheme: &str) -> bool {
    scheme.len() <= 40 && SCHEMES.binary_search(&scheme.to_ascii_lowercase().as_str()).is_ok()
}

/// Length and link text of a bare URI at the start of `s`. Character
/// references are decoded in the text; punctuation at the end is left out.
pub fn scan_uri(s: &str) -> Option<(usize, Cow<'_, str>)> {
    let colon = s.bytes().take(40).position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))?;
    if s.as_bytes()[colon] != b':' || !is_known_scheme(&s[..colon]) {
        return None;
    }
    let start = colon + 1;
    if s[start..].starts_with(['*', '_', ']']) {
        return None;
    }
    let mut at = start;
    loop {
        let rest = &s[at..];
        let words = word_len(rest);
        if words > 0 {
            at += words;
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        let close = match c {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            _ => c,
        };
        if close != c {
            let inner = word_len(&rest[1..]);
            if inner > 0 && rest[1 + inner..].starts_with(close) {
                at += inner + 2;
                continue;
            }
        }
        if c.is_whitespace() || matches!(c, '<' | '>') {
            break;
        }
        // Punctuation counts only when the URI continues after it.
        let mut n = c.len_utf8();
        if c == ',' {
            n = rest.bytes().take_while(|&b| b == b',').count();
        }
        let words = word_len(&rest[n..]);
        if words == 0 {
            break;
        }
        at += n + words;
    }
    (at > start).then(|| (at, decode_entities(&s[..at])))
}

/// Length of the run of characters that may end a URI.
fn word_len(s: &str) -> usize {
    s.find(|c| !(matches!(c, '#' | '$' | '%' | '&' | '+' | '-' | '/' | '=' | '@' | '\\' | '_') || is_alnum(c)))
        .unwrap_or(s.len())
}

/// Length and text of a bare e-mail address at the start of `s`.
pub fn scan_email(s: &str) -> Option<(usize, Cow<'_, str>)> {
    let mut at = 0;
    loop {
        // Each part of the local name starts with a letter or digit.
        let rest = &s[at..];
        if !rest.starts_with(is_alnum) {
            return None;
        }
        at += rest.find(|c| !(LOCAL.contains(c) || is_alnum(c))).unwrap_or(rest.len());
        match s.as_bytes().get(at) {
            Some(b'.') => at += 1,
            Some(b'@') => break,
            _ => return None,
        }
    }
    let label = |s: &str| {
        let mut n = 0;
        loop {
            let from = n + usize::from(s[n..].starts_with('-'));
            let len = s[from..].find(|c| !is_alnum(c)).unwrap_or(s.len() - from);
            if len == 0 {
                return n;
            }
            n = from + len;
        }
    };
    at += 1;
    let first = label(&s[at..]);
    if first == 0 {
        return None;
    }
    at += first;
    while s[at..].starts_with('.') {
        let n = label(&s[at + 1..]);
        if n == 0 {
            break;
        }
        at += n + 1;
    }
    Some((at, decode_entities(&s[..at])))
}

/// Characters besides letters and digits allowed in a local name.
const LOCAL: &str = "!\"#$%&'*+-/;=?^_{|}~";

/// Whether `s` is a well-formed absolute URI (RFC 3986) with a known scheme.
/// Characters outside ASCII are allowed. Writers treat such link targets as
/// external addresses, other targets as local ones.
pub fn is_absolute_uri(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once(':') else { return false };
    if !is_known_scheme(scheme) {
        return false;
    }
    let valid = |s: &str, extra: &str| {
        s.char_indices().all(|(i, c)| match c {
            '%' => s.as_bytes().get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            c => !c.is_ascii() || c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=".contains(c) || extra.contains(c),
        })
    };
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = match rest.strip_prefix("//") {
        Some(r) => r.split_at(r.find('/').unwrap_or(r.len())),
        None => ("", rest),
    };
    let (user, host) = authority.split_once('@').unwrap_or(("", authority));
    let ipv6_end = if host.starts_with('[') { host.find(']') } else { None };
    let (host, port) = match host[ipv6_end.unwrap_or(0)..].find(':') {
        Some(i) => (&host[..ipv6_end.unwrap_or(0) + i], &host[ipv6_end.unwrap_or(0) + i + 1..]),
        None => (host, ""),
    };
    let host_ok = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(ip) => valid(ip, ":"),
        None => valid(host, ""),
    };
    host_ok
        && valid(user, ":")
        && port.bytes().all(|b| b.is_ascii_digit())
        && valid(path, "/:@")
        && valid(query, "/:@?")
        && valid(fragment, "/:@?")
}

/// Percent-encodes whitespace and the characters pandoc never leaves bare in a URI.
pub fn escape_uri(s: &str) -> Cow<'_, str> {
    let is_space = |c: char| c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}');
    let unsafe_char = |c: char| is_space(c) || "<>|\"{}[]^`".contains(c);
    if !s.contains(unsafe_char) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if unsafe_char(c) {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Characters a named character reference of HTML stands for.
pub fn named_entity(name: &str) -> Option<&'static str> {
    let i = ENTITIES.binary_search_by_key(&name, |e| e.0).ok()?;
    Some(ENTITIES[i].1)
}

/// Writes characters outside ASCII as character references: by name if HTML
/// has one (the shortest), else by number.
pub fn to_ascii_references(s: &str) -> Cow<'_, str> {
    static NAMES: LazyLock<HashMap<char, &str>> = LazyLock::new(|| {
        let mut names: HashMap<char, &str> = HashMap::new();
        let order = |name: &str| (name.len(), name.to_ascii_lowercase());
        for &(name, text) in &ENTITIES {
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                let best = names.entry(c).or_insert(name);
                if order(name) < order(best) {
                    *best = name;
                }
            }
        }
        names
    });
    if s.is_ascii() {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() * 2);
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else if let Some(name) = NAMES.get(&c) {
            out.push_str(&format!("&{name};"));
        } else {
            out.push_str(&format!("&#{};", c as u32));
        }
    }
    Cow::Owned(out)
}

/// Decodes a character reference at the start of `s`, which begins with `&`.
/// The semicolon may be missing at the end of the text.
pub fn decode_entity(s: &str) -> Option<(Cow<'static, str>, usize)> {
    let len = s[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).unwrap_or(s.len() - 1);
    let name = &s[1..1 + len];
    let end = match s.as_bytes().get(1 + len) {
        Some(b';') => len + 2,
        None => len + 1,
        _ => return None,
    };
    let Some(number) = name.strip_prefix('#') else {
        return Some((named_entity(name)?.into(), end));
    };
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (number, 10),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let code = u32::from_str_radix(digits, radix).ok().filter(|&c| c != 0);
    let c = code.and_then(char::from_u32).unwrap_or('\u{fffd}');
    Some((c.to_string().into(), end))
}

/// Decodes all character references in `s`.
pub fn decode_entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let n = match decode_entity(rest) {
            Some((c, n)) => {
                out.push_str(&c);
                n
            }
            None => {
                out.push('&');
                1
            }
        };
        rest = &rest[n..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(s: &str) -> Option<String> {
        scan_uri(s).map(|u| u.1.into_owned())
    }

    #[test]
    fn schemes_are_sorted() {
        assert!(SCHEMES.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn uris_end_before_punctuation() {
        assert_eq!(uri("http://a.b/c). x").as_deref(), Some("http://a.b/c"));
        assert_eq!(uri("http://a.b/c(d)e").as_deref(), Some("http://a.b/c(d)e"));
        assert_eq!(uri("http://a.b/&copy;&lt").as_deref(), Some("http://a.b/©<"));
        assert_eq!(uri("HTTP://a..b").as_deref(), Some("HTTP://a"));
        assert_eq!(uri("foo://a"), None);
        assert_eq!(uri("mailto:*a*"), None);
        assert_eq!(uri("http:"), None);
    }

    #[test]
    fn emails() {
        let mail = |s: &str| scan_email(s).map(|u| u.1.into_owned());
        assert_eq!(mail("a.b+c@d-e.f. x").as_deref(), Some("a.b+c@d-e.f"));
        assert_eq!(mail("a..b@c.d"), None);
        assert_eq!(mail("a@b--c").as_deref(), Some("a@b"));
    }

    #[test]
    fn absolute_uris() {
        for ok in
            ["http:", "tel:1", "HTTP://a.b:80/%C3?x?y#z", "file:///C:/x", "http://[::1]/x", "http://é.x/ü", "z39.50r:x"]
        {
            assert!(is_absolute_uri(ok), "{ok}");
        }
        for bad in [
            "a.html",
            "foo:x",
            "http://a b",
            "http://a/%zz",
            "http://a[b]",
            "http://a:x/",
            "http://a@b@c",
            "http://a#b#c",
            "http://a/\"",
        ] {
            assert!(!is_absolute_uri(bad), "{bad}");
        }
    }

    #[test]
    fn escaping() {
        assert_eq!(escape_uri("a b\u{a0}é[x]"), "a%20b%C2%A0é%5Bx%5D");
    }
}
