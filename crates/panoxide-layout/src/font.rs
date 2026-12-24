//! Font attributes and their ANSI escape sequences.
//!
//! Ported from doclayout 0.6.1 (`Text.DocLayout.ANSIFont`, `Text.DocLayout.Attributed`).
//! Copyright (C) 2010-2019 John MacFarlane. License: BSD-3-Clause.

use std::rc::Rc;

/// The eight basic terminal colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Roman,
    Italic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
}

/// A change to one font attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleReq {
    Bold(bool),
    Shape(Shape),
    Foreground(Option<Color>),
    Background(Option<Color>),
    Underline(Underline),
    Strikeout(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Font {
    bold: bool,
    shape: Shape,
    underline: Underline,
    strikeout: bool,
    foreground: Option<Color>,
    background: Option<Color>,
}

impl Font {
    pub fn with(mut self, s: StyleReq) -> Font {
        match s {
            StyleReq::Bold(b) => self.bold = b,
            StyleReq::Shape(x) => self.shape = x,
            StyleReq::Foreground(c) => self.foreground = c,
            StyleReq::Background(c) => self.background = c,
            StyleReq::Underline(u) => self.underline = u,
            StyleReq::Strikeout(b) => self.strikeout = b,
        }
        self
    }

    pub fn write_escape(self, out: &mut String) {
        if self == Font::default() {
            out.push_str("\x1b[0m");
            return;
        }
        let color = |c: Option<Color>, base: u8| (base + c.map_or(9, |c| c as u8)).to_string();
        let codes = [
            if self.bold { "1" } else { "22" }.to_string(),
            if self.shape == Shape::Italic { "3" } else { "23" }.to_string(),
            color(self.foreground, 30),
            color(self.background, 40),
            if self.underline == Underline::Single { "4" } else { "24" }.to_string(),
            if self.strikeout { "9" } else { "29" }.to_string(),
        ];
        for c in codes {
            out.push_str("\x1b[");
            out.push_str(&c);
            out.push('m');
        }
    }
}

pub fn write_link_escape(target: Option<&str>, out: &mut String) {
    out.push_str("\x1b]8;;");
    out.push_str(target.unwrap_or(""));
    out.push_str("\x1b\\");
}

/// Text with uniform attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub link: Option<Rc<str>>,
    pub font: Font,
    pub text: String,
}
