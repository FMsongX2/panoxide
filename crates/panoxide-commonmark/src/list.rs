//! A linked list of chunks that supports removal while cursors point into it.

use crate::chunk::Chunk;

/// Index that stands for both ends of the list.
pub const END: usize = 0;

/// Chunks at indexes from 1, in a circular doubly linked list through [`END`].
pub struct ChunkList {
    chunks: Vec<Option<Chunk>>,
    next: Vec<usize>,
    prev: Vec<usize>,
}

impl ChunkList {
    pub fn new(chunks: Vec<Chunk>) -> Self {
        let n = chunks.len();
        ChunkList {
            chunks: std::iter::once(None).chain(chunks.into_iter().map(Some)).collect(),
            next: (1..=n).chain([END]).collect(),
            prev: std::iter::once(n).chain(0..n).collect(),
        }
    }

    pub fn get(&self, i: usize) -> Option<&Chunk> {
        self.chunks[i].as_ref()
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Chunk> {
        self.chunks[i].as_mut()
    }

    pub fn next(&self, i: usize) -> usize {
        self.next[i]
    }

    pub fn prev(&self, i: usize) -> usize {
        self.prev[i]
    }

    /// Removes and returns the chunks strictly between `a` and `b`.
    pub fn take_between(&mut self, a: usize, b: usize) -> Vec<Chunk> {
        let mut out = Vec::new();
        let mut i = self.next[a];
        while i != b {
            out.extend(self.chunks[i].take());
            i = self.next[i];
        }
        self.next[a] = b;
        self.prev[b] = a;
        out
    }

    /// Inserts a chunk after `a` and returns its index.
    pub fn insert_after(&mut self, a: usize, chunk: Chunk) -> usize {
        let b = self.next[a];
        let i = self.chunks.len();
        self.chunks.push(Some(chunk));
        self.next.push(b);
        self.prev.push(a);
        self.next[a] = i;
        self.prev[b] = i;
        i
    }

    pub fn into_vec(mut self) -> Vec<Chunk> {
        self.take_between(END, END)
    }
}
