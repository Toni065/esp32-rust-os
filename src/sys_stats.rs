use core::sync::atomic::{AtomicI64, Ordering};

static START_US: AtomicI64 = AtomicI64::new(0);

pub fn mark_started() {
    START_US.store(
        unsafe { esp_idf_sys::esp_timer_get_time() },
        Ordering::Relaxed,
    );
}

pub fn uptime_seconds() -> u64 {
    let now = unsafe { esp_idf_sys::esp_timer_get_time() };
    let start = START_US.load(Ordering::Relaxed);
    if start <= 0 {
        0
    } else {
        now.saturating_sub(start)
            .max(0)
            .checked_div(1_000_000)
            .unwrap_or(0) as u64
    }
}

pub fn free_heap() -> u32 {
    unsafe { esp_idf_sys::esp_get_free_heap_size() }
}

pub fn chip_revision() -> u32 {
    let mut chip = core::mem::MaybeUninit::<esp_idf_sys::esp_chip_info_t>::zeroed();
    let result = unsafe { esp_idf_sys::esp_chip_info(chip.as_mut_ptr()) };
    if result == esp_idf_sys::ESP_OK {
        let chip = unsafe { chip.assume_init() };
        u32::try_from(chip.revision).unwrap_or(0)
    } else {
        0
    }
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
    let chip_revision = chip_revision();
    let seconds = uptime % 60;
    let minutes = (uptime / 60) % 60;
    let hours = uptime / 3600;
    format!(
        "{{\"device\":\"ESP32-RustOS\",\"uptime_seconds\":{},\"uptime_s\":{},\"uptime\":\"{:02}:{:02}:{:02}\",\"free_heap_bytes\":{},\"free_heap\":{},\"min_free_heap_bytes\":{},\"ap_clients\":{},\"cores\":{},\"chip_revision\":{},\"wifi_mode\":\"AP\",\"ap_ssid\":\"{}\",\"ap_ip\":\"{}\"}}",
        uptime, uptime, hours, minutes, seconds, free_heap(), free_heap(), minimum, connected_clients(), core_count, chip_revision, crate::config::AP_SSID, crate::config::AP_IPV4
    )
}
