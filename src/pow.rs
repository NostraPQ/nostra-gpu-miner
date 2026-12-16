//! The Nostra proof of work and its CPU reference. The node's own check is `powHash` in chain/block.js.
//!
//! header (117) = version 1 | height 4 | previous 32 | payments 32 | miner 32 | time 8 | nonce 8
//! hash         = scrypt(password = header, salt = header, N = 4096, r = 8, p = 1, 32 bytes)
//! a header is solved when the hash, read as a big-endian 256-bit number, is at or below the target

pub const HEADER_SIZE: usize = 117;
pub const NONCE_AT: usize = HEADER_SIZE - 8;
pub const LOG_N: u8 = 12;
pub const R: u32 = 8;
pub const P: u32 = 1;
/// Largest lookup gap accepted. Above it the recomputing costs far more than the memory it saves.
pub const MAX_GAP: u32 = 16;

/// Card memory for one hash with lookup gap `gap`: the kernel keeps every gap-th of the N blocks, ceil(N / gap) of them.
pub fn scratch_per_hash(gap: u32) -> usize {
    (1usize << LOG_N).div_ceil(gap as usize) * 128 * R as usize
}

pub type Header = [u8; HEADER_SIZE];
pub type Hash = [u8; 32];

pub fn with_nonce(header: &Header, nonce: u64) -> Header {
    let mut out = *header;
    out[NONCE_AT..].copy_from_slice(&nonce.to_be_bytes());
    out
}

pub fn pow_hash(header: &Header) -> Hash {
    let params = scrypt::Params::new(LOG_N, R, P, 32).expect("fixed parameters");
    let mut out = [0u8; 32];
    scrypt::scrypt(header, header, &params, &mut out).expect("fixed output length");
    out
}

/// Byte order of the arrays is already big-endian, so comparing the arrays compares the numbers.
pub fn meets(hash: &Hash, target: &Hash) -> bool {
    hash <= target
}

/// CPU hashes of many headers on `threads` threads, in the same order.
pub fn pow_hash_all(headers: &[Header], threads: usize) -> Vec<Hash> {
    let mut out = vec![[0u8; 32]; headers.len()];
    let chunk = headers.len().div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| {
        for (inputs, outputs) in headers.chunks(chunk).zip(out.chunks_mut(chunk)) {
            scope.spawn(move || {
                for (input, output) in inputs.iter().zip(outputs) {
                    *output = pow_hash(input);
                }
            });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CPU reference gives the node's answers: tests/vectors.txt was made with Node.js scrypt, the call the node
    /// makes when it checks a block (tools/make_vectors.mjs). This is the check every find passes before it is sent.
    #[test]
    fn cpu_gives_the_known_answers() {
        let pairs: Vec<(Header, Hash)> = include_str!("../tests/vectors.txt")
            .lines()
            .map(|line| {
                let (header, hash) = line.strip_prefix("w ").unwrap_or(line).split_once(' ').expect("two fields");
                (crate::unhex(header).expect("header"), crate::unhex(hash).expect("hash"))
            })
            .collect();
        assert_eq!(pairs.len(), 1130);
        let headers: Vec<Header> = pairs.iter().map(|p| p.0).collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        for (got, (_, want)) in pow_hash_all(&headers, threads).iter().zip(&pairs) {
            assert_eq!(got, want);
        }
    }

    /// A header is solved when its hash is at or below the target (chain.js refuses only `powHash > target`).
    #[test]
    fn at_or_below_the_target() {
        let target = [0x00, 0x00, 0x0f, 0xff].iter().copied().chain([0xff; 28]).collect::<Vec<u8>>().try_into().unwrap();
        let mut hash: Hash = target;
        assert!(meets(&hash, &target));
        hash[31] = 0xfe;
        assert!(meets(&hash, &target));
        hash = target;
        hash[2] = 0x10;
        hash[31] = 0x00;
        assert!(!meets(&hash, &target));
    }

    /// The nonce is the last 8 bytes, biggest part first (block.js: fromNumber(nonce, 8)).
    #[test]
    fn nonce_is_big_endian_at_the_end() {
        let header = with_nonce(&[0u8; HEADER_SIZE], 0x0102_0304_0506_0708);
        assert_eq!(&header[NONCE_AT..], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(header[..NONCE_AT].iter().all(|&b| b == 0));
    }

    /// The card keeps ceil(N / gap) blocks of 1 KiB per try; the buffer must be at least that (review finding F1).
    #[test]
    fn scratch_fits_every_gap() {
        assert_eq!(scratch_per_hash(1), 4 << 20);
        assert_eq!(scratch_per_hash(2), 2 << 20);
        for gap in 1..=MAX_GAP {
            assert!(scratch_per_hash(gap) >= ((1 << LOG_N) + gap as usize - 1) / gap as usize * 1024);
        }
        assert_eq!(scratch_per_hash(3), 1366 * 1024);
    }
}
