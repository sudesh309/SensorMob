//! Safe wrapper around the host-compiled firmware protocol code. Every sensor
//! it reports is flagged as simulated. Test support only.

use std::ffi::{c_char, CStr};

#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn sim_new() -> *mut Raw;
    fn sim_free(s: *mut Raw);
    fn sim_line(s: *mut Raw, bytes_per_s: u32);
    fn sim_advance(s: *mut Raw, us: u64);
    fn sim_now(s: *const Raw) -> u64;
    fn sim_receive(s: *mut Raw, t: *const c_char, n: usize);
    fn sim_take(s: *mut Raw) -> *const c_char;
    fn sim_rate(s: *const Raw, id: u8) -> u32;
    fn sim_linked(s: *const Raw) -> bool;
    fn sim_fail(s: *mut Raw, config: bool, send: bool);
    fn sim_fault(s: *mut Raw, id: u8, e: u8);
    fn sim_publish(s: *mut Raw, id: u8, a: f32, x: i32, y: i32, z: i32);
    fn sb_crc32(p: *const u8, n: usize) -> u32;
}

pub fn firmware_crc32(data: &[u8]) -> u32 {
    // SAFETY: pointer and length describe a valid slice.
    unsafe { sb_crc32(data.as_ptr(), data.len()) }
}

/// Simulated board: sensor 1 = one-channel f32, sensor 2 = three-channel i32.
pub struct SimMcu(*mut Raw);

// SAFETY: the C state has no thread affinity and is only reachable via &mut.
unsafe impl Send for SimMcu {}

impl Drop for SimMcu {
    fn drop(&mut self) {
        // SAFETY: created by sim_new, freed exactly once.
        unsafe { sim_free(self.0) }
    }
}

// SAFETY (all calls below): `self.0` is a live allocation from `sim_new`.
impl SimMcu {
    /// A freshly reset board.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let p = unsafe { sim_new() };
        assert!(!p.is_null());
        Self(p)
    }
    /// Tell the firmware what its serial line carries.
    pub fn line(&mut self, bytes_per_s: u32) {
        unsafe { sim_line(self.0, bytes_per_s) }
    }
    /// Advance simulated time and run the firmware poll function once.
    pub fn advance(&mut self, us: u64) {
        unsafe { sim_advance(self.0, us) }
    }
    pub fn now_us(&self) -> u64 {
        unsafe { sim_now(self.0) }
    }
    pub fn receive(&mut self, text: &str) {
        unsafe { sim_receive(self.0, text.as_ptr().cast(), text.len()) }
    }
    pub fn take(&mut self) -> Option<String> {
        let p = unsafe { sim_take(self.0) };
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_str().expect("ascii").to_owned())
    }
    pub fn rate_mhz(&self, id: u8) -> u32 {
        assert!((1..=2).contains(&id));
        unsafe { sim_rate(self.0, id) }
    }
    pub fn linked(&self) -> bool {
        unsafe { sim_linked(self.0) }
    }
    pub fn fail(&mut self, config: bool, send: bool) {
        unsafe { sim_fail(self.0, config, send) }
    }
    pub fn fault(&mut self, id: u8, error: u8) {
        unsafe { sim_fault(self.0, id, error) }
    }
    pub fn publish_volts(&mut self, v: f32) {
        unsafe { sim_publish(self.0, 1, v, 0, 0, 0) }
    }
    pub fn publish_imu(&mut self, v: [i32; 3]) {
        unsafe { sim_publish(self.0, 2, 0.0, v[0], v[1], v[2]) }
    }
}
