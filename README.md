# Nostra GPU miner

> **Not released.** Nostra's mainnet moves to RandomX proof of work with node 1.1.0, which is built for ordinary processors, so this GPU miner for the current scrypt proof of work will not be released. The code stays here as a reference. To mine Nostra, see https://nostra.sh/miner.

Mine Nostra coins on your NVIDIA graphics card, through your own Nostra node.

- Open source, MIT licence. No account, no pool, no fee, no hidden address.
- It needs your **address** and nothing else. It never asks for your 24 words.
- It talks only to your own node, on your own computer.

Nostra's mining is scrypt with 4 MB per try (N = 4096, r = 8). A graphics card does many tries at once, so one card is
worth many processors. See [What it means for the network](#what-it-means-for-the-network) before you start.

**Use the GPU you already have. Don't buy or rent GPUs for this: node 1.1.0 and later switch the mainnet to RandomX, a mining algorithm built for ordinary processors, at block 17,180, and from that switch this miner can't mine mainnet blocks. The release and the switch block are announced first.**

**Mining makes your card hot**, for as long as it runs. The miner has a heat limit, on by default: above 83 °C the card
rests between batches. See [Heat](#heat-power-laptops).

## What you need

| | |
|---|---|
| Card | NVIDIA RTX 30 or 40 series, at least 4 GB of memory. Tested so far: RTX 4060 Laptop GPU (Windows). Other NVIDIA cards with OpenCL 1.2 should work. AMD: not tested yet |
| Driver | The normal NVIDIA driver (Game Ready or Studio), recent. **No CUDA toolkit needed**: the miner uses OpenCL, which comes with the driver |
| System | Windows 10 or 11 (64-bit), or Linux (64-bit, glibc 2.28 or newer: Ubuntu 20.04 and later, Debian 10 and later, Fedora, Arch) |
| Node | A Nostra node, version 1.0.0 or later, on the same computer. It is free and takes about five minutes: see [Mine from the terminal](https://docs.nostra.sh/mine-in-the-terminal), steps 1 to 3 |

## Start mining

**1. Start your node** and leave its window open:

```
nostra node
```

The first time, it downloads and checks the whole chain. The miner waits for that by itself.

**2. Download the miner** for your system from the release page, with the `SHA256SUMS` file next to it, and check the
download (the two values must be the same):

| Windows (PowerShell) | Linux |
|---|---|
| `Get-FileHash nostra-gpu-miner-0.1.0-windows-x64.zip` | `sha256sum -c SHA256SUMS --ignore-missing` |

Unpack it anywhere.

**3. Start it** with your address. Your wallet shows it (`nostra wallet address`, or the wallet app). It starts with 0x.

| Windows: double-click `mine.bat` and paste your address, or in PowerShell in that folder | Linux, in a terminal in that folder |
|---|---|
| `.\nostra-gpu-miner.exe 0xYOUR_ADDRESS` | `./nostra-gpu-miner 0xYOUR_ADDRESS` |

Stop it at any time with **Ctrl+C**. Nothing is lost: every block you found is already in the chain.

### What you see

For example (numbers differ per card and per day):

```
card 0: NVIDIA GeForce RTX 4060 Laptop GPU: batch 3072, lookup gap 2, scratchpad 6144 MiB in 3 buffer(s)
self-test passed: 1002 known answers on 3072 hashes, 4 nonce windows
card 0: 52 °C now; heat limit 83 °C, so it rests between batches while hotter (--max-temp to change)
card 0: starting at nonce 9201733586140220339
mining block 1670 on nostra-mainnet-1
card 0: 84 °C, over the heat limit of 83 °C: it rests between batches until it cools (--max-temp to change)
11900 H/s | 82 °C (heat limit 83 °C: hashing 85% of the time) | blocks: 0 accepted, 0 refused | closest try today 3.2% of a block, near-misses 3
About 1 block every 7.6 hours at this speed · 96% chance in the next 24 hours · about 280 N a day on average
It's luck: some days bring none, some bring two. You're mining solo, so a block you find is all yours.
closest try today: 41.3% of a block (card 0)
BLOCK 1688 accepted by the node (card 0), id 3be1…
```

The status line every 10 seconds shows your speed, the card's temperature and, while the heat limit slows it, how much
of the time it still hashes.

Finding a block is chance. The time shown is an average, not a countdown: you may find two in an hour, or none in a
day. Each block pays you three quarters of the block reward plus its fees; the other quarter is burned. A block's
coins can be spent 20 blocks later. Your node, the wallet and [the explorer](https://explorer.nostra.sh) show them.

### Your odds and your closest try

Every minute the miner says what you may hope for, in the same words and from the same numbers as every Nostra miner:
your speed over the last 5 minutes, the difficulty your node reports (read again every minute: it follows the
network's power), and the reward the chain's rules pay for a block.

- **About 1 block every …** is the average wait: the tries a block needs divided by your tries a second.
- **… chance in the next 24 hours** is the chance of at least one block in the coming 24 hours at this speed.
- **About … N a day** is the average. Real days vary: some bring none, some bring two.

Each try is worth part of a block: the block's target divided by the try's hash. **Closest try today** is your best
one, and a **near-miss** is a try worth 0.1% of a block or more. Both start again at 00:00 UTC, stay on your computer
and are never sent anywhere. A new closest try is hashed again on the processor before it is shown.

## What it does for you, by default

- **Keeps the card under 83 °C.** While a card is hotter, it rests between batches until it cools: it mines a bit
  slower, and doesn't stop. See [Heat](#heat-power-laptops).
- **Checks the card first.** At every start each card must give the same results as the processor for 1,002 known
  answers, made with the node's own scrypt. If one doesn't, the miner stops and says so. Nothing is mined on a card that
  gets the maths wrong.
- **Checks every block twice.** Each block a card finds is hashed again on the processor before it is sent.
- **Keeps checking the card.** Every new closest try and a few near-misses a second are hashed again on the
  processor too. If the card ever disagrees, the miner stops and says so.
- **Waits for your node.** It mines only when your node has the whole chain and talks to other nodes, so no work is
  wasted on an old chain.
- **Moves on fast.** It asks your node for its newest block twice a second and switches to the new block at once.
- **Leaves room for your desktop.** It keeps 2 GB of card memory free and picks the fastest batch size that fits.
- **Only your address.** It refuses work from the node that would pay any other address.
- **No network of its own.** It connects to your node (`127.0.0.1:4210`) and to nothing else. No updates, no statistics,
  no telemetry.

## Measure your card

```
nostra-gpu-miner bench
```

No node is needed. It runs the self-test, then mines on random data for 30 seconds and prints the tries a second (the
heat limit doesn't apply here: it is short). On the team's test laptop (RTX 4060 Laptop GPU, Windows) it showed about
15,500 while the card was cool. Over 24 hours of mining on the testnet, before the heat limit was added, it averaged about
13,600. With the heat limit a hot laptop card mines slower: the status line shows how much of the time it hashes.

## Options

| Option | Meaning |
|---|---|
| `--node URL` | your node's API (default `http://127.0.0.1:4210`, the mainnet) |
| `--device 0,1` | the cards to use. Default: every NVIDIA and AMD card. `devices` lists them |
| `--batch N` | tries worked on at once per card. Default 0: a few sizes are measured at start and the fastest is kept |
| `--gap G` | memory saving, 1 to 16 (default 2). Higher uses less card memory and more arithmetic. Measure with `bench` before changing it |
| `--max-temp C` | the heat limit in °C, from 50 to 95 (default 83). `--max-temp off` turns it off: see [Heat](#heat-power-laptops) first |
| `--blocks N` | stop after N accepted blocks |

Other commands: `devices` (list the cards, with each NVIDIA card's temperature), `selftest` (the start-up check alone), `verify` (card against processor on
new random inputs, or on real headers with `--headers FILE`), `cpu` (your processor's speed, to compare). `--any-device` also offers OpenCL devices that
aren't graphics cards, such as POCL on a processor: for checking the kernel, far too slow to mine with.

## Heat, power, laptops

**Mining makes your card hot.** It works at full load for as long as the miner runs, for hours or days. In the team's
24-hour test on a laptop (RTX 4060 Laptop GPU), before the miner had a heat limit, the card reached 90 °C and spent more than five
and a half hours at 87 °C or above. Heat like that, day after day, wears out fans and parts sooner, and a laptop gets
loud and hot to the touch.

So the miner has a **heat limit, on by default: 83 °C.** It reads each card's temperature about once a second, through
the NVIDIA driver (the same reading `nvidia-smi` shows). While the card is hotter than the limit, it rests between
batches until it cools. It mines a bit slower and doesn't stop. Five degrees over the limit (88 °C) it nearly pauses.

- `--max-temp 75` keeps the card cooler, and mines slower.
- `--max-temp off` turns the limit off. Only do that on a desktop whose cooling you trust, and watch the temperature.
- The limit can only read NVIDIA cards. For any other card the miner says so when it starts: then watch the
  temperature yourself.
- The limit doesn't replace common sense. Don't mine on a laptop on a bed or a sofa, keep the vents free, and stop if
  the computer gets too hot to touch.

A lower power limit takes off heat and noise too; measure the difference with `bench`.

- **Laptop:** plug it in, keep the vents free, raise the back a little. In the maker's tool (Armoury Crate, Lenovo Vantage,
  Omen Gaming Hub and so on) choose a quieter mode such as "Balanced" or "Silent": it usually lowers the card's power limit.
- **Desktop, Windows:** in MSI Afterburner, set "Power Limit" to 70 to 80 % and press Apply.
- **Desktop, Linux:** `nvidia-smi -q -d POWER` shows your card's default power and the range it allows. Then for example
  `sudo nvidia-smi -pl 150` sets 150 W until the next restart: about three quarters of the default is a good start.
- **Watch it:** `nvidia-smi --query-gpu=temperature.gpu,power.draw --format=csv -l 5` prints the temperature and power
  every 5 seconds (Windows and Linux).

Mining while you play a game slows both.

## If something goes wrong

| Message | What to do |
|---|---|
| `cannot load OpenCL.dll` or `cannot load libOpenCL.so.1` | Install or update the NVIDIA driver. On Linux also the OpenCL loader: `sudo apt install ocl-icd-libopencl1` (Ubuntu, Debian) |
| `no OpenCL GPU found` / `no NVIDIA or AMD card found` | Same as above. `devices` shows what the driver offers |
| `node 127.0.0.1:4210: Connection refused` | Your node isn't running. Start `nostra node` (the mainnet) and leave its window open |
| `waiting for the node to have the whole chain` | Normal at first. It starts by itself when the node has caught up |
| `self-test failed` | The card gave a wrong answer. Update the driver, undo any overclock, try again. Don't mine on it until it passes |
| `speed is less than half of what it was` | Another program took card memory (a game, a browser). Restart the miner, or set a smaller `--batch` |
| `over the heat limit of 83 °C` | Normal on laptops: the card rests between batches to stay under 83 °C. Free vents, a cooler room or a lower power limit give back speed. `--max-temp` changes the limit |
| `its temperature can't be read` | The card isn't NVIDIA, or the driver's NVML library is missing. The heat limit can't work for that card: watch its temperature yourself (`nvidia-smi`, or the maker's tool) |
| Speed falls in the first minutes | The card has warmed up: it slows itself near its own temperature target, and above 83 °C the heat limit makes it rest. Normal: see "Heat, power, laptops" |
| `block not accepted: Someone else mined this block first` | Another miner was a moment faster. Normal now and then |
| Windows says "Windows protected your PC" | The program isn't signed. Check its SHA-256 (step 2), then "More info" → "Run anyway" |
| Your antivirus reports a "CoinMiner" | Many antivirus programs report every miner, because miners are often installed without asking. Check the SHA-256 first. If it matches, allow this one file. If you're unsure, build it yourself (below) |

## What it means for the network

- **The number of blocks doesn't change.** About one a minute, 1,440 a day. The difficulty follows the network's power, so
  more power means each try is worth less, not more coins.
- **Processors find fewer blocks.** On the test laptop the card did about 17 times the work of the same laptop's
  processor. "Mining runs on a processor" stays true; finding blocks on one gets rarer as cards join.
- **Everyone gets the same tool.** A few strong miners already use faster software of their own. This one is public,
  free and checked, so anyone with a gaming card can take part on equal terms.
- **Nostra moves from scrypt to RandomX.** Graphics cards are poor at RandomX, and this miner does scrypt only. Use the GPU you already have. Don't buy or rent GPUs for this: node 1.1.0 and later switch the mainnet to RandomX, a mining algorithm built for ordinary processors, at block 17,180, and from that switch this miner can't mine mainnet blocks. The release and the switch block are announced first.

## Build it yourself

You need Rust 1.82 or newer ([rustup.rs](https://rustup.rs)). The program has no other build needs: it loads OpenCL
from your driver when it starts.

**Linux** (and WSL):

```
sudo apt install build-essential        # a C linker, once
cargo build --release --locked
./target/release/nostra-gpu-miner selftest
```

**Windows**: install Rust with `rustup-init.exe` (it offers the Visual Studio build tools it needs), then in PowerShell
in this folder `cargo build --release --locked`. The program is `target\release\nostra-gpu-miner.exe`. (Not tried yet
on a clean Windows computer: tell us if a step is missing.)

## How a release is made, and how to check it

GitHub builds every release from this source, in public: `.github/workflows/release.yml` runs `build.sh` with pinned
tools (Rust 1.100.1, zig 0.17.1, cargo-zigbuild 0.25.0) and the crates locked in `Cargo.lock`, checks the result, and
attaches the archives and `SHA256SUMS` to the release. The log of every run is on the Actions page.

Before anything is attached, the run checks that:

- the 1,130 known answers in `tests/vectors.txt` are exactly what Node.js scrypt gives (it makes them again and compares);
- the processor's scrypt in the program gives those answers (`cargo test`);
- the Linux release program passes `selftest` and `verify` on an OpenCL driver that runs on the processor (POCL;
  GitHub's machines have no graphics card), and Node.js re-hashes the kernel's results with the same answers;
- the Windows release program starts and hashes on a Windows machine.

To check a release yourself, build it on Linux or WSL with the same versions and compare the sums of the two programs
with the release's `SHA256SUMS`:

```
rustup toolchain install 1.100.1 --profile minimal --target x86_64-pc-windows-gnu,x86_64-unknown-linux-gnu
python3 -m venv venv && ./venv/bin/pip install ziglang==0.17.1 cargo-zigbuild==0.25.0
PATH="$PWD/venv/bin:$PATH" CARGO_ZIGBUILD_PYTHON_PATH="$PWD/venv/bin/python3" sh build.sh
cat dist/SHA256SUMS
```

## How it is checked

- `tests/vectors.txt` holds the 1,002 known answers and 4 windows of 32 nonces, made with Node.js's scrypt, the same call
  the node makes when it checks a block (`node tools/make_vectors.mjs` writes them again).
- At every start each card must give those answers before it mines.
- `verify` compares the card with the processor on new random inputs and edge cases; `--dump FILE` saves the card's
  results, and `node tools/check_node.mjs FILE` re-hashes them with Node.js.
- Every mainnet block, hashed by your card and by Node.js, gives the same result. Repeat it on your own card, up to
  the newest block (it reads the public explorer and proves each header against its block id first). The `tools`
  folder is in the source, not in the download: on GitHub, "Code" → "Download ZIP".

  ```
  node tools/mainnet_headers.mjs > mainnet.txt
  nostra-gpu-miner verify --headers mainnet.txt --dump card.txt
  node tools/check_node.mjs card.txt
  ```

  In Windows PowerShell write the first line as `node tools/mainnet_headers.mjs | Out-File -Encoding ascii mainnet.txt`
  (there `>` writes UTF-16, which `verify` can't read), and start the miner as `.\nostra-gpu-miner.exe`.

  Before the first release it gave 0 differences for all 2,654 blocks then on the chain (16 Dec).

## Not included yet

Pools, AMD testing, several cards in one computer tested on real hardware, an installer, fan control, overclocking,
RandomX.

## Licence

MIT. See [LICENSE](LICENSE).
