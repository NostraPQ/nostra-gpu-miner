//! What a miner may hope for, said the same way by every Nostra miner and from the same numbers: this miner's speed
//! over the last 5 minutes in scrypt tries, the difficulty the node gives in /api/status (the tries one block needs on
//! average, read again and again, never fixed), and the reward the chain's rules pay the miner of a block. Plus "best
//! try": how close today's closest try came. A port of the node's own `odds.js` (node 1.0.2), which is the one rule for
//! every Nostra miner; the tests below are the rows of its `test/odds.test.js`.

/// Said once when mining starts, and in the README.
pub const LUCK: &str = "It's luck: some days bring none, some bring two. You're mining solo, so a block you find is all yours.";

/// The reward the miner of a block at `height` is paid, in units of 1/100,000,000 coin, as `rewardAt` in the node's
/// rules (chain/rules.js) gives it. None for a network this program doesn't know.
pub fn reward_units(network: &str, height: u64) -> Option<u64> {
    if height < 1 {
        return Some(0);
    }
    match network {
        // 500 million coins over halvings every 2,102,400 blocks; a quarter of each block's amount is burned.
        "nostra-mainnet-1" | "nostra-rehearsal-1" => {
            const FIRST: u64 = 500_000_000 * 100_000_000 / (2 * 2_102_400);
            let era = (height - 1) / 2_102_400;
            let scheduled = if era >= 64 { 0 } else { FIRST >> era };
            Some(scheduled * 75 / 100)
        }
        // 10 test coins a block, always, nothing burned.
        "nostra-testnet-1" | "nostra-local" => Some(10 * 100_000_000),
        _ => None,
    }
}

pub struct Odds {
    pub every_seconds: f64,
    /// The chance of at least one block in the next 24 hours: 1 − e^(−blocks a day). Not "today": at 23:00 that
    /// would overstate it.
    pub chance: f64,
    pub coins_a_day: Option<f64>,
}

/// `speed` in tries a second, `difficulty` in tries a block, `reward` in coins a block.
pub fn odds(speed: f64, difficulty: f64, reward: Option<f64>) -> Option<Odds> {
    if !(speed > 0.0 && difficulty > 0.0) {
        return None;
    }
    let blocks_a_day = speed * 86_400.0 / difficulty;
    Some(Odds {
        every_seconds: difficulty / speed,
        chance: 1.0 - (-blocks_a_day).exp(),
        coins_a_day: reward.map(|r| blocks_a_day * r),
    })
}

/// "About 1 block every 11.3 days at this speed · 8% chance in the next 24 hours · about 7.9 N a day on average"
pub fn line(o: &Odds) -> String {
    let coins = o.coins_a_day.map(|c| format!(" · about {} N a day on average", sig3(c))).unwrap_or_default();
    format!("About 1 block every {} at this speed · {} chance in the next 24 hours{coins}", wait(o.every_seconds), percent(o.chance))
}

/// odds.js `oddsWords().wait`: from a day in days, from an hour in hours (one decimal each), else whole minutes, at least 1.
fn wait(seconds: f64) -> String {
    let unit = |value: String, word: &str| format!("{value} {word}{}", if value == "1.0" || value == "1" { "" } else { "s" });
    if seconds >= 86_400.0 {
        unit(one_decimal(seconds / 86_400.0), "day")
    } else if seconds >= 3_600.0 {
        unit(one_decimal(seconds / 3_600.0), "hour")
    } else {
        unit(((seconds / 60.0).round().max(1.0) as u64).to_string(), "minute")
    }
}

/// odds.js `oddsWords().chance`.
fn percent(chance: f64) -> String {
    if chance > 0.99 {
        "over 99%".into()
    } else if chance < 0.01 {
        "under 1%".into()
    } else {
        format!("{}%", (chance * 100.0).round() as u64)
    }
}

/// One decimal, rounding halves up, thousands with a comma: toLocaleString('en-US') with 1 fraction digit.
fn one_decimal(value: f64) -> String {
    let tenths = (value * 10.0).round() as u64;
    format!("{}.{}", grouped(tenths / 10), tenths % 10)
}

/// Three significant figures, every trailing zero after the point dropped, thousands with a comma:
/// toLocaleString('en-US', { maximumSignificantDigits: 3 }). 14.5, 29.1, 50, 7.9, 0.00385, 2,540, 7,710,000.
pub fn sig3(value: f64) -> String {
    if !(value > 0.0) || !value.is_finite() {
        return "0".into();
    }
    let mut power = value.log10().floor() as i32;
    let mut digits = (value / 10f64.powi(power - 2)).round(); // 100 to 999
    if digits >= 1000.0 {
        power += 1;
        digits = (value / 10f64.powi(power - 2)).round();
    }
    let digits = digits as u64;
    if power >= 2 {
        return grouped(digits * 10u64.pow((power - 2) as u32));
    }
    let decimals = (2 - power) as usize; // places after the point
    let text = format!("{:0>width$}", digits, width = decimals + 1);
    let (whole, fraction) = text.split_at(text.len() - decimals);
    let fraction = fraction.trim_end_matches('0');
    let whole = grouped(whole.parse().expect("digits"));
    if fraction.is_empty() { whole } else { format!("{whole}.{fraction}") }
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// A 256-bit number, big-endian, as a float: precise enough to compare tries and to show percentages.
pub fn float(bytes: &[u8; 32]) -> f64 {
    bytes.iter().fold(0f64, |v, &b| v * 256.0 + b as f64)
}

/// The near-miss target: 1,000 times the block target, so a near-miss is a try worth 0.1 % of a block or more.
/// All ones if that doesn't fit in 256 bits (on a test network with a very low difficulty).
pub fn near_target(target: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut carry = 0u32;
    for i in (0..32).rev() {
        let v = target[i] as u32 * 1000 + carry;
        out[i] = v as u8;
        carry = v >> 8;
    }
    if carry > 0 {
        [0xff; 32]
    } else {
        out
    }
}

/// odds.js `tryWorth`: how much of a block a try reached, in percent to 3 significant figures (target ÷ hash).
/// 100 or more is a block; a near-miss is 0.1 or more.
pub fn worth(target: &[u8; 32], hash: &[u8; 32]) -> f64 {
    let hash = float(hash);
    if hash <= 0.0 {
        return f64::INFINITY;
    }
    let percent = 100.0 * float(target) / hash;
    sig3(percent).replace(',', "").parse().unwrap_or(percent)
}

/// odds.js `worthWords`: "14.6%", "0.00103%", never an exponent; "a block" from 100%.
pub fn worth_words(percent: f64) -> String {
    if percent >= 100.0 {
        "a block".into()
    } else {
        format!("{}%", sig3(percent))
    }
}

/// How the miner says a closest try: "14.6% of a block", or "a block".
pub fn of_a_block(percent: f64) -> String {
    let words = worth_words(percent);
    if percent >= 100.0 { words } else { format!("{words} of a block") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "every · 24 h · N a day", as the node's odds.test.js writes its rows.
    fn says(speed: f64, difficulty: f64) -> String {
        let reward = reward_units("nostra-mainnet-1", 1_648).map(|u| u as f64 / 1e8);
        let o = odds(speed, difficulty, reward).unwrap();
        format!("{} · {} · {}", wait(o.every_seconds), percent(o.chance), sig3(o.coins_a_day.unwrap()))
    }

    /// chain-1.0.2/test/odds.test.js, first test: the check numbers at the plan's difficulty and the live one of 15 Dec.
    #[test]
    fn the_node_check_numbers() {
        assert_eq!(reward_units("nostra-mainnet-1", 1_648), Some(8_918_378_994));
        let plan = 84_838_252.0;
        assert_eq!(says(160.0, plan), "6.1 days · 15% · 14.5");
        assert_eq!(says(320.0, plan), "3.1 days · 28% · 29.1");
        assert_eq!(says(550.0, plan), "1.8 days · 43% · 50");
        assert_eq!(says(28_000.0, plan), "50 minutes · over 99% · 2,540");
        let live = 312_038_975.0; // the mainnet at block 1,647
        assert_eq!(says(160.0, live), "22.6 days · 4% · 3.95");
        assert_eq!(says(320.0, live), "11.3 days · 8% · 7.9");
        assert_eq!(says(550.0, live), "6.6 days · 14% · 13.6");
        assert_eq!(says(28_000.0, live), "3.1 hours · over 99% · 691");
        assert_eq!(
            line(&odds(320.0, live, Some(89.18378994)).unwrap()),
            "About 1 block every 11.3 days at this speed · 8% chance in the next 24 hours · about 7.9 N a day on average"
        );
    }

    /// The same file, second test: the numbers behind the words, nothing without a speed or difficulty, and the edges.
    #[test]
    fn the_node_edge_rows() {
        let o = odds(320.0, 84_838_252.0, Some(89.18378994)).unwrap();
        assert!((o.every_seconds - 265_119.5375).abs() < 1e-3);
        assert!(odds(0.0, 1.0, None).is_none() && odds(5.0, 0.0, None).is_none() && odds(f64::NAN, 1.0, None).is_none());
        assert_eq!(says(1.0, 2_000_000_000.0), "23,148.1 days · under 1% · 0.00385");
        assert_eq!(says(1_000_000.0, 1_000_000.0), "1 minute · over 99% · 7,710,000");
        assert_eq!(wait(86_400.0 * 86_400.0 / 86_400.0), "1.0 day");
        assert_eq!(wait(75.0 * 60.0), "1.3 hours");
        assert_eq!(wait(3_600.0), "1.0 hour");
        assert_eq!(wait(10.0), "1 minute");
    }

    /// The same file, third test: a try's worth.
    #[test]
    fn the_node_try_worth() {
        let number = |n: u128| {
            let mut out = [0u8; 32];
            out[16..].copy_from_slice(&n.to_be_bytes());
            out
        };
        assert_eq!(worth(&number(1000), &number(1000)), 100.0);
        assert_eq!(worth(&number(1000), &number(500)), 200.0);
        assert_eq!(worth(&number(1000), &number(6849)), 14.6);
        assert_eq!(worth(&number(1000), &number(1_000_000)), 0.1);
        let mut half = [0u8; 32];
        half[0] = 0x80; // 2^255
        assert_eq!(worth(&half, &[0xff; 32]), 50.0);
        // odds.test.js, worthWords rows.
        assert_eq!(worth_words(14.6), "14.6%");
        assert_eq!(worth_words(0.00103), "0.00103%");
        assert_eq!(worth_words(1.03e-7), "0.000000103%");
        assert_eq!(worth_words(3.06e-7), "0.000000306%");
        assert_eq!(worth_words(100.0), "a block");
        assert_eq!(worth_words(130.0), "a block");
        assert_eq!(of_a_block(14.6), "14.6% of a block");
        assert_eq!(of_a_block(250.0), "a block");
        assert_eq!(worth(&number(1000), &[0u8; 32]), f64::INFINITY);
    }

    /// The same values the node's rewardAt gives (chain-1.0.0/rules.js, read 15 Dec 2026).
    #[test]
    fn rewards_as_the_node() {
        let mainnet = [(0, 0), (1, 8_918_378_994), (1_304, 8_918_378_994), (2_102_400, 8_918_378_994), (2_102_401, 4_459_189_497),
            (4_204_800, 4_459_189_497), (4_204_801, 2_229_594_748), (134_553_600, 0), (134_553_601, 0)];
        for (height, units) in mainnet {
            assert_eq!(reward_units("nostra-mainnet-1", height), Some(units), "mainnet {height}");
            assert_eq!(reward_units("nostra-rehearsal-1", height), Some(units), "rehearsal {height}");
        }
        for height in [1, 1_304, 2_102_401, 134_553_601] {
            assert_eq!(reward_units("nostra-testnet-1", height), Some(1_000_000_000));
            assert_eq!(reward_units("nostra-local", height), Some(1_000_000_000));
        }
        assert_eq!(reward_units("another-chain", 5), None);
    }

    #[test]
    fn near_target_is_a_thousand_times() {
        let mut target = [0u8; 32];
        target[3] = 0x10;
        let near = near_target(&target);
        assert!((float(&near) / float(&target) - 1000.0).abs() < 1e-9);
        assert_eq!(near_target(&[0xff; 32]), [0xff; 32]);
        assert_eq!(worth(&target, &near), 0.1);
        assert_eq!(sig3(99.96), "100");
        assert_eq!(sig3(3.0), "3");
        assert_eq!(sig3(1_234_567.0), "1,230,000");
    }
}
