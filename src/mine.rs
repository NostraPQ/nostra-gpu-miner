//! Mining: one thread watches the node, one thread per card hashes, and the main thread checks and sends finds.

use crate::backend::{Backend, Result};
use crate::node::{Node, Work};
use crate::opencl::{self, OpenClBackend};
use crate::pow::{self, Hash};
use crate::heat::{Guard, Sensor, View};
use crate::{hex, odds, selftest};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WATCH: Duration = Duration::from_millis(500); // how often the node is asked for its newest block
const REFRESH: Duration = Duration::from_secs(10); // new time and payments, as often as the node makes them
const BETWEEN_WORK: Duration = Duration::from_millis(600); // the node gives work 120 times a minute
const MINUTE: Duration = Duration::from_secs(60);
const SENDS_PER_MINUTE: usize = 19; // the node takes 20 solved headers a minute; a block is never held back below that
const REPORT: Duration = Duration::from_secs(10);
const ODDS_EVERY: Duration = Duration::from_secs(60);
const SPEED_OVER: Duration = Duration::from_secs(300); // the odds use the speed of the last 5 minutes
const SAMPLES: usize = 2; // near-misses per batch sent for a processor check
const CHECKS_PER_SECOND: u32 = 2; // processor checks of near-misses, beyond every new closest try

type Job = Arc<RwLock<Option<Arc<Work>>>>;

/// What the node said last, for the odds line.
#[derive(Clone)]
struct Chain {
    network: String,
    height: u64,
    difficulty: Option<f64>,
}
type Facts = Arc<RwLock<Option<Chain>>>;

struct Find {
    card: usize,
    work: Arc<Work>,
    nonce: u64,
}

/// One batch's closest try and near-misses, from the top 64 bits of each hash.
struct Batch {
    card: usize,
    work: Arc<Work>,
    near: u64,
    best: (u64, u64), // nonce, top bits
    samples: Vec<(u64, u64)>,
}

enum Message {
    Find(Find),
    Batch(Batch),
}

/// Asks the node often, and keeps `job` at work on its newest block, or empty while it is not ready.
fn watch(node: Node, address: [u8; 32], job: Job, facts: Facts) {
    let mut asked: Option<Instant> = None;
    let mut said: Option<(String, Instant)> = None;
    let mut say = |key: &str, text: String| {
        if said.as_ref().is_none_or(|(k, at)| k != key || at.elapsed() >= REPORT) {
            println!("{text}");
            said = Some((key.to_string(), Instant::now()));
        }
    };
    loop {
        let began = Instant::now();
        let status = node.status();
        if let Ok(status) = &status {
            *facts.write().expect("facts lock") =
                Some(Chain { network: status.network.clone(), height: status.height, difficulty: status.difficulty });
        }
        match status {
            Ok(status) if status.ready() => {
                let current = job.read().expect("job lock").clone();
                let new_block = current.as_ref().is_none_or(|w| w.previous() != status.tip);
                let old = asked.is_none_or(|at| at.elapsed() >= REFRESH);
                if (new_block || old) && asked.is_none_or(|at| at.elapsed() >= BETWEEN_WORK) {
                    asked = Some(Instant::now());
                    match node.work(&address) {
                        Ok(work) => {
                            if new_block {
                                say(&status.tip, format!("mining block {} on {}", status.height + 1, status.network));
                            }
                            *job.write().expect("job lock") = Some(Arc::new(work));
                        }
                        Err(why) => {
                            *job.write().expect("job lock") = None;
                            say("work", why);
                        }
                    }
                }
            }
            Ok(status) => {
                *job.write().expect("job lock") = None;
                say(
                    "sync",
                    format!(
                        "waiting for the node to have the whole chain: {} block {}, {:.1}% of the work heard of, {} peer(s)",
                        status.network,
                        status.height,
                        status.progress * 100.0,
                        status.peers
                    ),
                );
            }
            Err(why) => {
                *job.write().expect("job lock") = None;
                say("status", why);
            }
        }
        sleep(WATCH.saturating_sub(began.elapsed()));
    }
}

fn hash_loop(
    card: usize,
    mut gpu: OpenClBackend,
    mut nonce: u64,
    job: Job,
    hashes: Arc<AtomicU64>,
    messages: Sender<Result<Message>>,
    mut guard: Guard,
) {
    let batch = gpu.batch_size();
    let mut resting = Duration::ZERO;
    loop {
        sleep(resting); // the heat limit: the card rests between batches while it is too hot
        let Some(work) = job.read().expect("job lock").clone() else {
            sleep(Duration::from_millis(100));
            continue;
        };
        let start = nonce;
        let began = Instant::now();
        let (found, tops) = match gpu.search(&work.header, start, batch, &work.target).and_then(|found| Ok((found, gpu.tops(batch)?))) {
            Ok(answer) => answer,
            Err(why) => {
                let _ = messages.send(Err(format!("card {card}: {why}")));
                return;
            }
        };
        resting = guard.after(began.elapsed());
        hashes.fetch_add(batch as u64, Ordering::Relaxed);
        nonce = nonce.wrapping_add(batch as u64);
        if let Some(nonce) = found {
            if messages.send(Ok(Message::Find(Find { card, work: work.clone(), nonce }))).is_err() {
                return;
            }
        }
        let near_top = u64::from_be_bytes(odds::near_target(&work.target)[..8].try_into().expect("8 bytes"));
        let (near, best, samples) = scan(&tops, start, near_top);
        if messages.send(Ok(Message::Batch(Batch { card, work, near, best, samples }))).is_err() {
            return;
        }
    }
}

/// A batch's near-misses (top bits at or under `near_top`), its closest try and a few near-misses to check, as
/// (count, (nonce, top), samples). The nonce of try i is `start + i`, wrapping past 2^64 - 1.
fn scan(tops: &[u64], start: u64, near_top: u64) -> (u64, (u64, u64), Vec<(u64, u64)>) {
    let (mut near, mut best, mut samples) = (0u64, (start, u64::MAX), Vec::new());
    for (i, &top) in tops.iter().enumerate() {
        let at = start.wrapping_add(i as u64);
        if top < best.1 {
            best = (at, top);
        }
        if top <= near_top {
            near += 1;
            if samples.len() < SAMPLES {
                samples.push((at, top));
            }
        }
    }
    (near, best, samples)
}

/// Today's number in days since 1970, UTC: the closest try and the near-misses start again at 00:00 UTC.
fn utc_day() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}

/// The processor's hash of a try the card reported, which must have the same top 64 bits.
fn check_try(card: usize, work: &Work, nonce: u64, top: u64) -> Result<Hash> {
    let hash = pow::pow_hash(&pow::with_nonce(&work.header, nonce));
    if u64::from_be_bytes(hash[..8].try_into().expect("8 bytes")) != top {
        return Err(format!("card {card}: the CPU check disagrees with the card on nonce {nonce}; stopping, the card may be faulty"));
    }
    Ok(hash)
}

pub struct Options {
    pub address: [u8; 32],
    pub node: Node,
    pub devices: Vec<usize>,
    pub batch: usize,
    pub gap: u32,
    /// Stop after this many accepted blocks; 0 = run until stopped.
    pub blocks: u64,
    /// The heat limit in °C; nothing = off.
    pub max_temp: Option<u32>,
}

/// The temperature part of the status line: each card's degrees, and how much of the time it hashes when the heat
/// limit slows it.
fn heat_words(views: &[Arc<View>], limit: Option<u32>) -> String {
    let read: Vec<String> = views.iter().filter_map(|v| v.degrees().map(|d| format!("{d} °C"))).collect();
    if read.is_empty() {
        return String::new();
    }
    let slowest = views.iter().map(|v| v.percent()).min().unwrap_or(100);
    match limit {
        Some(limit) if slowest < 100 => format!(" | {} (heat limit {limit} °C: hashing {slowest}% of the time)", read.join(", ")),
        _ => format!(" | {}", read.join(", ")),
    }
}

pub fn run(options: Options) -> Result<()> {
    // Every card is checked against the known answers before any of them mines.
    let mut cards = Vec::new();
    for (card, &device) in options.devices.iter().enumerate() {
        let mut gpu = opencl::open(device, options.batch, options.gap)?;
        println!("card {card}: {}", gpu.describe());
        selftest::run(&mut gpu).map_err(|why| format!("card {card}: {why}"))?;
        cards.push(gpu);
    }

    // The heat limit: NVIDIA cards are read through their driver. Other cards can't be, and are not slowed.
    let alone = cards.iter().filter(|gpu| gpu.nvidia).count() == 1;
    let mut guards = Vec::new();
    for (card, gpu) in cards.iter().enumerate() {
        let sensor = Sensor::find(gpu.nvidia, gpu.pci, alone);
        let why = sensor.as_ref().err().cloned().unwrap_or_else(|| "the reading failed".into());
        let mut guard = Guard::new(card, sensor.ok(), options.max_temp);
        match (guard.first_reading(), options.max_temp) {
            (Some(degrees), Some(limit)) => {
                println!("card {card}: {degrees} °C now; heat limit {limit} °C, so it rests between batches while hotter (--max-temp to change)")
            }
            (Some(degrees), None) => println!("card {card}: {degrees} °C now; the heat limit is off, so watch its temperature yourself"),
            (None, _) => println!(
                "card {card}: its temperature can't be read ({why}), so the heat limit can't work for it: watch its temperature yourself"
            ),
        }
        guards.push(guard);
    }
    let views: Vec<Arc<View>> = guards.iter().map(|g| g.view.clone()).collect();

    let job: Job = Arc::default();
    let facts: Facts = Arc::default();
    let (messages, inbox) = channel();
    let counters: Vec<Arc<AtomicU64>> = cards.iter().map(|_| Arc::default()).collect();
    for ((card, gpu), guard) in cards.into_iter().enumerate().zip(guards) {
        let (job, hashes, messages) = (job.clone(), counters[card].clone(), messages.clone());
        let start = crate::random_u64();
        println!("card {card}: starting at nonce {start}");
        std::thread::spawn(move || hash_loop(card, gpu, start, job, hashes, messages, guard));
    }
    {
        let (node, job, facts, address) = (options.node.clone(), job.clone(), facts.clone(), options.address);
        std::thread::spawn(move || watch(node, address, job, facts));
    }

    let (mut accepted, mut refused) = (0u64, 0u64);
    let mut sends: VecDeque<Instant> = Default::default(); // sends in the last minute
    let mut solved_on = String::new(); // the block we already built on, so it is not solved twice
    let mut report = Instant::now();
    let mut odds_at: Option<Instant> = None;
    let mut before = vec![0u64; counters.len()];
    let mut best = 0f64; // highest total speed seen
    let mut speed_log: VecDeque<(Instant, u64)> = VecDeque::from([(Instant::now(), 0)]); // all cards' tries over time
    // Best try: today's closest try (in % of a block) and near-misses, kept on this computer only.
    let (mut day, mut closest, mut near_today) = (utc_day(), 0f64, 0u64);
    let (mut checks_second, mut checks) = (Instant::now(), 0u32);
    loop {
        match inbox.recv_timeout(Duration::from_millis(500)) {
            Ok(Ok(Message::Find(find))) => {
                let previous = find.work.previous();
                let current = job.read().expect("job lock").as_ref().map(|w| w.previous());
                if previous == solved_on || current.as_ref() != Some(&previous) {
                    continue; // the chain has moved on
                }
                let solved = pow::with_nonce(&find.work.header, find.nonce);
                // Every find is checked on the CPU before it leaves this computer.
                let hash = pow::pow_hash(&solved);
                if !pow::meets(&hash, &find.work.target) {
                    return Err(format!(
                        "card {}: the CPU check rejects nonce {}; stopping, the card may be faulty",
                        find.card, find.nonce
                    ));
                }
                // A block goes out at once. Only near the node's limit does it wait, and then the chain may have moved on.
                while sends.front().is_some_and(|at| at.elapsed() >= MINUTE) {
                    sends.pop_front();
                }
                if sends.len() >= SENDS_PER_MINUTE {
                    sleep(MINUTE.saturating_sub(sends[0].elapsed()));
                    sends.pop_front();
                    if job.read().expect("job lock").as_ref().map(|w| w.previous()) != Some(previous.clone()) {
                        continue;
                    }
                }
                sends.push_back(Instant::now());
                match options.node.submit(&solved) {
                    Ok((height, id)) => {
                        accepted += 1;
                        solved_on = previous;
                        println!("BLOCK {height} accepted by the node (card {}), id {id}", find.card);
                        println!("  hash   {}", hex(&hash));
                        println!("  header {}", hex(&solved));
                        if options.blocks > 0 && accepted >= options.blocks {
                            return Ok(());
                        }
                    }
                    Err(why) => {
                        refused += 1;
                        println!("block not accepted: {why}");
                    }
                }
            }
            Ok(Ok(Message::Batch(b))) => {
                if utc_day() != day {
                    (day, closest, near_today) = (utc_day(), 0.0, 0);
                    println!("a new UTC day: closest try and near-misses start again");
                }
                near_today += b.near;
                // A new closest try is checked on the processor before it is shown.
                let (nonce, top) = b.best;
                let estimate = 100.0 * odds::float(&b.work.target) / ((top as f64 + 0.5) * 2f64.powi(192));
                if closest < 100.0 && estimate > closest * 0.999 {
                    let hash = check_try(b.card, &b.work, nonce, top)?;
                    let worth = odds::worth(&b.work.target, &hash);
                    if worth > closest {
                        closest = worth;
                        if worth >= 0.1 {
                            println!("closest try today: {} (card {})", odds::of_a_block(worth), b.card);
                        }
                    }
                }
                // And a few near-misses a second: a card that starts to give wrong answers is stopped.
                if checks_second.elapsed() >= Duration::from_secs(1) {
                    (checks_second, checks) = (Instant::now(), 0);
                }
                for &(nonce, top) in &b.samples {
                    if checks < CHECKS_PER_SECOND {
                        checks += 1;
                        check_try(b.card, &b.work, nonce, top)?;
                    }
                }
            }
            Ok(Err(why)) => return Err(why),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("every card has stopped".into()),
        }
        if report.elapsed() >= REPORT {
            let seconds = report.elapsed().as_secs_f64();
            report = Instant::now();
            let speeds: Vec<f64> = counters
                .iter()
                .zip(&mut before)
                .map(|(counter, before)| {
                    let now = counter.load(Ordering::Relaxed);
                    let speed = (now - *before) as f64 / seconds;
                    *before = now;
                    speed
                })
                .collect();
            let total: f64 = speeds.iter().sum();
            let each = if speeds.len() > 1 {
                format!(" ({})", speeds.iter().map(|s| format!("{s:.0}")).collect::<Vec<_>>().join(" + "))
            } else {
                String::new()
            };
            let current = job.read().expect("job lock").clone();
            best = best.max(total);
            let slowed = views.iter().any(|v| v.percent() < 100);
            if current.is_some() && total < best / 2.0 && !slowed {
                println!("speed is less than half of what it was: is another program using the card? Restart or lower --batch");
            }
            let tries: u64 = counters.iter().map(|c| c.load(Ordering::Relaxed)).sum();
            if current.is_none() {
                speed_log.clear(); // waiting for the node: the average starts again when mining does
            }
            speed_log.push_back((Instant::now(), tries));
            while speed_log.len() > 2 && speed_log[1].0.elapsed() >= SPEED_OVER {
                speed_log.pop_front();
            }
            let heat = heat_words(&views, options.max_temp);
            match current {
                Some(_) => println!(
                    "{total:.0} H/s{each}{heat} | blocks: {accepted} accepted, {refused} refused | closest try today {}, near-misses {near_today}",
                    odds::of_a_block(closest)
                ),
                None => println!("{total:.0} H/s{each}{heat} | blocks: {accepted} accepted, {refused} refused | waiting"),
            }
            // The odds line, from the speed of the last 5 minutes, the node's difficulty and the rules' reward.
            let (since, then) = speed_log[0];
            let average = (tries - then) as f64 / since.elapsed().as_secs_f64().max(1.0);
            let chain = facts.read().expect("facts lock").clone();
            if current.is_some() && since.elapsed() >= Duration::from_secs(30) && odds_at.is_none_or(|at| at.elapsed() >= ODDS_EVERY) {
                if let Some(chain) = chain {
                    let reward = odds::reward_units(&chain.network, chain.height + 1).map(|u| u as f64 / 1e8);
                    if let Some(o) = chain.difficulty.and_then(|d| odds::odds(average, d, reward)) {
                        println!("{}", odds::line(&o));
                        if odds_at.is_none() {
                            println!("{}", odds::LUCK);
                        }
                        odds_at = Some(Instant::now());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At the mainnet's difficulty a near-miss is rare: the scan counts exactly those at or under the near target,
    /// keeps the lowest top as the closest try, and its nonces wrap like the card's.
    #[test]
    fn scan_counts_near_misses_and_the_closest_try() {
        let mut target = [0u8; 32];
        target[3] = 0x33; // about 2^256 / 84 million, the mainnet's difficulty on 15 Dec
        let near_top = u64::from_be_bytes(odds::near_target(&target)[..8].try_into().unwrap());
        let block_top = u64::from_be_bytes(target[..8].try_into().unwrap());
        let tops = [u64::MAX / 3, near_top + 1, near_top, block_top * 7, u64::MAX, near_top / 2];
        let (near, best, samples) = scan(&tops, u64::MAX - 2, near_top);
        assert_eq!(near, 3); // near_top, block_top * 7 and near_top / 2; near_top + 1 is just over
        assert_eq!(best, (0, block_top * 7)); // index 3: 2^64 - 3 + 3 wraps to 0
        assert_eq!(samples, vec![(u64::MAX, near_top), (0, block_top * 7)]);
        assert!(odds::worth(&target, &{ let mut h = [0u8; 32]; h[..8].copy_from_slice(&(block_top * 7).to_be_bytes()); h }) > 14.0);
    }
}
