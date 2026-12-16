//! What a device backend has to provide. OpenCL (opencl.rs) serves NVIDIA and AMD cards; another backend goes beside it.

use crate::pow::{Hash, Header};

pub type Result<T> = std::result::Result<T, String>;

pub trait Backend {
    /// Device name and memory setup, for the console.
    fn describe(&self) -> String;

    /// Hashes worked on at the same time.
    fn batch_size(&self) -> usize;

    /// The hash of every header given, in order. Any count is accepted.
    fn hash(&mut self, headers: &[Header]) -> Result<Vec<Hash>>;

    /// Tries `count` nonces (at most `batch_size`) from `start`, wrapping past 2^64 - 1.
    /// Returns the nonce of the lowest offset whose hash is at or below `target`.
    fn search(&mut self, header: &Header, start: u64, count: usize, target: &Hash) -> Result<Option<u64>>;

    /// The top 64 bits of the hash of each of the first `count` tries of the last `search`, in order: for the closest
    /// try and the near-misses. The processor checks the ones the miner shows.
    fn tops(&self, count: usize) -> Result<Vec<u64>>;
}
