//! Unicode math classes.
//!
//! Data from typst-hs 0.12 (module `Typst.MathClass`), which follows
//! <https://www.unicode.org/Public/math/revision-15/MathClass-15.txt>.
//! Copyright (c) 2023, John MacFarlane. BSD-3-Clause; see licenses/typst-hs.txt.

use std::sync::OnceLock;

/// Sorted ranges with the initial of their class.
fn table() -> &'static [(u32, u32, u8)] {
    static TABLE: OnceLock<Vec<(u32, u32, u8)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        include_str!("data/mathclass.tsv")
            .lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                let mut hex = || u32::from_str_radix(f.next()?, 16).ok();
                Some((hex()?, hex()?, *f.next()?.as_bytes().first()?))
            })
            .collect()
    })
}

/// Class initial as in the Unicode data: `R`elation, `B`inary, `V`ary, ...
pub fn math_class(c: char) -> u8 {
    let c = c as u32;
    let t = table();
    match t.partition_point(|(lo, _, _)| *lo <= c).checked_sub(1).map(|i| t[i]) {
        Some((_, hi, class)) if c <= hi => class,
        _ => b'N',
    }
}

pub fn is_relation(c: char) -> bool {
    math_class(c) == b'R'
}
