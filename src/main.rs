#![no_main]

mod config;
mod sys_stats;
mod web_server;
mod web_ui;
mod wifi;

use esp_idf_svc::log::EspLogger;
use log::{error, info, LevelFilter};
use std::{thread, time::Duration};

/// Explicit ESP-IDF entry point. `esp-idf-sys`'s binstart shim is deliberately
/// disabled: this symbol makes the firmware startup path explicit and auditable.
#[no_mangle]
pub extern "C" fn app_main() {
    esp_idf_sys::link_patches();
    raw_boot_banner();
    std::panic::set_hook(Box::new(panic_hook));
    EspLogger::initialize_default();
    log::set_max_level(LevelFilter::Info);
    info!("Starting Rust-OS; ESP-IDF entrypoint reached");
    firmware_main();
}

fn raw_boot_banner() {
    let reset_reason = unsafe { esp_idf_sys::esp_reset_reason() };
    let free_heap = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let minimum_heap = unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() };
    let mut chip = core::mem::MaybeUninit::<esp_idf_sys::esp_chip_info_t>::zeroed();
    let chip_result = unsafe { esp_idf_sys::esp_chip_info(chip.as_mut_ptr()) };
    let chip_revision = if chip_result == esp_idf_sys::ESP_OK {
        unsafe { chip.assume_init().revision }
    } else {
        0
    };

    println!("========================================");
    println!("[Rust-OS] app_main entered");
    println!(
        "[Rust-OS] reset_reason={} chip_revision={} free_heap={} min_free_heap={}",
        reset_reason as u32, chip_revision, free_heap, minimum_heap
    );
    println!("========================================");
}

fn panic_hook(info: &std::panic::PanicHookInfo<'_>) {
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "<unknown>".to_owned());
    let payload = if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "<non-string panic payload>".to_owned()
    };
    eprintln!(
        "[Rust-OS] PANIC at {location}: {payload}; free_heap={} min_free_heap={}",
        unsafe { esp_idf_sys::esp_get_free_heap_size() },
        unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() }
    );
}

fn firmware_main() -> ! {
    println!("[1/5] NVS");
    info!("[1/5] NVS");
    println!("[2/5] EventLoop");
    info!("[2/5] EventLoop");
    println!("[3/5] Netif");
    info!("[3/5] Netif");
    println!("[4/5] Wi-Fi AP");
    info!("[4/5] Starting Wi-Fi AP (driver retries internally)");
    let _wifi = match wifi::start_ap() {
        Ok(wifi) => wifi,
        Err(e) => {
            error!("Wi-Fi AP failed after retries: {e}");
            println!("[FATAL] Wi-Fi AP failed after retries: {e:?}");
            loop {
                thread::sleep(Duration::from_secs(10));
            }
        }
    };
    sys_stats::mark_started();
    info!("AP active: SSID={} IP={}", config::AP_SSID, config::AP_IPV4);
    println!(
        "[Rust-OS] AP active: SSID={} IP={}",
        config::AP_SSID,
        config::AP_IPV4
    );

    println!("[5/5] HTTP Server");
    info!("[5/5] HTTP Server");
    let mut server = None;
    for attempt in 1..=3 {
        info!("Starting HTTP server (attempt {attempt}/3)");
        match web_server::start() {
            Ok(running) => {
                server = Some(running);
                break;
            }
            Err(e) => {
                error!("HTTP server start attempt {attempt} failed: {e}");
                thread::sleep(Duration::from_secs(2));
            }
        }
    }
    let _server = match server {
        Some(server) => server,
        None => {
            error!("HTTP server failed after retries; AP remains active");
            loop {
                thread::sleep(Duration::from_secs(10));
            }
        }
    };
    info!("Dashboard at http://192.168.4.1; stats at /api/stats; health at /api/health");
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}
