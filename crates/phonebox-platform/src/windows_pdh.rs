//! Minimal PDH (Performance Data Helper) bindings shared by the GPU and
//! network samplers. Counter paths are always English
//! (`PdhAddEnglishCounterW`), so they also work on a localized Windows.

use std::ffi::c_void;

const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

/// One PDH query. Dropping it closes the query and all its counters.
pub(super) struct Query {
    handle: isize,
}

impl Query {
    pub(super) fn open() -> Option<Self> {
        let mut handle = 0isize;
        (unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut handle) } == 0).then_some(Self { handle })
    }

    pub(super) fn add(&self, path: &str) -> Option<isize> {
        let path = wide(path);
        let mut counter = 0isize;
        (unsafe { PdhAddEnglishCounterW(self.handle, path.as_ptr(), 0, &mut counter) } == 0)
            .then_some(counter)
    }

    pub(super) fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.handle) == 0 }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}

/// The current formatted value of every instance of `counter`.
pub(super) fn values(counter: isize) -> Vec<(String, f64)> {
    if counter == 0 {
        return Vec::new();
    }
    let format = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
    let mut size = 0u32;
    let mut count = 0u32;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut size,
            &mut count,
            std::ptr::null_mut(),
        )
    };
    if status != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    // u64 words keep the buffer aligned for the PDH item structs.
    let mut words = vec![0u64; (size as usize + 7) / 8];
    let mut size = size;
    let mut count = count;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut size,
            &mut count,
            words.as_mut_ptr() as *mut c_void,
        )
    };
    if status != 0 {
        return Vec::new();
    }
    let stride = std::mem::size_of::<FmtItem>();
    let mut out = Vec::new();
    for index in 0..count as usize {
        let offset = index * stride;
        if offset + stride > words.len() * 8 {
            break;
        }
        let item = unsafe { &*(words.as_ptr().cast::<u8>().add(offset) as *const FmtItem) };
        // Instances of processes that just started have no valid value yet.
        if item.c_status != 0 && item.c_status != 1 {
            continue;
        }
        if item.name.is_null() {
            continue;
        }
        out.push((unsafe { utf16_ptr(item.name) }, item.value));
    }
    out
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn utf16z(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    utf16z_units(&units)
}

pub(super) fn utf16z_units(units: &[u16]) -> String {
    let len = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

unsafe fn utf16_ptr(pointer: *const u16) -> String {
    let mut len = 0usize;
    while len < 512 && *pointer.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(pointer, len))
}

#[repr(C)]
struct FmtItem {
    name: *mut u16,
    c_status: u32,
    value: f64,
}

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut isize) -> u32;
    fn PdhAddEnglishCounterW(
        query: isize,
        path: *const u16,
        user: usize,
        counter: *mut isize,
    ) -> u32;
    fn PdhCollectQueryData(query: isize) -> u32;
    fn PdhCloseQuery(query: isize) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: isize,
        format: u32,
        size: *mut u32,
        count: *mut u32,
        buffer: *mut c_void,
    ) -> u32;
}
