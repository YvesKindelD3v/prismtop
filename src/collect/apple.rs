//! Apple Silicon GPU load and power through the private IOReport library,
//! the same source `powermetrics` uses. No root required.

use std::ffi::c_void;
use std::time::Instant;

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionaryGetValue, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};

use super::gpu::Gpu;

#[link(name = "IOReport", kind = "dylib")]
unsafe extern "C" {
    fn IOReportCopyChannelsInGroup(
        g: CFStringRef,
        s: CFStringRef,
        a: u64,
        b: u64,
        c: u64,
    ) -> CFMutableDictionaryRef;
    fn IOReportMergeChannels(a: CFDictionaryRef, b: CFDictionaryRef, c: CFTypeRef);
    fn IOReportCreateSubscription(
        a: *const c_void,
        channels: CFMutableDictionaryRef,
        out: *mut CFMutableDictionaryRef,
        id: u64,
        b: CFTypeRef,
    ) -> *const c_void;
    fn IOReportCreateSamples(
        sub: *const c_void,
        channels: CFMutableDictionaryRef,
        a: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportCreateSamplesDelta(
        prev: CFDictionaryRef,
        next: CFDictionaryRef,
        a: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportStateGetCount(channel: CFDictionaryRef) -> i32;
    fn IOReportStateGetNameForIndex(channel: CFDictionaryRef, i: i32) -> CFStringRef;
    fn IOReportStateGetResidency(channel: CFDictionaryRef, i: i32) -> i64;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, i: i32) -> i64;
}

/// Borrowed CFString (get rule) to Rust string.
fn text(s: CFStringRef) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe { CFString::wrap_under_get_rule(s) }.to_string()
}

/// Owned CoreFoundation object (create rule), released on drop.
fn owned(r: CFTypeRef) -> Option<CFType> {
    (!r.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(r) })
}

pub struct IoReport {
    subscription: *const c_void,
    channels: CFType,
    previous: Option<(CFType, Instant)>,
}

// SAFETY: the handles are owned and used by the sampler thread only.
unsafe impl Send for IoReport {}

impl IoReport {
    pub fn new() -> Option<Self> {
        unsafe {
            let group = |name: &'static str, sub: Option<&'static str>| {
                let n = CFString::from_static_string(name);
                let s = sub.map(CFString::from_static_string);
                let s_ref = s
                    .as_ref()
                    .map_or(std::ptr::null(), |s| s.as_concrete_TypeRef());
                IOReportCopyChannelsInGroup(n.as_concrete_TypeRef(), s_ref, 0, 0, 0)
            };
            let gpu = group("GPU Stats", Some("GPU Performance States"));
            let channels = owned(gpu as CFTypeRef)?;
            if let Some(energy) = owned(group("Energy Model", None) as CFTypeRef) {
                IOReportMergeChannels(
                    gpu,
                    energy.as_CFTypeRef() as CFDictionaryRef,
                    std::ptr::null(),
                );
            }
            let mut subscribed: CFMutableDictionaryRef = std::ptr::null_mut();
            let subscription = IOReportCreateSubscription(
                std::ptr::null(),
                gpu,
                &mut subscribed,
                0,
                std::ptr::null(),
            );
            if subscription.is_null() {
                return None;
            }
            Some(Self {
                subscription,
                channels,
                previous: None,
            })
        }
    }

    /// Returns `None` on the first call, which only records the baseline.
    pub fn sample(&mut self) -> Option<Gpu> {
        let channels = self.channels.as_CFTypeRef() as CFMutableDictionaryRef;
        let now = unsafe { IOReportCreateSamples(self.subscription, channels, std::ptr::null()) };
        let now = owned(now as CFTypeRef)?;
        let previous = self.previous.replace((now.clone(), Instant::now()));
        let (prev, at) = previous?;
        let seconds = at.elapsed().as_secs_f32().max(0.001);

        let mut gpu = Gpu {
            name: "Apple GPU".into(),
            ..Gpu::default()
        };
        unsafe {
            let delta = owned(IOReportCreateSamplesDelta(
                prev.as_CFTypeRef() as CFDictionaryRef,
                now.as_CFTypeRef() as CFDictionaryRef,
                std::ptr::null(),
            ) as CFTypeRef)?;
            let key = CFString::from_static_string("IOReportChannels");
            let list = CFDictionaryGetValue(
                delta.as_CFTypeRef() as CFDictionaryRef,
                key.as_concrete_TypeRef() as *const c_void,
            ) as CFArrayRef;
            if list.is_null() {
                return None;
            }
            let list: CFArray<*const c_void> = CFArray::wrap_under_get_rule(list);
            for item in list.iter() {
                let channel = *item as CFDictionaryRef;
                match text(IOReportChannelGetChannelName(channel)).as_str() {
                    "GPUPH" => {
                        let (mut busy, mut total) = (0i64, 0i64);
                        for i in 0..IOReportStateGetCount(channel) {
                            let ticks = IOReportStateGetResidency(channel, i);
                            let state = text(IOReportStateGetNameForIndex(channel, i));
                            total += ticks;
                            if !matches!(state.as_str(), "OFF" | "IDLE" | "DOWN") {
                                busy += ticks;
                            }
                        }
                        if total > 0 {
                            gpu.util = Some(busy as f32 / total as f32 * 100.0);
                        }
                    }
                    "GPU Energy" => {
                        let scale = match text(IOReportChannelGetUnitLabel(channel)).trim() {
                            "mJ" => 1e-3,
                            "uJ" => 1e-6,
                            "nJ" => 1e-9,
                            _ => continue,
                        };
                        let joules = IOReportSimpleGetIntegerValue(channel, 0) as f32 * scale;
                        gpu.power_w = Some(joules / seconds);
                    }
                    _ => {}
                }
            }
        }
        Some(gpu)
    }
}
