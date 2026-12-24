//! Renderings of horizontal space of a given width in em.

const EPS: f64 = 1e-6;

/// Unicode space characters adding up to roughly the width.
pub fn characters(width: f64) -> String {
    let mut out = String::new();
    push_characters(width.min(100.0), &mut out);
    out
}

fn push_characters(w: f64, out: &mut String) {
    if w <= -1.0 + EPS {
        out.push('\u{200b}');
        return;
    }
    if w >= 1.0 - EPS {
        let whole = (w + EPS).floor();
        push_characters(w - whole, out);
        out.extend(std::iter::repeat_n('\u{2001}', whole as usize));
        return;
    }
    let mu = w * 18.0 - EPS;
    out.push(match mu {
        m if m <= 2.0 => '\u{200a}',
        m if m <= 3.0 => '\u{2006}',
        m if m <= 4.0 => '\u{a0}',
        m if m <= 5.0 => '\u{2005}',
        m if m <= 7.0 => '\u{2004}',
        m if m <= 9.0 => '\u{2000}',
        _ => {
            out.push('\u{2000}');
            return push_characters(w - 0.5, out);
        }
    });
}

/// Space used in OMML runs.
pub fn omml(width: f64) -> &'static str {
    let mu = width * 18.0 - EPS;
    match mu {
        m if m <= 0.0 => "\u{200b}",
        m if m <= 3.0 => "\u{2009}",
        m if m <= 4.0 => "\u{2005}",
        m if m <= 9.0 => "\u{2004}",
        m if m <= 32.4 => "\u{2001}",
        _ => "\u{2001}\u{2001}",
    }
}

/// MathML length with at most three decimals.
pub fn em(width: f64) -> String {
    let r = (width * 1000.0).round() / 1000.0;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r:?}em")
}

pub fn typst(width: f64) -> String {
    let near = |w: f64| width >= w - EPS && width <= w + 0.05 + EPS;
    for (w, name) in [
        (0.0, "zws"),
        (3.0 / 18.0, "thin"),
        (4.0 / 18.0, "med"),
        (5.0 / 18.0, "thick"),
        (1.0, "quad"),
    ] {
        if near(w) {
            return name.to_string();
        }
    }
    if (width - width.round()).abs() < EPS {
        format!("#h({}em)", width.round() as i64)
    } else {
        format!("#h({width:.3}em)")
    }
}

pub fn eqn(width: f64) -> String {
    let percent = |w: f64| (w * 100.0 + EPS).floor() as i64;
    if width < -EPS {
        format!("back {}", percent(-width))
    } else if width <= EPS {
        "fwd 0".into()
    } else if width <= 0.2 + EPS {
        "^".into()
    } else if width <= 0.3 + EPS {
        "~".into()
    } else {
        format!("fwd {}", percent(width))
    }
}
