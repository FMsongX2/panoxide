//! Backtracking execution with an explicit stack.

use super::class::{fold, is_word};
use super::{Captures, Inst, Kind, One, Regex};
use std::cell::Cell;

const NONE: usize = usize::MAX;

enum Bt {
    Resume {
        pc: usize,
        pos: usize,
        frame: usize,
    },
    Restore {
        slot: usize,
        old: usize,
    },
    /// Greedy single-character repetition: give back one character at a time.
    Shrink {
        pc: usize,
        low: usize,
        pos: usize,
        frame: usize,
    },
    /// Lazy single-character repetition: take one more character.
    Grow {
        pc: usize,
        pos: usize,
        left: u32,
        frame: usize,
    },
}

/// An active subroutine call.
struct Frame {
    target: usize,
    pos: usize,
    back: usize,
    parent: usize,
}

struct Vm<'a> {
    re: &'a Regex,
    text: &'a str,
    captured: &'a [Option<String>],
    slots: Vec<usize>,
    stack: Vec<Bt>,
    frames: Vec<Frame>,
    /// Work left before giving up.
    steps: usize,
}

pub fn run(re: &Regex, text: &str, captured: &[Option<String>], budget: &Cell<usize>) -> Option<Captures> {
    let mut vm = Vm {
        re,
        text,
        captured,
        slots: vec![NONE; re.slots],
        stack: Vec::new(),
        frames: Vec::new(),
        steps: budget.get(),
    };
    let end = vm.exec(0, 0, None);
    budget.set(vm.steps);
    let end = end?;
    let mut caps = Vec::with_capacity(re.groups + 1);
    caps.push(Some((0, end)));
    for i in 1..=re.groups {
        let (a, b) = (vm.slots[2 * i], vm.slots[2 * i + 1]);
        caps.push((a != NONE && b != NONE && a <= b).then_some((a, b)));
    }
    Some(caps)
}

impl Vm<'_> {
    fn char_at(&self, pos: usize) -> Option<char> {
        self.text[pos..].chars().next()
    }

    fn before(&self, pos: usize) -> Option<char> {
        self.text[..pos].chars().next_back()
    }

    fn accepts(&self, one: One, c: char) -> bool {
        match one {
            One::Char(x) => x == c,
            One::CharFold(x) => x == fold(c),
            One::Any => true,
            One::Set(s) => self.re.sets[s].contains(c),
        }
    }

    fn set(&mut self, slot: usize, value: usize) {
        self.stack.push(Bt::Restore { slot, old: self.slots[slot] });
        self.slots[slot] = value;
    }

    /// Drops the choice points above `base` but keeps captures undoable.
    fn commit(&mut self, base: usize) {
        let mut keep = base;
        for i in base..self.stack.len() {
            if matches!(self.stack[i], Bt::Restore { .. }) {
                self.stack.swap(keep, i);
                keep += 1;
            }
        }
        self.stack.truncate(keep);
    }

    /// Runs from `pc` until `Accept`, returning the end position. With
    /// `must_end`, only a match that ends there counts. On failure the stack
    /// is back at its size on entry; on success choice points remain on it.
    fn exec(&mut self, mut pc: usize, mut pos: usize, must_end: Option<usize>) -> Option<usize> {
        let base = self.stack.len();
        let mut frame = NONE;
        loop {
            let Some(steps) = self.steps.checked_sub(1) else {
                self.unwind(base);
                return None;
            };
            self.steps = steps;
            let ok = match &self.re.prog[pc] {
                Inst::Char(c) => self.step(pos, One::Char(*c)),
                Inst::CharFold(c) => self.step(pos, One::CharFold(*c)),
                Inst::Any => self.step(pos, One::Any),
                Inst::Set(s) => self.step(pos, One::Set(*s)),
                Inst::Split(to) => {
                    self.stack.push(Bt::Resume { pc: *to, pos, frame });
                    Some(pos)
                }
                Inst::SplitLazy(to) => {
                    self.stack.push(Bt::Resume { pc: pc + 1, pos, frame });
                    pc = *to;
                    continue;
                }
                Inst::Jump(to) => {
                    pc = *to;
                    continue;
                }
                Inst::Save(slot) | Inst::LoopStart(slot) => {
                    self.set(*slot, pos);
                    Some(pos)
                }
                Inst::LoopInit(slot) => {
                    self.set(*slot, 0);
                    Some(pos)
                }
                Inst::LoopEnd { slot, head, capturing } => {
                    if self.slots[*slot] != pos {
                        self.set(*slot + 1, 1);
                        pc = *head;
                        continue;
                    }
                    // Nothing matched: leave the loop, or, after a proper
                    // iteration of a non-capturing loop, look for another way.
                    (*capturing || self.slots[*slot + 1] == 0).then_some(pos)
                }
                Inst::Bol => (pos == 0).then_some(pos),
                Inst::Eol => (pos == self.text.len()).then_some(pos),
                Inst::WordBoundary(want) => {
                    let at = pos == 0
                        || pos == self.text.len()
                        || self.before(pos).is_some_and(is_word) != self.char_at(pos).is_some_and(is_word);
                    (at == *want).then_some(pos)
                }
                Inst::Look { behind, negative, next } => {
                    let (behind, negative, next) = (*behind, *negative, *next);
                    let mark = self.stack.len();
                    let found =
                        if behind { self.look_behind(pc + 1, pos) } else { self.exec(pc + 1, pos, None).is_some() };
                    if found {
                        if negative {
                            self.unwind(mark);
                        } else {
                            if behind {
                                self.empty_captures(mark, pos);
                            }
                            self.commit(mark);
                        }
                    }
                    if found != negative {
                        pc = next;
                        continue;
                    }
                    None
                }
                Inst::Atomic { next } => {
                    let next = *next;
                    let mark = self.stack.len();
                    match self.exec(pc + 1, pos, None) {
                        Some(end) => {
                            self.commit(mark);
                            pos = end;
                            pc = next;
                            continue;
                        }
                        None => None,
                    }
                }
                Inst::Repeat { one, min, max, kind } => {
                    let (one, min, max, kind) = (*one, *min, *max, *kind);
                    let mut p = Some(pos);
                    for _ in 0..min {
                        p = p.and_then(|p| self.step(p, one));
                        if p.is_none() {
                            break;
                        }
                    }
                    if let Some(low) = p {
                        if kind == Kind::Lazy {
                            self.stack.push(Bt::Grow { pc, pos: low, left: max - min, frame });
                        } else {
                            let mut end = low;
                            let mut left = max - min;
                            for c in self.text[low..].chars() {
                                if left == 0 || !self.accepts(one, c) {
                                    break;
                                }
                                left -= 1;
                                end += c.len_utf8();
                            }
                            self.steps = self.steps.saturating_sub((end - low) / 4);
                            if kind == Kind::Greedy && end > low {
                                self.stack.push(Bt::Shrink { pc: pc + 1, low, pos: end, frame });
                            }
                            p = Some(end);
                        }
                    }
                    p
                }
                Inst::Backref(i, icase) => match self.group(*i) {
                    None => None,
                    Some(want) => literal(&self.text[pos..], want, *icase).map(|n| pos + n),
                },
                Inst::Captured(i) => match self.captured.get(*i) {
                    Some(Some(want)) => self.text[pos..].starts_with(want.as_str()).then_some(pos + want.len()),
                    _ => None,
                },
                Inst::Call(to) => {
                    if self.recurses(frame, *to, pos) {
                        None
                    } else {
                        self.frames.push(Frame { target: *to, pos, back: pc + 1, parent: frame });
                        frame = self.frames.len() - 1;
                        pc = *to;
                        continue;
                    }
                }
                Inst::Return => {
                    (pc, frame) = (self.frames[frame].back, self.frames[frame].parent);
                    continue;
                }
                Inst::Accept => {
                    if must_end.is_none_or(|e| e == pos) {
                        return Some(pos);
                    }
                    None
                }
                Inst::Fail => None,
            };
            match ok {
                Some(p) => {
                    pos = p;
                    pc += 1;
                }
                None => (pc, pos, frame) = self.backtrack(base)?,
            }
        }
    }

    fn step(&self, pos: usize, one: One) -> Option<usize> {
        self.char_at(pos).filter(|c| self.accepts(one, *c)).map(|c| pos + c.len_utf8())
    }

    fn group(&self, i: usize) -> Option<&str> {
        if i == 0 || i > self.re.groups {
            return None;
        }
        let (a, b) = (self.slots[2 * i], self.slots[2 * i + 1]);
        if a == NONE || b == NONE || a > b {
            return None;
        }
        self.text.get(a..b)
    }

    /// Whether `target` is already being called at this very position.
    fn recurses(&self, mut frame: usize, target: usize, pos: usize) -> bool {
        while frame != NONE && self.frames[frame].pos == pos {
            if self.frames[frame].target == target {
                return true;
            }
            frame = self.frames[frame].parent;
        }
        false
    }

    fn look_behind(&mut self, pc: usize, pos: usize) -> bool {
        let mut start = pos;
        loop {
            if self.exec(pc, start, Some(pos)).is_some() {
                return true;
            }
            match self.before(start) {
                Some(c) => start -= c.len_utf8(),
                None => return false,
            }
        }
    }

    /// Groups inside a look-behind count as matched, but empty.
    fn empty_captures(&mut self, base: usize, pos: usize) {
        for i in base..self.stack.len() {
            if let Bt::Restore { slot, .. } = self.stack[i] {
                if slot < 2 * (self.re.groups + 1) {
                    self.slots[slot] = pos;
                }
            }
        }
    }

    /// Undoes everything above `base`.
    fn unwind(&mut self, base: usize) {
        while self.stack.len() > base {
            if let Some(Bt::Restore { slot, old }) = self.stack.pop() {
                self.slots[slot] = old;
            }
        }
    }

    fn backtrack(&mut self, base: usize) -> Option<(usize, usize, usize)> {
        while self.stack.len() > base {
            match self.stack.pop()? {
                Bt::Restore { slot, old } => self.slots[slot] = old,
                Bt::Resume { pc, pos, frame } => return Some((pc, pos, frame)),
                Bt::Shrink { pc, low, pos, frame } => {
                    let pos = pos - self.before(pos).map_or(0, char::len_utf8);
                    if pos > low {
                        self.stack.push(Bt::Shrink { pc, low, pos, frame });
                    }
                    return Some((pc, pos, frame));
                }
                Bt::Grow { pc, pos, left, frame } => {
                    let Inst::Repeat { one, .. } = &self.re.prog[pc] else { continue };
                    if left == 0 {
                        continue;
                    }
                    if let Some(next) = self.step(pos, *one) {
                        self.stack.push(Bt::Grow { pc, pos: next, left: left - 1, frame });
                        return Some((pc + 1, next, frame));
                    }
                }
            }
        }
        None
    }
}

/// Length of `want` at the start of `text`.
fn literal(text: &str, want: &str, ignore_case: bool) -> Option<usize> {
    if !ignore_case {
        return text.starts_with(want).then_some(want.len());
    }
    let mut it = text.chars();
    let mut n = 0;
    for w in want.chars() {
        let c = it.next()?;
        if fold(c) != fold(w) {
            return None;
        }
        n += c.len_utf8();
    }
    Some(n)
}
