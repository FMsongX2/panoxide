// Ported from citeproc 0.14.1 (Haskell), module Citeproc.Eval (dates).
// Copyright (c) 2020, John MacFarlane. BSD-2-Clause; see licenses/citeproc.txt.

//! Date elements.

use super::*;

/// Year, month and day.
type Ymd = [Option<i64>; 3];

fn ymd(parts: &[i64]) -> Ymd {
    [parts.first().copied(), parts.get(1).copied(), parts.get(2).copied()]
}

impl<O: CiteprocOutput> Eval<'_, O> {
    pub(super) fn date(
        &mut self,
        var: &Variable,
        type_: DateType,
        show: Option<ShowDateParts>,
        parts: &[DatePart],
        f: &Formatting,
    ) -> Out<O> {
        if var.key().is_empty() {
            self.warn("skipping date element with no variable attribute set".into());
            return Out::Null;
        }
        let v = self.ask(var.key());
        if v.is_some() {
            self.suppress_substituted(var);
        }
        let shown = |p: &DatePart| match show {
            Some(ShowDateParts::Year) => p.name == DatePartName::Year,
            Some(ShowDateParts::YearMonth) => p.name != DatePartName::Day,
            _ => true,
        };
        let (parts, f): (Vec<DatePart>, Formatting) = match self.locale.dates.get(&type_) {
            Some((defaults, lf)) => {
                // Date parts of the style override those of the locale.
                let merged = defaults.iter().map(|old| match parts.iter().find(|p| p.name == old.name) {
                    Some(new) => DatePart { formatting: old.formatting.or(&new.formatting), ..new.clone() },
                    None => old.clone(),
                });
                (merged.filter(shown).collect(), f.or(lf))
            }
            None => (parts.iter().filter(|p| shown(p)).cloned().collect(), f.clone()),
        };
        let date = match v {
            None => return Out::Null,
            Some(Val::Date(d)) => d,
            Some(_) => {
                self.warn(format!("date element for variable with non-date value {}", var.as_str()));
                return Out::Null;
            }
        };
        if let Some(t) = &date.literal {
            return Out::formatted(f, vec![Out::text(t)]);
        }
        let mut dates = date.parts.clone();
        if let (Some(s), [d]) = (date.season, &mut dates[..]) {
            if d.len() == 1 {
                // Seasons are represented as months 13 to 16.
                d.push(12 + s);
            }
        }
        let first = ymd(dates.first().map_or(&[], |d| d));
        let mut xs = match dates.get(1) {
            None if self.ctx.in_sort_key => vec![sort_date(&parts, first)],
            None => parts.iter().map(|p| self.date_part(first, p)).collect(),
            Some(next) => self.date_range(&parts, first, ymd(next)),
        };
        if xs.iter().all(Out::is_null) {
            // Only parts that are not shown have a value.
            self.count_vars(0, -1);
        }
        xs.extend(self.year_suffix());
        Out::tagged(Tag::Date(Rc::new(date)), Out::formatted(f, xs))
    }

    fn date_range(&mut self, parts: &[DatePart], from: Ymd, to: Ymd) -> Vec<Out<O>> {
        if self.ctx.in_sort_key {
            return vec![sort_date(parts, from), Out::text("-"), sort_date(parts, to)];
        }
        let differs = |n: DatePartName| from[n as usize] != to[n as usize];
        // The range starts at the largest unit that differs.
        let mut names: Vec<DatePartName> = parts.iter().map(|p| p.name).collect();
        names.sort();
        let same: Vec<DatePartName> = names.into_iter().take_while(|n| !differs(*n)).collect();
        let is_same = |p: &DatePart| same.contains(&p.name);
        let i = parts.iter().position(|p| !is_same(p)).unwrap_or(parts.len());
        let j = parts[i..].iter().position(is_same).map_or(parts.len(), |n| i + n);
        let mut render = |ps: &[DatePart], d: Ymd| -> Vec<Out<O>> {
            ps.iter().map(|p| self.date_part(d, p)).filter(|x| !x.is_null()).collect()
        };
        let mut out = render(&parts[..i], from);
        let mut left = render(&parts[i..j], from);
        let mut right = render(&parts[i..j], to);
        let rest = render(&parts[j..], from);
        let delim = parts[i..j].iter().min_by_key(|p| p.name).map(|p| p.range_delimiter.clone());
        if to == [Some(0), None, None] {
            out.append(&mut left);
            remove_last_suffix(&mut out);
            return vec![Out::Formatted(Formatting { suffix: delim, ..Default::default() }, out)];
        }
        remove_last_suffix(&mut left);
        if let Some(Out::Formatted(f, _)) = right.first_mut() {
            f.prefix = None;
        }
        if let Some(last) = left.pop() {
            let first = if right.is_empty() { Out::Literal(O::default()) } else { right.remove(0) };
            left.push(Out::Formatted(Formatting { delimiter: delim, ..Default::default() }, vec![last, first]));
        }
        out.append(&mut left);
        out.append(&mut right);
        out.extend(rest);
        remove_last_suffix(&mut out);
        out
    }

    fn date_part(&mut self, date: Ymd, p: &DatePart) -> Out<O> {
        let Some(n) = date[p.name as usize] else { return Out::Null };
        let is_year = p.name == DatePartName::Year;
        if is_year && n == 0 {
            // Open end of a range.
            return Out::Literal(O::default());
        }
        let era = match n {
            _ if !is_year => Out::Null,
            n if n < 0 => self.term(&Term::new("bc", TermForm::Long)),
            n if n < 1000 => self.term(&Term::new("ad", TermForm::Long)),
            _ => Out::Null,
        };
        let shown = if is_year { n.abs() } else { n };
        let x = match p.form {
            DatePartForm::Numeric => Out::text(&shown.to_string()),
            DatePartForm::NumericLeadingZeros => Out::text(&format!("{shown:02}")),
            DatePartForm::Ordinal => {
                if self.locale.limit_day_ordinals_to_day_1 == Some(true) && shown != 1 {
                    Out::text(&shown.to_string())
                } else {
                    self.number_part(NumberForm::Ordinal, None, Val::Num(shown))
                }
            }
            DatePartForm::Long | DatePartForm::Short if p.name == DatePartName::Month => {
                let name = match n {
                    ..=0 => return Out::formatted(p.formatting.clone(), vec![]),
                    1..=12 => format!("month-{n:02}"),
                    13..=16 => format!("season-{:02}", n - 12),
                    17..=20 => format!("season-{:02}", n - 16),
                    _ => format!("season-{:02}", n - 20),
                };
                let form = if p.form == DatePartForm::Short { TermForm::Short } else { TermForm::Long };
                self.term(&Term::new(name, form))
            }
            _ => Out::text(&shown.to_string()),
        };
        Out::formatted(p.formatting.clone(), vec![x, era])
    }
}

/// Digits that sort dates of either era.
fn sort_date<O: CiteprocOutput>(parts: &[DatePart], [y, m, d]: Ymd) -> Out<O> {
    let has = |n| parts.iter().any(|p| p.name == n);
    let mut s = String::new();
    if let (Some(y), true) = (y, has(DatePartName::Year)) {
        s.push_str(&format!("{:04}", y + 5000));
    }
    if let (Some(m), true) = (m, has(DatePartName::Month)) {
        s.push_str(&format!("{m:02}"));
    }
    if let (Some(d), true) = (d, has(DatePartName::Day)) {
        s.push_str(&format!("{d:02}"));
    }
    Out::text(&s)
}

fn remove_last_suffix<O>(xs: &mut [Out<O>]) {
    if let Some(Out::Formatted(f, _)) = xs.last_mut() {
        f.suffix = None;
    }
}
