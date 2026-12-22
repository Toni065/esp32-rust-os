use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static START_SECONDS: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn mark_started() {
    START_SECONDS.store(monotonic_seconds(), Ordering::Relaxed);
    STARTED.store(true, Ordering::Release);
}

pub fn uptime_seconds() -> u64 {
    if !STARTED.load(Ordering::Acquire) {
        0
    } else {
        u64::from(monotonic_seconds().wrapping_sub(START_SECONDS.load(Ordering::Relaxed)))
    }
}

fn monotonic_seconds() -> u32 {
    let micros = unsafe { esp_idf_sys::esp_timer_get_time() };
    let seconds = u64::try_from(micros).unwrap_or_default() / 1_000_000;
    u32::try_from(seconds)
        .unwrap_or_else(|_| u32::try_from(seconds % (u64::from(u32::MAX) + 1)).unwrap_or_default())
}

pub fn free_heap() -> u32 {
    unsafe { esp_idf_sys::esp_get_free_heap_size() }
}

pub fn boot_diagnostics() -> String {
    let reset_reason = unsafe { esp_idf_sys::esp_reset_reason() };
    format!(
        "reset_reason={} chip_revision=unavailable free_heap={} min_free_heap={}",
        reset_reason as u32,
        free_heap(),
        unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() }
    )
}

pub fn connected_clients() -> u32 {
    unsafe {
        let mut list: esp_idf_sys::wifi_sta_list_t = core::mem::zeroed();
        if esp_idf_sys::esp_wifi_ap_get_sta_list(&mut list) == esp_idf_sys::ESP_OK {
            u32::try_from(list.num).unwrap_or(0)
        } else {
            0
        }
    }
}

pub fn health_json() -> String {
    format!(
        "{{\"status\":\"ok\",\"uptime_s\":{},\"free_heap\":{}}}",
        uptime_seconds(),
        free_heap()
    )
}

pub fn json() -> String {
    let uptime = uptime_seconds();
    let minimum = unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() };
    let core_count = esp_idf_hal::cpu::CORES;
    let seconds = uptime % 60;
    let minutes = (uptime / 60) % 60;
    let hours = uptime / 3600;
    format!(
        "{{\"device\":\"ESP32-RustOS\",\"uptime_seconds\":{},\"uptime_s\":{},\"uptime\":\"{:02}:{:02}:{:02}\",\"free_heap_bytes\":{},\"free_heap\":{},\"min_free_heap_bytes\":{},\"ap_clients\":{},\"cores\":{},\"chip_revision\":null,\"wifi_mode\":\"AP\",\"ap_ssid\":\"{}\",\"ap_ip\":\"{}\"}}",
        uptime, uptime, hours, minutes, seconds, free_heap(), free_heap(), minimum, connected_clients(), core_count, crate::config::AP_SSID, crate::config::AP_IPV4
    )
}
