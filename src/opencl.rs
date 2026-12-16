//! OpenCL backend. The OpenCL library is loaded at run time, so building needs no vendor SDK.

use crate::backend::{Backend, Result};
use crate::heat::Pci;
use crate::pow::{scratch_per_hash, Hash, Header, HEADER_SIZE, MAX_GAP};
use libloading::Library;
use std::ffi::{c_char, c_void, CString};
use std::ptr::{null, null_mut};

const SOURCE: &str = include_str!("../kernels/scrypt.cl");
const GROUP: usize = 32; // work items in a group
const BUFFERS: usize = 4; // the scratchpad may be split, for devices with a small allocation limit
const RESERVE: u64 = 2 << 30; // left for the desktop and the driver when the batch is chosen automatically

type Handle = *mut c_void;

/// The OpenCL library that the graphics driver installed. On Windows only the system folder is searched, so a stray
/// OpenCL.dll next to the program (in a Downloads folder, say) is never loaded.
/// SAFETY: loading a library runs its start-up code; these are the operating system's or the driver's own.
unsafe fn open_library() -> Result<Library> {
    #[cfg(windows)]
    let (path, library) = {
        use libloading::os::windows::{Library as SystemLibrary, LOAD_LIBRARY_SEARCH_SYSTEM32};
        ("OpenCL.dll", SystemLibrary::load_with_flags("OpenCL.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).map(Library::from))
    };
    // macOS has no NVIDIA or AMD driver; this only lets a Mac check the results (selftest, verify).
    #[cfg(target_os = "macos")]
    let (path, library) = ("OpenCL.framework", Library::new("/System/Library/Frameworks/OpenCL.framework/OpenCL"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let (path, library) = ("libOpenCL.so.1", Library::new("libOpenCL.so.1"));
    library.map_err(|e| {
        format!("cannot load {path}: {e}\nIs the graphics driver installed? On Linux the OpenCL loader is needed too (Ubuntu: sudo apt install ocl-icd-libopencl1).")
    })
}

macro_rules! api {
    ($($field:ident : $symbol:literal fn($($arg:ty),*) -> $ret:ty;)*) => {
        struct Cl { $($field: unsafe extern "system" fn($($arg),*) -> $ret,)* _library: Library }
        impl Cl {
            fn load() -> Result<Self> {
                // SAFETY: the signatures follow CL/cl.h.
                unsafe {
                    let library = open_library()?;
                    Ok(Self {
                        $($field: *library.get($symbol).map_err(|e| e.to_string())?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

api! {
    platform_ids: b"clGetPlatformIDs\0" fn(u32, *mut Handle, *mut u32) -> i32;
    device_ids: b"clGetDeviceIDs\0" fn(Handle, u64, u32, *mut Handle, *mut u32) -> i32;
    device_info: b"clGetDeviceInfo\0" fn(Handle, u32, usize, *mut c_void, *mut usize) -> i32;
    create_context: b"clCreateContext\0" fn(*const isize, u32, *const Handle, *const c_void, *mut c_void, *mut i32) -> Handle;
    create_queue: b"clCreateCommandQueue\0" fn(Handle, Handle, u64, *mut i32) -> Handle;
    create_buffer: b"clCreateBuffer\0" fn(Handle, u64, usize, *mut c_void, *mut i32) -> Handle;
    create_program: b"clCreateProgramWithSource\0" fn(Handle, u32, *const *const c_char, *const usize, *mut i32) -> Handle;
    build_program: b"clBuildProgram\0" fn(Handle, u32, *const Handle, *const c_char, *const c_void, *mut c_void) -> i32;
    build_info: b"clGetProgramBuildInfo\0" fn(Handle, Handle, u32, usize, *mut c_void, *mut usize) -> i32;
    create_kernel: b"clCreateKernel\0" fn(Handle, *const c_char, *mut i32) -> Handle;
    set_arg: b"clSetKernelArg\0" fn(Handle, u32, usize, *const c_void) -> i32;
    launch: b"clEnqueueNDRangeKernel\0" fn(Handle, Handle, u32, *const usize, *const usize, *const usize, u32, *const Handle, *mut Handle) -> i32;
    write: b"clEnqueueWriteBuffer\0" fn(Handle, Handle, u32, usize, usize, *const c_void, u32, *const Handle, *mut Handle) -> i32;
    read: b"clEnqueueReadBuffer\0" fn(Handle, Handle, u32, usize, usize, *mut c_void, u32, *const Handle, *mut Handle) -> i32;
    finish: b"clFinish\0" fn(Handle) -> i32;
    release_memory: b"clReleaseMemObject\0" fn(Handle) -> i32;
    release_kernel: b"clReleaseKernel\0" fn(Handle) -> i32;
    release_program: b"clReleaseProgram\0" fn(Handle) -> i32;
    release_queue: b"clReleaseCommandQueue\0" fn(Handle) -> i32;
    release_context: b"clReleaseContext\0" fn(Handle) -> i32;
}

const DEVICE_GPU: u64 = 1 << 2;
const DEVICE_ALL: u64 = 0xffff_ffff;

/// Set by `--any-device`: also offer OpenCL devices that aren't graphics cards, such as a processor driver (POCL).
/// For checking the kernel on a computer without a card, as the release build does; far too slow to mine with.
pub static ANY_DEVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const INFO_MAX_ALLOC: u32 = 0x1010;
const INFO_GLOBAL_MEMORY: u32 = 0x101f;
const INFO_NAME: u32 = 0x102b;
const INFO_VENDOR: u32 = 0x102c;
const INFO_PCI_BUS_NV: u32 = 0x4008; // cl_nv_device_attribute_query
const INFO_PCI_SLOT_NV: u32 = 0x4009;
const INFO_PCI_DOMAIN_NV: u32 = 0x400a;
const BUILD_LOG: u32 = 0x1183;

fn check(what: &str, code: i32) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("{what}: OpenCL error {code}"))
    }
}

pub struct Device {
    id: Handle,
    pub name: String,
    pub vendor: String,
    pub memory: u64,
    max_alloc: u64,
    pub pci: Option<Pci>, // NVIDIA cards only, to find the card's temperature sensor
}

impl Device {
    pub fn nvidia(&self) -> bool {
        self.vendor.contains("NVIDIA")
    }
}

impl Cl {
    fn info(&self, device: Handle, what: u32) -> Result<Vec<u8>> {
        let mut size = 0;
        // SAFETY: one call asks for the size, the next fills a buffer of that size.
        unsafe {
            check("clGetDeviceInfo", (self.device_info)(device, what, 0, null_mut(), &mut size))?;
            let mut bytes = vec![0u8; size];
            check("clGetDeviceInfo", (self.device_info)(device, what, size, bytes.as_mut_ptr().cast(), null_mut()))?;
            Ok(bytes)
        }
    }

    fn text(&self, device: Handle, what: u32) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.info(device, what)?).trim_end_matches('\0').trim().to_string())
    }

    fn number(&self, device: Handle, what: u32) -> Result<u64> {
        let bytes = self.info(device, what)?;
        Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| "unexpected size of a device property")?))
    }

    fn small(&self, device: Handle, what: u32) -> Option<u32> {
        Some(u32::from_le_bytes(self.info(device, what).ok()?.try_into().ok()?))
    }

    /// The PCI address NVIDIA's driver gives. Older drivers have no domain, which is then 0.
    fn pci(&self, device: Handle) -> Option<Pci> {
        Some(Pci {
            domain: self.small(device, INFO_PCI_DOMAIN_NV).unwrap_or(0),
            bus: self.small(device, INFO_PCI_BUS_NV)?,
            slot: self.small(device, INFO_PCI_SLOT_NV)?,
        })
    }

    /// GPUs of every platform, NVIDIA ones ahead of the others.
    fn gpus(&self) -> Result<Vec<Device>> {
        let mut platforms = [null_mut(); 16];
        let mut count = 0;
        // SAFETY: the arrays have the lengths passed in.
        unsafe { check("no OpenCL platform", (self.platform_ids)(16, platforms.as_mut_ptr(), &mut count))? };
        let mut all = Vec::new();
        for &platform in platforms.iter().take(count as usize) {
            let mut ids = [null_mut(); 16];
            let mut found = 0;
            // SAFETY: as above. A platform without a GPU returns an error and is skipped.
            let kind = if ANY_DEVICE.load(std::sync::atomic::Ordering::Relaxed) { DEVICE_ALL } else { DEVICE_GPU };
            if unsafe { (self.device_ids)(platform, kind, 16, ids.as_mut_ptr(), &mut found) } != 0 {
                continue;
            }
            for &id in ids.iter().take(found as usize) {
                let vendor = self.text(id, INFO_VENDOR)?;
                all.push(Device {
                    id,
                    name: self.text(id, INFO_NAME)?,
                    pci: if vendor.contains("NVIDIA") { self.pci(id) } else { None },
                    vendor,
                    memory: self.number(id, INFO_GLOBAL_MEMORY)?,
                    max_alloc: self.number(id, INFO_MAX_ALLOC)?,
                });
            }
        }
        all.sort_by_key(|d| !d.nvidia());
        if all.is_empty() {
            return Err("no OpenCL GPU found".into());
        }
        Ok(all)
    }
}

pub fn devices() -> Result<Vec<Device>> {
    Cl::load()?.gpus()
}

/// The card as asked. With `batch` = 0 a few sizes are measured and the fastest is kept: OpenCL does not say how
/// much memory is free, and a batch that does not fit is moved to system memory, which is many times slower.
pub fn open(index: usize, batch: usize, gap: u32) -> Result<OpenClBackend> {
    let largest = OpenClBackend::new(index, batch, gap)?;
    if batch > 0 {
        return Ok(largest);
    }
    let full = largest.batch;
    let mut best = (speed(largest)?, full);
    // Sizes go down. A smaller batch is taken when it is clearly faster, and the search ends when one is not.
    for eighths in [7, 6, 5, 4, 3, 2] {
        let size = full * eighths / 8;
        let rate = speed(OpenClBackend::new(index, size, gap)?)?;
        if rate > best.0 * 1.03 {
            best = (rate, size);
        } else if eighths <= 6 {
            break;
        }
    }
    OpenClBackend::new(index, best.1, gap)
}

/// Hashes per second over one batch, after one that is not counted.
fn speed(mut card: OpenClBackend) -> Result<f64> {
    let header = [0u8; HEADER_SIZE];
    let batch = card.batch;
    card.search(&header, 0, batch, &[0u8; 32])?;
    let began = std::time::Instant::now();
    card.search(&header, batch as u64, batch, &[0u8; 32])?;
    Ok(batch as f64 / began.elapsed().as_secs_f64())
}

pub struct OpenClBackend {
    cl: Cl,
    context: Handle,
    queue: Handle,
    program: Handle,
    hash_kernel: Handle,
    search_kernel: Handle,
    name: String,
    pub nvidia: bool,
    pub pci: Option<Pci>,
    batch: usize,
    lanes: usize, // per scratchpad buffer
    gap: u32,
    scratch: Vec<Handle>,
    headers: Handle,
    output: Handle,
    target: Handle,
    found: Handle,
    tops: Handle,
}

impl OpenClBackend {
    /// `batch` = 0 uses the device memory, less a reserve.
    pub fn new(index: usize, batch: usize, gap: u32) -> Result<Self> {
        if gap == 0 || gap > MAX_GAP {
            return Err(format!("the lookup gap (--gap) must be from 1 to {MAX_GAP}"));
        }
        let cl = Cl::load()?;
        let device = cl.gpus()?.into_iter().nth(index).ok_or("no device with that number")?;
        let per_hash = scratch_per_hash(gap);

        let wanted = if batch > 0 { batch } else { (device.memory.saturating_sub(RESERVE) / per_hash as u64) as usize };
        let largest = (device.max_alloc / per_hash as u64) as usize / GROUP * GROUP;
        if largest == 0 {
            return Err("the device cannot allocate one scratchpad".into());
        }
        let buffers = wanted.div_ceil(largest).clamp(1, BUFFERS);
        let mut lanes = (wanted / buffers).min(largest) / 8 * 8;
        if batch > 0 {
            lanes = batch.div_ceil(buffers).next_multiple_of(GROUP).min(largest);
        }
        if lanes == 0 {
            return Err("not enough GPU memory".into());
        }
        let batch = lanes * buffers;

        let source = CString::new(SOURCE).map_err(|e| e.to_string())?;
        let options = CString::new(format!("-cl-std=CL1.2 -DLOOKUP_GAP={gap}")).map_err(|e| e.to_string())?;
        // SAFETY: plain OpenCL calls; pointers outlive the calls and sizes match the buffers behind them.
        unsafe {
            let mut code = 0;
            let context = (cl.create_context)(null(), 1, &device.id, null(), null_mut(), &mut code);
            check("clCreateContext", code)?;
            let queue = (cl.create_queue)(context, device.id, 0, &mut code);
            check("clCreateCommandQueue", code)?;
            let text = source.as_ptr();
            let program = (cl.create_program)(context, 1, &text, null(), &mut code);
            check("clCreateProgramWithSource", code)?;
            let built = (cl.build_program)(program, 1, &device.id, options.as_ptr(), null(), null_mut());
            if built != 0 {
                let mut size = 0;
                (cl.build_info)(program, device.id, BUILD_LOG, 0, null_mut(), &mut size);
                let mut log = vec![0u8; size.max(1)];
                (cl.build_info)(program, device.id, BUILD_LOG, size, log.as_mut_ptr().cast(), null_mut());
                return Err(format!("kernel build failed ({built}):\n{}", String::from_utf8_lossy(&log)));
            }
            let hash_kernel = (cl.create_kernel)(program, c"hash_batch".as_ptr(), &mut code);
            check("hash_batch", code)?;
            let search_kernel = (cl.create_kernel)(program, c"search".as_ptr(), &mut code);
            check("search", code)?;
            let buffer = |bytes: usize| -> Result<Handle> {
                let mut code = 0;
                let handle = (cl.create_buffer)(context, 1 /* read and write */, bytes, null_mut(), &mut code);
                check(&format!("allocating {bytes} bytes"), code)?;
                Ok(handle)
            };
            let scratch = (0..buffers).map(|_| buffer(lanes * per_hash)).collect::<Result<Vec<_>>>()?;
            let headers = buffer(batch * HEADER_SIZE)?;
            let output = buffer(batch * 32)?;
            let target = buffer(32)?;
            let found = buffer(4)?;
            let tops = buffer(batch * 8)?;
            Ok(Self {
                cl, context, queue, program, hash_kernel, search_kernel, nvidia: device.nvidia(), pci: device.pci,
                name: device.name, batch, lanes, gap, scratch, headers, output, target, found, tops,
            })
        }
    }

    fn upload(&self, to: Handle, bytes: &[u8]) -> Result<()> {
        // SAFETY: blocking write of at most the buffer's size.
        check("writing to the GPU", unsafe {
            (self.cl.write)(self.queue, to, 1, 0, bytes.len(), bytes.as_ptr().cast(), 0, null(), null_mut())
        })
    }

    fn download(&self, from: Handle, bytes: &mut [u8]) -> Result<()> {
        // SAFETY: blocking read of at most the buffer's size.
        check("reading from the GPU", unsafe {
            (self.cl.read)(self.queue, from, 1, 0, bytes.len(), bytes.as_mut_ptr().cast(), 0, null(), null_mut())
        })
    }

    fn set<T>(&self, kernel: Handle, at: u32, value: &T) -> Result<()> {
        // SAFETY: the size passed is the size of the value.
        check("clSetKernelArg", unsafe { (self.cl.set_arg)(kernel, at, size_of::<T>(), (value as *const T).cast()) })
    }

    /// The four scratchpad buffers and their lane count, from argument `at` on.
    fn set_scratch(&self, kernel: Handle, at: u32) -> Result<()> {
        for i in 0..BUFFERS {
            self.set(kernel, at + i as u32, self.scratch.get(i).unwrap_or(&self.scratch[0]))?;
        }
        self.set(kernel, at + BUFFERS as u32, &(self.lanes as u32))
    }

    fn run(&self, kernel: Handle, count: usize) -> Result<()> {
        let global = count.next_multiple_of(GROUP);
        // SAFETY: one dimension, with one global and one local size.
        unsafe {
            let code = (self.cl.launch)(self.queue, kernel, 1, null(), &global, &GROUP, 0, null(), null_mut());
            check("starting the kernel", code)?;
            check("running the kernel", (self.cl.finish)(self.queue))
        }
    }
}

impl Backend for OpenClBackend {
    fn tops(&self, count: usize) -> Result<Vec<u64>> {
        let mut bytes = vec![0u8; count.min(self.batch) * 8];
        self.download(self.tops, &mut bytes)?;
        Ok(bytes.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().expect("8 bytes"))).collect())
    }

    fn describe(&self) -> String {
        let used = self.batch * scratch_per_hash(self.gap);
        format!(
            "{}: batch {}, lookup gap {}, scratchpad {} MiB in {} buffer(s)",
            self.name, self.batch, self.gap, used >> 20, self.scratch.len()
        )
    }

    fn batch_size(&self) -> usize {
        self.batch
    }

    fn hash(&mut self, headers: &[Header]) -> Result<Vec<Hash>> {
        let mut all = Vec::with_capacity(headers.len());
        let k = self.hash_kernel;
        for chunk in headers.chunks(self.batch) {
            self.upload(self.headers, chunk.as_flattened())?;
            self.set(k, 0, &self.headers)?;
            self.set(k, 1, &(chunk.len() as u32))?;
            self.set_scratch(k, 2)?;
            self.set(k, 7, &self.output)?;
            self.run(k, chunk.len())?;
            let mut bytes = vec![0u8; chunk.len() * 32];
            self.download(self.output, &mut bytes)?;
            all.extend(bytes.chunks_exact(32).map(|c| Hash::try_from(c).expect("32 bytes")));
        }
        Ok(all)
    }

    fn search(&mut self, header: &Header, start: u64, count: usize, target: &Hash) -> Result<Option<u64>> {
        let count = count.min(self.batch);
        let words: Vec<u8> = target
            .chunks_exact(4)
            .flat_map(|c| u32::from_be_bytes(c.try_into().expect("4 bytes")).to_le_bytes())
            .collect();
        self.upload(self.headers, header)?;
        self.upload(self.target, &words)?;
        self.upload(self.found, &u32::MAX.to_le_bytes())?;
        let k = self.search_kernel;
        self.set(k, 0, &self.headers)?;
        self.set(k, 1, &start)?;
        self.set(k, 2, &(count as u32))?;
        self.set_scratch(k, 3)?;
        self.set(k, 8, &self.target)?;
        self.set(k, 9, &self.found)?;
        self.set(k, 10, &self.tops)?;
        self.run(k, count)?;
        let mut found = [0u8; 4];
        self.download(self.found, &mut found)?;
        let id = u32::from_le_bytes(found);
        Ok((id != u32::MAX).then(|| start.wrapping_add(id as u64)))
    }
}

// SAFETY: OpenCL objects may move between threads; each value is used by one thread at a time.
unsafe impl Send for OpenClBackend {}

impl Drop for OpenClBackend {
    fn drop(&mut self) {
        // SAFETY: every handle was created by this value and is released once.
        unsafe {
            for &buffer in self.scratch.iter().chain([&self.headers, &self.output, &self.target, &self.found, &self.tops]) {
                (self.cl.release_memory)(buffer);
            }
            (self.cl.release_kernel)(self.hash_kernel);
            (self.cl.release_kernel)(self.search_kernel);
            (self.cl.release_program)(self.program);
            (self.cl.release_queue)(self.queue);
            (self.cl.release_context)(self.context);
        }
    }
}
