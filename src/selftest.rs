//! Known answers made with the node's own scrypt (tools/make_vectors.mjs), checked before mining.

use crate::backend::{Backend, Result};
use crate::pow::{with_nonce, Hash, Header, NONCE_AT};

const VECTORS: &str = include_str!("../tests/vectors.txt");
const WINDOW: usize = 32;

fn parse(line: &str) -> Result<(Header, Hash)> {
    let (header, hash) = line.split_once(' ').ok_or("damaged test vector")?;
    Ok((crate::unhex(header)?, crate::unhex(hash)?))
}

pub fn run(gpu: &mut dyn Backend) -> Result<()> {
    let (mut known, mut windows) = (Vec::new(), Vec::new());
    for line in VECTORS.lines() {
        match line.strip_prefix("w ") {
            Some(rest) => windows.push(parse(rest)?),
            None => known.push(parse(line)?),
        }
    }

    // Repeated as needed, so that every lane of the batch computes at least one known answer.
    let count = known.len().max(gpu.batch_size());
    let headers: Vec<Header> = (0..count).map(|i| known[i % known.len()].0).collect();
    let wrong = gpu.hash(&headers)?.iter().enumerate().filter(|(i, h)| **h != known[i % known.len()].1).count();
    if wrong > 0 {
        return Err(format!("self-test failed: {wrong} of {count} GPU hashes are wrong"));
    }

    // The search kernel: it must name the lowest hash of each window, and nothing below it.
    for window in windows.chunks(WINDOW) {
        let base = window[0].0;
        let start = u64::from_be_bytes(base[NONCE_AT..].try_into().expect("8 bytes"));
        let size = window.len().min(gpu.batch_size());
        let (at, (_, lowest)) = window[..size].iter().enumerate().min_by_key(|(_, (_, h))| *h).ok_or("empty window")?;
        let expected = start.wrapping_add(at as u64);
        if window[at].0 != with_nonce(&base, expected) {
            return Err("damaged test window".into());
        }
        let got = gpu.search(&base, start, size, lowest)?;
        let tops = gpu.tops(size)?;
        let none = gpu.search(&base, start, size, &crate::below(lowest))?;
        if got != Some(expected) || none.is_some() {
            return Err(format!("self-test failed: search from {start} gave {got:?} and {none:?}"));
        }
        // The top bits of every try, which the closest try and the near-misses are read from.
        for (i, (_, hash)) in window[..size].iter().enumerate() {
            if tops.get(i) != Some(&u64::from_be_bytes(hash[..8].try_into().expect("8 bytes"))) {
                return Err(format!("self-test failed: the top bits of try {i} from {start} are wrong"));
            }
        }
    }
    println!(
        "self-test passed: {} known answers on {count} hashes, {} nonce windows",
        known.len(),
        windows.len() / WINDOW
    );
    Ok(())
}
