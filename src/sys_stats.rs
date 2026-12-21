use core::sync::atomic::{AtomicU32, Ordering};

static START_US: AtomicU32 = AtomicU32::new(0);

pub fn mark_started() {
    START_US.store(unsafe { esp_idf_sys::esp_timer_get_time() } as u32, Ordering::Relaxed);
}

pub fn json() -> String {
    let now = unsafe { esp_idf_sys::esp_timer_get_time() };
    let start = START_US.load(Ordering::Relaxed);
    let elapsed_us = if start != 0 {
        (now as u32).wrapping_sub(start)
    } else {
        0
    };
    let uptime = (elapsed_us / 1_000_000) as u64;
    let free = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let minimum = unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() };
    let core_count = esp_idf_hal::cpu::CORES;
    let revision = 0;
    let seconds = uptime % 60;
    let minutes = (uptime / 60) % 60;
    let hours = uptime / 3600;
    format!(
        "{{\"device\":\"ESP32-RustOS\",\"uptime_seconds\":{},\"uptime\":\"{:02}:{:02}:{:02}\",\"free_heap_bytes\":{},\"min_free_heap_bytes\":{},\"cores\":{},\"chip_revision\":{},\"wifi_mode\":\"AP\",\"ap_ssid\":\"{}\",\"ap_ip\":\"192.168.4.1\"}}",
        uptime, hours, minutes, seconds, free, minimum, core_count, revision, crate::config::AP_SSID
    )
}
