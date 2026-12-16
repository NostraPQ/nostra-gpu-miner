//! The heat limit. By default a card rests between batches while it is hotter than 83 °C, so a laptop doesn't sit at
//! its maximum for hours. NVIDIA cards report their temperature through NVML, the management library their driver
//! installs (nvidia-smi uses it too). It is loaded at run time and only read: nothing on the card is changed.

use libloading::Library;
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const DEFAULT_LIMIT: u32 = 83;
pub const LOWEST_LIMIT: u32 = 50;
pub const HIGHEST_LIMIT: u32 = 95;
const READ_EVERY: Duration = Duration::from_secs(1);
const SLOWEST: f64 = 0.05; // the least share of the time a card still hashes
const LONGEST_REST: Duration = Duration::from_secs(10);
const FAILURES: u32 = 5; // readings in a row that fail before the card is slowed to be careful

type Device = *mut c_void;

struct Nvml {
    count: unsafe extern "C" fn(*mut u32) -> i32,
    by_index: unsafe extern "C" fn(u32, *mut Device) -> i32,
    by_bus: unsafe extern "C" fn(*const c_char, *mut Device) -> i32,
    temperature: unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
    _library: Library,
}

const TEMPERATURE_GPU: u32 = 0; // NVML_TEMPERATURE_GPU: the same reading nvidia-smi shows

/// The NVIDIA driver's management library. On Windows only the system folder and the driver's own folder under
/// Program Files are searched, so a stray nvml.dll next to the program is never loaded.
/// SAFETY: loading a library runs its start-up code; this is the driver's own.
unsafe fn open_library() -> Result<Library, String> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{Library as SystemLibrary, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
        SystemLibrary::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)
            .or_else(|_| {
                SystemLibrary::load_with_flags(
                    r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            })
            .map(Library::from)
            .map_err(|e| format!("nvml.dll: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        Err("macOS has no NVIDIA driver".into())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Library::new("libnvidia-ml.so.1").map_err(|e| format!("libnvidia-ml.so.1: {e}"))
    }
}

impl Nvml {
    fn load() -> Result<Self, String> {
        // SAFETY: the signatures follow nvml.h; nvmlInit_v2 is called once, before any other call.
        unsafe {
            let library = open_library()?;
            let init: unsafe extern "C" fn() -> i32 = *library.get(b"nvmlInit_v2\0").map_err(|e| e.to_string())?;
            let code = init();
            if code != 0 {
                return Err(format!("NVML did not start (error {code})"));
            }
            Ok(Self {
                count: *library.get(b"nvmlDeviceGetCount_v2\0").map_err(|e| e.to_string())?,
                by_index: *library.get(b"nvmlDeviceGetHandleByIndex_v2\0").map_err(|e| e.to_string())?,
                by_bus: *library.get(b"nvmlDeviceGetHandleByPciBusId_v2\0").map_err(|e| e.to_string())?,
                temperature: *library.get(b"nvmlDeviceGetTemperature\0").map_err(|e| e.to_string())?,
                _library: library,
            })
        }
    }

    /// Loaded once and kept: NVML may be used from every card's thread at once.
    fn get() -> Result<&'static Self, String> {
        static NVML: OnceLock<Result<Nvml, String>> = OnceLock::new();
        NVML.get_or_init(Nvml::load).as_ref().map_err(Clone::clone)
    }
}

// SAFETY: NVML is thread-safe; the struct holds only function pointers into the library it keeps loaded.
unsafe impl Send for Nvml {}
unsafe impl Sync for Nvml {}

/// Where a card sits on the PCI bus, as NVIDIA's OpenCL driver tells it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pci {
    pub domain: u32,
    pub bus: u32,
    pub slot: u32, // device number times 8, plus the function
}

impl Pci {
    /// NVML's form, domain:bus:device.function in hexadecimal.
    fn bus_id(&self) -> String {
        format!("{:04x}:{:02x}:{:02x}.{:x}", self.domain, self.bus, self.slot >> 3, self.slot & 7)
    }
}

/// One NVIDIA card's temperature sensor.
pub struct Sensor {
    nvml: &'static Nvml,
    device: Device,
}

// SAFETY: an NVML device handle may be used from any thread.
unsafe impl Send for Sensor {}

impl Sensor {
    /// The sensor of the card at `pci`. Without a PCI address the card can still be found when it is the only
    /// NVIDIA card both OpenCL and NVML know of (`alone`).
    pub fn find(nvidia: bool, pci: Option<Pci>, alone: bool) -> Result<Self, String> {
        if !nvidia {
            return Err("only NVIDIA cards report their temperature to the miner".into());
        }
        let nvml = Nvml::get()?;
        let mut device: Device = std::ptr::null_mut();
        if let Some(pci) = pci {
            let id = CString::new(pci.bus_id()).expect("no zero byte");
            // SAFETY: a valid C string and a place for the handle.
            if unsafe { (nvml.by_bus)(id.as_ptr(), &mut device) } == 0 {
                return Ok(Self { nvml, device });
            }
        }
        let mut count = 0;
        // SAFETY: places for the count and the handle.
        if alone && unsafe { (nvml.count)(&mut count) } == 0 && count == 1 && unsafe { (nvml.by_index)(0, &mut device) } == 0 {
            return Ok(Self { nvml, device });
        }
        Err("NVML does not know this card".into())
    }

    /// Degrees Celsius, or nothing if the reading fails.
    pub fn read(&self) -> Option<u32> {
        let mut degrees = 0;
        // SAFETY: a handle NVML gave and a place for the reading.
        (unsafe { (self.nvml.temperature)(self.device, TEMPERATURE_GPU, &mut degrees) } == 0).then_some(degrees)
    }
}

/// The share of the time a card hashes, after one reading: down quickly while it is over the limit, nearly a stop at
/// 5 degrees over, and back up slowly once it is 2 degrees under.
pub fn step(duty: f64, degrees: u32, limit: u32) -> f64 {
    if degrees >= limit + 5 {
        SLOWEST
    } else if degrees > limit {
        (duty * 0.9).max(SLOWEST)
    } else if degrees + 2 <= limit {
        (duty + 0.02).min(1.0)
    } else {
        duty
    }
}

/// How long a card rests after a batch that took `took`, so that it hashes `duty` of the time.
pub fn rest(took: Duration, duty: f64) -> Duration {
    if duty >= 1.0 {
        Duration::ZERO
    } else {
        took.mul_f64((1.0 - duty) / duty.max(SLOWEST)).min(LONGEST_REST)
    }
}

/// What the status line shows for one card.
#[derive(Default)]
pub struct View {
    degrees: AtomicU32,  // 0 = not read
    permille: AtomicU32, // share of the time it hashes, 1000 = all of it
}

impl View {
    pub fn degrees(&self) -> Option<u32> {
        Some(self.degrees.load(Ordering::Relaxed)).filter(|&d| d > 0)
    }

    /// The share of the time the card hashes, in percent.
    pub fn percent(&self) -> u32 {
        (self.permille.load(Ordering::Relaxed) + 5) / 10
    }
}

/// Lives in a card's thread: reads its temperature about once a second and says how long to rest after each batch.
pub struct Guard {
    card: usize,
    sensor: Option<Sensor>,
    limit: Option<u32>,
    duty: f64,
    read_at: Option<Instant>,
    failures: u32,
    told: bool,
    pub view: Arc<View>,
    #[cfg(debug_assertions)]
    model: Option<Model>,
}

impl Guard {
    pub fn new(card: usize, sensor: Option<Sensor>, limit: Option<u32>) -> Self {
        let view = Arc::new(View::default());
        view.permille.store(1000, Ordering::Relaxed);
        Self {
            card,
            sensor,
            limit,
            duty: 1.0,
            read_at: None,
            failures: 0,
            told: false,
            view,
            // Test builds only: NOSTRA_TEST_HEAT=1 gives a laptop card that would reach 90 °C, to watch the limit work
            // on a computer without an NVIDIA card. Release builds have no such thing.
            #[cfg(debug_assertions)]
            model: std::env::var_os("NOSTRA_TEST_HEAT").map(|_| Model::laptop()),
        }
    }

    /// The temperature now, if it can be read: shown when mining starts.
    pub fn first_reading(&mut self) -> Option<u32> {
        let degrees = self.reading();
        if let Some(d) = degrees {
            self.view.degrees.store(d, Ordering::Relaxed);
        }
        degrees
    }

    fn reading(&mut self) -> Option<u32> {
        #[cfg(debug_assertions)]
        if let Some(model) = &mut self.model {
            return Some(model.advance(self.duty));
        }
        self.sensor.as_ref()?.read()
    }

    fn can_read(&self) -> bool {
        #[cfg(debug_assertions)]
        if self.model.is_some() {
            return true;
        }
        self.sensor.is_some()
    }

    /// Called after every batch, with how long it took. Returns how long the card rests before the next one.
    pub fn after(&mut self, took: Duration) -> Duration {
        if self.can_read() && self.read_at.is_none_or(|at| at.elapsed() >= READ_EVERY) {
            self.read_at = Some(Instant::now());
            match self.reading() {
                Some(degrees) => {
                    self.failures = 0;
                    self.view.degrees.store(degrees, Ordering::Relaxed);
                    if let Some(limit) = self.limit {
                        self.duty = step(self.duty, degrees, limit);
                        if degrees > limit && !self.told {
                            self.told = true;
                            println!(
                                "card {}: {degrees} °C, over the heat limit of {limit} °C: it rests between batches until it cools (--max-temp to change)",
                                self.card
                            );
                        }
                    }
                }
                None => {
                    self.failures += 1;
                    if self.failures == FAILURES {
                        self.view.degrees.store(0, Ordering::Relaxed);
                        if self.limit.is_some() {
                            self.duty = self.duty.min(0.5);
                            println!("card {}: its temperature can't be read any more, so it now runs at half speed to be careful", self.card);
                        }
                    }
                }
            }
            self.view.permille.store((self.duty * 1000.0).round() as u32, Ordering::Relaxed);
        }
        rest(took, self.duty)
    }
}

/// A card's temperature over time, from how much of the time it hashes: part of the heat shows within seconds, the
/// rest as the cooler warms up. Used by the tests, and by test builds with NOSTRA_TEST_HEAT.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
struct Model {
    idle: f64,
    full: f64,
    fast: f64, // what the quick part and the slow part have reached, each from 0 to 1
    slow: f64,
    at: Instant,
}

#[cfg_attr(not(debug_assertions), allow(dead_code))]
impl Model {
    fn laptop() -> Self {
        Self { idle: 45.0, full: 90.0, fast: 0.5, slow: 0.5, at: Instant::now() }
    }

    fn degrees(&self) -> f64 {
        self.idle + (self.full - self.idle) * (0.3 * self.fast + 0.7 * self.slow)
    }

    fn run(&mut self, duty: f64, seconds: f64) {
        self.fast += (duty - self.fast) * (1.0 - (-seconds / 3.0).exp());
        self.slow += (duty - self.slow) * (1.0 - (-seconds / 40.0).exp());
    }

    fn advance(&mut self, duty: f64) -> u32 {
        let seconds = self.at.elapsed().as_secs_f64();
        self.at = Instant::now();
        self.run(duty, seconds);
        self.degrees().round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps() {
        assert_eq!(step(1.0, 70, 83), 1.0);
        assert_eq!(step(0.5, 81, 83), 0.52);
        assert_eq!(step(0.5, 82, 83), 0.5); // within a degree: hold
        assert_eq!(step(0.5, 83, 83), 0.5);
        assert_eq!(step(0.5, 84, 83), 0.45);
        assert_eq!(step(0.9, 88, 83), SLOWEST); // 5 over: nearly a stop
        assert_eq!(step(SLOWEST, 86, 83), SLOWEST);
        assert_eq!(step(0.99, 60, 83), 1.0);
    }

    #[test]
    fn rests() {
        let batch = Duration::from_millis(200);
        assert_eq!(rest(batch, 1.0), Duration::ZERO);
        assert_eq!(rest(batch, 0.5), batch);
        assert_eq!(rest(batch, 0.8), Duration::from_millis(50));
        assert_eq!(rest(batch, SLOWEST), Duration::from_millis(3800));
        assert_eq!(rest(Duration::from_secs(2), SLOWEST), LONGEST_REST);
    }

    #[test]
    fn bus_ids() {
        assert_eq!(Pci { domain: 0, bus: 1, slot: 0 }.bus_id(), "0000:01:00.0");
        assert_eq!(Pci { domain: 0, bus: 0x2b, slot: (3 << 3) | 1 }.bus_id(), "0000:2b:03.1");
    }

    /// Mining for an hour in 0.2 s batches, reading every second as the miner does. Returns the hottest reading
    /// after the first 3 minutes and the share of the time spent hashing over the last 30 minutes.
    fn hour(full: f64, limit: u32) -> (u32, f64) {
        let mut model = Model { idle: 45.0, full, fast: 0.0, slow: 0.0, at: Instant::now() };
        let (batch, mut duty, mut since_read) = (0.2, 1.0, 1.0);
        let (mut t, mut hottest, mut hashing) = (0.0, 0u32, 0.0);
        while t < 3600.0 {
            if since_read >= 1.0 {
                since_read = 0.0;
                let degrees = model.degrees().round() as u32;
                duty = step(duty, degrees, limit);
                if t >= 180.0 {
                    hottest = hottest.max(degrees);
                }
            }
            let resting = rest(Duration::from_secs_f64(batch), duty).as_secs_f64();
            model.run(1.0, batch);
            model.run(0.0, resting);
            for (seconds, worked) in [(batch, batch), (resting, 0.0)] {
                t += seconds;
                since_read += seconds;
                if t >= 1800.0 {
                    hashing += worked;
                }
            }
        }
        (hottest, hashing / (t - 1800.0))
    }

    /// A laptop card that would reach 90 °C settles just under the limit and still hashes most of the time; one
    /// that runs cool is never slowed; a very hot one is held at the limit.
    #[test]
    fn holds_the_limit() {
        let (hottest, share) = hour(90.0, 83);
        eprintln!("laptop that would reach 90 °C: hottest {hottest} °C after 3 minutes, hashing {:.1}% of the time", share * 100.0);
        assert!(hottest <= 84, "laptop reached {hottest} °C");
        assert!(share > 0.75, "laptop hashed only {share:.2} of the time");

        let (hottest, share) = hour(75.0, 83);
        assert!(hottest <= 75 && share > 0.999, "cool card: {hottest} °C, {share:.3}");

        let (hottest, share) = hour(105.0, 83);
        eprintln!("card that would reach 105 °C: hottest {hottest} °C after 3 minutes, hashing {:.1}% of the time", share * 100.0);
        assert!(hottest <= 84, "hot card reached {hottest} °C");
        assert!(share > 0.55, "hot card hashed only {share:.2} of the time");
    }
}
