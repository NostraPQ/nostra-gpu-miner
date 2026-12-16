//! Command line. Nothing here talks to a network.

mod backend;
mod heat;
mod mine;
mod node;
mod odds;
mod opencl;
mod pow;
mod selftest;

use backend::{Backend, Result};
use opencl::OpenClBackend;
use pow::{Hash, Header, HEADER_SIZE};
use std::io::Write;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage: nostra-gpu-miner <address>                    mine to this address, through your node
       nostra-gpu-miner <command> [options]
  mine <address>  --node URL (http://127.0.0.1:4210) [--blocks N]
                  --max-temp C (83)    rest the card while it is hotter than C °C (NVIDIA cards); off = no limit
  bench           --seconds S (30)                   measure each card, no node needed
  devices                                            list OpenCL GPUs, with each NVIDIA card's temperature
  selftest                                           cards against the built-in known answers
  verify          --cases N (1024) --seed S --dump FILE   GPU against the CPU on fresh random inputs
                  --headers FILE                         ... or on real headers, one in hex per line
  cpu             --seconds S (15) --threads T (all)      CPU hashes per second
options for GPU commands: --device D[,D] (every NVIDIA and AMD card)  --batch B (0 = by memory size)  --gap G (2)
  --any-device    also list OpenCL devices that aren't graphics cards (a processor driver such as POCL), for checks";

/// SplitMix64. Test inputs need to be varied and repeatable, nothing more.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn header(&mut self) -> Header {
        let mut out = [0u8; HEADER_SIZE];
        for byte in &mut out {
            *byte = self.next() as u8;
        }
        out
    }
}

/// Nonces where byte order, word width or wrapping mistakes would show.
fn edge_nonces() -> Vec<u64> {
    let mut all = vec![0, 1, 2, u64::MAX, u64::MAX - 1];
    for bit in [7, 8, 15, 16, 24, 31, 32, 40, 48, 53, 56, 63] {
        let at = 1u64 << bit;
        all.extend([at - 1, at, at + 1]);
    }
    all
}

struct Args(Vec<String>);

impl Args {
    fn text(&self, name: &str) -> Option<&str> {
        let at = self.0.iter().position(|a| a == name)?;
        self.0.get(at + 1).map(String::as_str)
    }

    fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T> {
        match self.text(name) {
            None => Ok(default),
            Some(v) => v.parse().map_err(|_| format!("{name} needs a number")),
        }
    }

    /// The cards named by --device, or every NVIDIA and AMD card.
    fn devices(&self) -> Result<Vec<usize>> {
        if let Some(list) = self.text("--device") {
            return list.split(',').map(|d| d.parse().map_err(|_| "--device needs numbers".to_string())).collect();
        }
        let chosen: Vec<usize> = opencl::devices()?
            .iter()
            .enumerate()
            .filter(|(_, d)| d.vendor.contains("NVIDIA") || d.vendor.contains("Advanced Micro Devices"))
            .map(|(i, _)| i)
            .collect();
        if chosen.is_empty() {
            return Err("no NVIDIA or AMD card found; see `devices` and --device".into());
        }
        Ok(chosen)
    }

    fn card(&self, device: usize) -> Result<OpenClBackend> {
        let gpu = opencl::open(device, self.number("--batch", 0)?, self.number("--gap", 2)?)?;
        eprintln!("{}", gpu.describe());
        Ok(gpu)
    }

    fn gpu(&self) -> Result<OpenClBackend> {
        self.card(self.devices()?[0])
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const L: usize>(text: &str) -> Result<[u8; L]> {
    if text.len() != L * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("expected {} hex characters", L * 2));
    }
    let mut out = [0u8; L];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

fn now_seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

fn verify(args: &Args) -> Result<()> {
    let cases: usize = args.number("--cases", 1024)?;
    let seed: u64 = args.number("--seed", now_seed())?;
    let mut rng = Rng(seed);
    let edges = edge_nonces();

    let headers: Vec<Header> = if let Some(path) = args.text("--headers") {
        // Real headers, one in hex per line, such as every mainnet block from tools/mainnet_headers.mjs.
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let all = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(unhex::<HEADER_SIZE>).collect::<Result<Vec<_>>>()?;
        if all.is_empty() {
            return Err(format!("{path}: no headers"));
        }
        println!("{} headers from {path}", all.len());
        all
    } else {
        // Every input has a random header. The leading ones also take each edge nonce, the rest a random nonce.
        let mut all: Vec<Header> = (0..cases).map(|_| rng.header()).collect();
        for (header, &nonce) in all.iter_mut().zip(&edges) {
            *header = pow::with_nonce(header, nonce);
        }
        // Two fixed patterns, to catch padding or carry mistakes.
        all.push([0u8; HEADER_SIZE]);
        all.push([0xff; HEADER_SIZE]);
        println!("seed {seed}, {} inputs, {} of them with edge nonces", all.len(), edges.len().min(cases));
        all
    };

    let mut gpu = args.gpu()?;
    let from_gpu = gpu.hash(&headers)?;
    let from_cpu = pow::pow_hash_all(&headers, cores());
    let wrong = from_gpu.iter().zip(&from_cpu).filter(|(a, b)| a != b).count();
    println!("hash_batch: {} compared, {wrong} different", headers.len());
    if wrong > 0 {
        return Err("GPU and CPU disagree".into());
    }

    // The search kernel builds the nonce itself. For each window the CPU ranks the hashes, then the GPU is asked
    // with a target equal to the lowest one (it must name that nonce) and one below it (it must find nothing).
    let window = 64.min(gpu.batch_size());
    let mut starts = vec![0, (1u64 << 32) - 20, (1u64 << 56) - 20, u64::MAX - 20, u64::MAX - window as u64 + 1];
    starts.extend((0..11).map(|_| rng.next()));
    for &start in &starts {
        let base = rng.header();
        let inputs: Vec<Header> = (0..window).map(|i| pow::with_nonce(&base, start.wrapping_add(i as u64))).collect();
        let hashes = pow::pow_hash_all(&inputs, cores());
        let (at, lowest) = hashes.iter().enumerate().min_by_key(|(_, h)| **h).expect("window is not empty");
        let expected = start.wrapping_add(at as u64);
        let got = gpu.search(&base, start, window, lowest)?;
        if got != Some(expected) {
            return Err(format!("search from {start}: expected {expected}, got {got:?}"));
        }
        let got = gpu.search(&base, start, window, &below(lowest))?;
        if got.is_some() {
            return Err(format!("search from {start}: found {got:?} below the lowest hash"));
        }
    }
    println!("search: {} windows of {window} nonces agree with the CPU", starts.len());

    if let Some(path) = args.text("--dump") {
        let mut file = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| e.to_string())?);
        for (header, hash) in headers.iter().zip(&from_gpu) {
            writeln!(file, "{} {}", hex(header), hex(hash)).map_err(|e| e.to_string())?;
        }
        println!("GPU results written to {path}");
    }
    Ok(())
}

/// The target one less than `hash`.
fn below(hash: &Hash) -> Hash {
    let mut out = *hash;
    for byte in out.iter_mut().rev() {
        let (value, borrowed) = byte.overflowing_sub(1);
        *byte = value;
        if !borrowed {
            break;
        }
    }
    out
}

fn bench(args: &Args) -> Result<()> {
    let seconds: f64 = args.number("--seconds", 30.0)?;
    for device in args.devices()? {
        let mut gpu = args.card(device)?;
        selftest::run(&mut gpu)?;
        let header = Rng(random_u64()).header();
        let batch = gpu.batch_size();
        let none = [0u8; 32];
        gpu.search(&header, 0, batch, &none)?; // warm up, not counted
        let (start, mut done, mut slowest) = (Instant::now(), 0u64, 0f64);
        while start.elapsed().as_secs_f64() < seconds {
            let one = Instant::now();
            gpu.search(&header, done + batch as u64, batch, &none)?;
            slowest = slowest.max(one.elapsed().as_secs_f64());
            done += batch as u64;
        }
        let took = start.elapsed().as_secs_f64();
        println!("card {device}: {done} hashes in {took:.1} s = {:.0} H/s (slowest batch {slowest:.2} s)", done as f64 / took);
    }
    Ok(())
}

fn cpu(args: &Args) -> Result<()> {
    let seconds: f64 = args.number("--seconds", 15.0)?;
    let threads: usize = args.number("--threads", cores())?;
    let header = Rng(random_u64()).header();
    let start = Instant::now();
    let done: u64 = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads as u64)
            .map(|t| {
                scope.spawn(move || {
                    let mut n = 0u64;
                    while start.elapsed().as_secs_f64() < seconds {
                        std::hint::black_box(pow::pow_hash(&pow::with_nonce(&header, (t << 56) + n)));
                        n += 1;
                    }
                    n
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().expect("worker")).sum()
    });
    let took = start.elapsed().as_secs_f64();
    println!("CPU, {threads} threads: {done} hashes in {took:.1} s = {:.0} H/s", done as f64 / took);
    Ok(())
}

/// A number that differs from run to run and from call to call: the standard library's randomly keyed hasher.
fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(now_seed());
    hasher.finish()
}

fn mine(args: &Args) -> Result<()> {
    let address_text = args
        .0
        .first()
        .filter(|a| a.starts_with("0x"))
        .map(String::as_str)
        .or_else(|| args.text("--address"))
        .ok_or("mine needs your address: nostra-gpu-miner mine 0x...")?;
    let address: [u8; 32] = unhex(address_text.strip_prefix("0x").ok_or("an address starts with 0x")?)
        .map_err(|_| "an address is 0x and 64 hex characters".to_string())?;
    let max_temp = match args.text("--max-temp") {
        None => Some(heat::DEFAULT_LIMIT),
        Some("off") => None,
        Some(text) => match text.parse::<u32>() {
            Ok(c) if (heat::LOWEST_LIMIT..=heat::HIGHEST_LIMIT).contains(&c) => Some(c),
            _ => return Err(format!("--max-temp needs a number of degrees from {} to {}, or off", heat::LOWEST_LIMIT, heat::HIGHEST_LIMIT)),
        },
    };
    mine::run(mine::Options {
        address,
        node: node::Node::new(args.text("--node").unwrap_or("http://127.0.0.1:4210"))?,
        devices: args.devices()?,
        batch: args.number("--batch", 0)?,
        gap: args.number("--gap", 2)?,
        blocks: args.number("--blocks", 0)?,
        max_temp,
    })
}

fn main() {
    let mut raw: Vec<String> = std::env::args().skip(1).collect();
    if let Some(at) = raw.iter().position(|a| a == "--any-device") {
        raw.remove(at);
        opencl::ANY_DEVICE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // `nostra-gpu-miner 0x...` is short for `mine 0x...`.
    let command = match raw.first() {
        None => String::new(),
        Some(a) if a.starts_with("0x") => "mine".into(),
        Some(_) => raw.remove(0),
    };
    let args = Args(raw);
    let result = match command.as_str() {
        "mine" => mine(&args),
        "devices" => opencl::devices().map(|all| {
            let alone = all.iter().filter(|d| d.nvidia()).count() == 1;
            for (i, d) in all.iter().enumerate() {
                let degrees = heat::Sensor::find(d.nvidia(), d.pci, alone).ok().and_then(|s| s.read());
                let degrees = degrees.map(|c| format!(", {c} °C")).unwrap_or_default();
                println!("{i}: {} ({}), {} MiB{degrees}", d.name, d.vendor, d.memory >> 20);
            }
        }),
        "selftest" => args.devices().and_then(|all| {
            for device in all {
                selftest::run(&mut args.card(device)?)?;
            }
            Ok(())
        }),
        "verify" => verify(&args),
        "bench" => bench(&args),
        "cpu" => cpu(&args),
        _ => Err(USAGE.into()),
    };
    if let Err(why) = result {
        eprintln!("{why}");
        std::process::exit(1);
    }
}
