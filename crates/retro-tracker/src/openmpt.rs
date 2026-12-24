//! MOD / XM / IT / S3M (and everything else libopenmpt understands) through
//! the vendored, statically linked libopenmpt C API.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{self, NonNull};

use retro_audio::{DecodeError, Decoder, Interpolation, Position, TrackInfo};

mod ffi {
    use super::*;

    #[repr(C)]
    pub struct Module {
        _opaque: [u8; 0],
    }

    pub type LogFunc = unsafe extern "C" fn(message: *const c_char, user: *mut c_void);
    pub type ErrorFunc = unsafe extern "C" fn(error: c_int, user: *mut c_void) -> c_int;

    pub const RENDER_STEREOSEPARATION_PERCENT: c_int = 2;
    pub const RENDER_INTERPOLATIONFILTER_LENGTH: c_int = 3;

    extern "C" {
        pub fn openmpt_log_func_silent(message: *const c_char, user: *mut c_void);
        pub fn openmpt_free_string(s: *const c_char);

        pub fn openmpt_module_create_from_memory2(
            filedata: *const c_void,
            filesize: usize,
            logfunc: Option<LogFunc>,
            loguser: *mut c_void,
            errfunc: Option<ErrorFunc>,
            erruser: *mut c_void,
            error: *mut c_int,
            error_message: *mut *const c_char,
            ctls: *const c_void,
        ) -> *mut Module;
        pub fn openmpt_module_destroy(module: *mut Module);

        pub fn openmpt_module_select_subsong(module: *mut Module, subsong: i32) -> c_int;
        pub fn openmpt_module_set_repeat_count(module: *mut Module, repeat_count: i32) -> c_int;
        pub fn openmpt_module_get_duration_seconds(module: *mut Module) -> f64;
        pub fn openmpt_module_set_position_seconds(module: *mut Module, seconds: f64) -> f64;
        pub fn openmpt_module_get_position_seconds(module: *mut Module) -> f64;
        pub fn openmpt_module_set_render_param(module: *mut Module, param: c_int, value: i32) -> c_int;
        pub fn openmpt_module_read_interleaved_float_stereo(
            module: *mut Module,
            samplerate: i32,
            count: usize,
            interleaved_stereo: *mut f32,
        ) -> usize;
        pub fn openmpt_module_get_metadata(module: *mut Module, key: *const c_char) -> *const c_char;
        pub fn openmpt_module_get_current_order(module: *mut Module) -> i32;
        pub fn openmpt_module_get_current_pattern(module: *mut Module) -> i32;
        pub fn openmpt_module_get_current_row(module: *mut Module) -> i32;
        pub fn openmpt_module_get_current_playing_channels(module: *mut Module) -> i32;
        pub fn openmpt_module_get_current_channel_vu_mono(module: *mut Module, channel: i32) -> f32;
        pub fn openmpt_module_get_num_subsongs(module: *mut Module) -> i32;
        pub fn openmpt_module_get_num_channels(module: *mut Module) -> i32;
        pub fn openmpt_module_get_num_orders(module: *mut Module) -> i32;
        pub fn openmpt_module_get_subsong_name(module: *mut Module, index: i32) -> *const c_char;
        pub fn openmpt_module_get_pattern_num_rows(module: *mut Module, pattern: i32) -> i32;
        pub fn openmpt_module_ctl_set_boolean(module: *mut Module, ctl: *const c_char, value: c_int) -> c_int;
    }
}

/// Takes ownership of a string allocated by libopenmpt.
///
/// # Safety
/// `s` must be null or a string returned by a libopenmpt API that documents
/// `openmpt_free_string` as its deallocator, not yet freed.
unsafe fn take_string(s: *const c_char) -> String {
    if s.is_null() {
        return String::new();
    }
    let out = CStr::from_ptr(s).to_string_lossy().trim().to_owned();
    ffi::openmpt_free_string(s);
    out
}

pub struct OpenMptDecoder {
    module: NonNull<ffi::Module>,
    sample_rate: u32,
    info: TrackInfo,
    subsong: usize,
    num_orders: u32,
}

// SAFETY: an `openmpt_module` has no thread affinity; it only requires that
// calls on one instance are not made concurrently, which `&mut self` /
// exclusive ownership of the pointer guarantees.
unsafe impl Send for OpenMptDecoder {}

impl OpenMptDecoder {
    pub fn open(bytes: &[u8], sample_rate: u32) -> Result<Self, DecodeError> {
        if sample_rate == 0 || sample_rate > i32::MAX as u32 {
            return Err(DecodeError(format!("unsupported sample rate {sample_rate}")));
        }
        let mut error: c_int = 0;
        let mut error_message: *const c_char = ptr::null();
        // SAFETY: the buffer is valid for `bytes.len()` bytes for the whole
        // call (libopenmpt copies what it needs); out-pointers are valid.
        let raw = unsafe {
            ffi::openmpt_module_create_from_memory2(
                bytes.as_ptr().cast(),
                bytes.len(),
                Some(ffi::openmpt_log_func_silent),
                ptr::null_mut(),
                None,
                ptr::null_mut(),
                &mut error,
                &mut error_message,
                ptr::null(),
            )
        };
        // SAFETY: on failure libopenmpt hands us an owned message (or null).
        let message = unsafe { take_string(error_message) };
        let Some(module) = NonNull::new(raw) else {
            let detail = if message.is_empty() {
                format!("libopenmpt error {error}")
            } else {
                message
            };
            return Err(DecodeError(format!("not a playable tracker module: {detail}")));
        };

        let mut decoder = Self {
            module,
            sample_rate,
            info: TrackInfo::default(),
            subsong: 0,
            num_orders: 0,
        };
        decoder.load_info();
        // Play the first subsong once, rather than libopenmpt's default of
        // chaining every subsong back to back.
        decoder.select_subsong(0);
        Ok(decoder)
    }

    fn m(&self) -> *mut ffi::Module {
        self.module.as_ptr()
    }

    fn metadata(&self, key: &str) -> String {
        let key = CString::new(key).expect("metadata keys are literals");
        // SAFETY: valid module, NUL-terminated key, result owned by us.
        unsafe { take_string(ffi::openmpt_module_get_metadata(self.m(), key.as_ptr())) }
    }

    fn load_info(&mut self) {
        // SAFETY (whole fn): `self.module` is a live module.
        let num_subsongs = unsafe { ffi::openmpt_module_get_num_subsongs(self.m()) }.max(1);
        let subsongs = (0..num_subsongs)
            .map(|i| {
                let name = unsafe { take_string(ffi::openmpt_module_get_subsong_name(self.m(), i)) };
                if name.is_empty() {
                    format!("Subsong {}", i + 1)
                } else {
                    name
                }
            })
            .collect();

        let long = self.metadata("type_long");
        let short = self.metadata("type").to_uppercase();
        let format = match (long.is_empty(), short.is_empty()) {
            (false, false) => format!("{long} ({short})"),
            (false, true) => long,
            (true, false) => short,
            (true, true) => "Tracker module".to_owned(),
        };

        self.num_orders = unsafe { ffi::openmpt_module_get_num_orders(self.m()) }.max(0) as u32;
        self.info = TrackInfo {
            title: self.metadata("title"),
            artist: self.metadata("artist"),
            format,
            duration_secs: unsafe { ffi::openmpt_module_get_duration_seconds(self.m()) }.max(0.0),
            channels: unsafe { ffi::openmpt_module_get_num_channels(self.m()) }.max(0) as u32,
            subsongs,
            message: self.metadata("message"),
        };
    }
}

impl Drop for OpenMptDecoder {
    fn drop(&mut self) {
        // SAFETY: we own the module and never use it afterwards.
        unsafe { ffi::openmpt_module_destroy(self.m()) }
    }
}

impl Decoder for OpenMptDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn render(&mut self, out: &mut [f32]) -> usize {
        let frames = out.len() / 2;
        if frames == 0 {
            return 0;
        }
        // SAFETY: `out` has room for `frames` interleaved stereo frames.
        unsafe {
            ffi::openmpt_module_read_interleaved_float_stereo(
                self.m(),
                self.sample_rate as i32,
                frames,
                out.as_mut_ptr(),
            )
        }
        .min(frames)
    }

    fn seek(&mut self, seconds: f64) {
        let target = if seconds.is_finite() {
            seconds.clamp(0.0, self.info.duration_secs)
        } else {
            0.0
        };
        // SAFETY: live module.
        unsafe { ffi::openmpt_module_set_position_seconds(self.m(), target) };
    }

    fn position(&self) -> Position {
        // SAFETY (whole fn): live module; these getters only read state.
        let m = self.m();
        let (seconds, order, pattern, row, playing) = unsafe {
            (
                ffi::openmpt_module_get_position_seconds(m),
                ffi::openmpt_module_get_current_order(m),
                ffi::openmpt_module_get_current_pattern(m),
                ffi::openmpt_module_get_current_row(m),
                ffi::openmpt_module_get_current_playing_channels(m),
            )
        };
        let rows = unsafe { ffi::openmpt_module_get_pattern_num_rows(m, pattern) }.max(0) as u32;
        let channel_levels = (0..self.info.channels as i32)
            .map(|ch| {
                let vu = unsafe { ffi::openmpt_module_get_current_channel_vu_mono(m, ch) };
                if vu.is_finite() {
                    vu.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect();
        Position {
            seconds: seconds.max(0.0),
            subsong: self.subsong,
            order: Some((order.max(0) as u32, self.num_orders)),
            pattern: Some(pattern.max(0) as u32),
            row: Some((row.max(0) as u32, rows)),
            active_channels: playing.max(0) as u32,
            channel_levels,
        }
    }

    fn set_looping(&mut self, looping: bool) {
        // SAFETY: live module. -1 repeats forever, 0 plays once.
        unsafe { ffi::openmpt_module_set_repeat_count(self.m(), if looping { -1 } else { 0 }) };
    }

    fn select_subsong(&mut self, index: usize) {
        if index >= self.info.subsongs.len() {
            return;
        }
        // SAFETY: live module, index checked against the subsong count.
        unsafe {
            if ffi::openmpt_module_select_subsong(self.m(), index as i32) == 0 {
                return;
            }
            self.subsong = index;
            self.info.duration_secs = ffi::openmpt_module_get_duration_seconds(self.m()).max(0.0);
            ffi::openmpt_module_set_position_seconds(self.m(), 0.0);
        }
    }

    fn set_stereo_separation(&mut self, percent: u32) {
        let percent = percent.min(200) as i32;
        // SAFETY: live module.
        unsafe {
            ffi::openmpt_module_set_render_param(self.m(), ffi::RENDER_STEREOSEPARATION_PERCENT, percent)
        };
    }

    fn set_interpolation(&mut self, mode: Interpolation) {
        let length = match mode {
            Interpolation::Default => 0,
            Interpolation::Nearest => 1,
            Interpolation::Linear => 2,
            Interpolation::Cubic => 4,
            Interpolation::Sinc => 8,
        };
        // libopenmpt's Amiga (Paula) resampler overrides the filter length
        // for Amiga formats, so an explicit choice has to switch it off to
        // have any audible effect on .mod files.
        let emulate_amiga = c_int::from(mode == Interpolation::Default);
        // SAFETY: live module; the ctl name is a NUL-terminated literal.
        unsafe {
            ffi::openmpt_module_ctl_set_boolean(
                self.m(),
                c"render.resampler.emulate_amiga".as_ptr(),
                emulate_amiga,
            );
            ffi::openmpt_module_set_render_param(self.m(), ffi::RENDER_INTERPOLATIONFILTER_LENGTH, length);
        }
    }
}
