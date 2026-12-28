#![no_main]

#[cfg(feature = "ble")]
mod bt;
mod config;
#[cfg(feature = "device-probe")]
mod device_probe;
mod protocol;
mod security;
mod sys_stats;
#[cfg(feature = "terminal")]
mod terminal;
mod web_server;
mod web_ui;
mod wifi;

use esp_idf_svc::log::EspLogger;
use log::{error, info, LevelFilter};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

extern "C" {
    #[link_name = "esp_rom_printf"]
    fn rom_printf(format: *const core::ffi::c_char, ...) -> core::ffi::c_int;
}

fn rom_banner(message: &'static [u8]) {
    unsafe {
        let _ = rom_printf(message.as_ptr().cast());
    }
}

fn rom_boot_metrics() {
    let reset = unsafe { esp_idf_sys::esp_reset_reason() } as u32;
    let free = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let minimum = unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() };
    let format = b"[BOOT] reset_reason=%u free_heap=%u min_free_heap=%u\r\n\0";
    unsafe {
        let _ = rom_printf(format.as_ptr().cast(), reset, free, minimum);
    }
}

/// Explicit ESP-IDF entry point. `esp-idf-sys`'s binstart shim is deliberately
/// disabled: this symbol makes the firmware startup path explicit and auditable.
#[no_mangle]
pub extern "C" fn app_main() {
    rom_banner(b"[Rust-OS] app_main entered\r\n\0");
    rom_boot_metrics();
    rom_banner(b"[BOOT] link_patches\r\n\0");
    esp_idf_sys::link_patches();
    raw_boot_banner();
    std::panic::set_hook(Box::new(panic_hook));
    EspLogger::initialize_default();
    log::set_max_level(LevelFilter::Info);
    match security::initialize() {
        Ok(Some(token)) => {
            println!("[SECURITY][PAIRING-TOKEN-BEGIN]");
            println!("X-RustOS-Token={token}");
            println!("[SECURITY][PAIRING-TOKEN-END]");
        }
        Ok(None) => println!(
            "[SECURITY] management mutations disabled: configure RUSTOS_AP_PASSWORD at build time"
        ),
        Err(error) => {
            error!("Management security initialization failed: {error}");
        }
    }
    info!("Starting Rust-OS; ESP-IDF entrypoint reached");
    firmware_main();
}

fn raw_boot_banner() {
    println!("========================================");
    println!("[Rust-OS] app_main entered");
    println!("[Rust-OS] {}", sys_stats::boot_diagnostics());
    println!("========================================");
}

fn panic_hook(info: &std::panic::PanicHookInfo<'_>) {
    rom_banner(b"[PANIC] Rust panic before or during firmware startup\r\n\0");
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
    rom_banner(b"[1/5] NVS\r\n\0");
    println!("[1/5] NVS");
    info!("[1/5] NVS");
    rom_banner(b"[2/5] EventLoop\r\n\0");
    println!("[2/5] EventLoop");
    info!("[2/5] EventLoop");
    rom_banner(b"[3/5] Netif\r\n\0");
    println!("[3/5] Netif");
    info!("[3/5] Netif");
    rom_banner(b"[4/5] Wi-Fi AP\r\n\0");
    println!("[4/5] Wi-Fi AP");
    info!("[4/5] Starting Wi-Fi AP (driver retries internally)");
    let wifi = Arc::new(Mutex::new(start_wifi_or_restart()));
    sys_stats::mark_started();
    info!("AP active: SSID={} IP={}", config::AP_SSID, config::AP_IPV4);
    println!(
        "[Rust-OS] AP active: SSID={} IP={}",
        config::AP_SSID,
        config::AP_IPV4
    );

    rom_banner(b"[5/5] HTTP Server\r\n\0");
    println!("[5/5] HTTP Server");
    info!("[5/5] HTTP Server");
    let mut server = None;
    for attempt in 1..=3 {
        info!("Starting HTTP server (attempt {attempt}/3)");
        match web_server::start(Arc::clone(&wifi)) {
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
        None => fatal_restart("HTTP server failed after every start attempt"),
    };
    info!("Dashboard at http://192.168.4.1; stats at /api/stats; health at /api/health");
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

const BOOT_ATTEMPTS: u32 = 2;

fn start_wifi_or_restart() -> wifi::RunningWifi {
    for attempt in 1..=BOOT_ATTEMPTS {
        match wifi::start_ap() {
            Ok(wifi) => return wifi,
            Err(error) => {
                error!("Wi-Fi AP start attempt {attempt}/{BOOT_ATTEMPTS} failed: {error}");
                println!("[BOOT] Wi-Fi AP start attempt {attempt}/{BOOT_ATTEMPTS} failed: {error}");
                if attempt < BOOT_ATTEMPTS {
                    thread::sleep(Duration::from_secs(u64::from(attempt) * 3));
                }
            }
        }
    }
    fatal_restart("Wi-Fi AP failed after every boot attempt")
}

/// A device that never finishes startup is unreachable, so it can only be
/// recovered by hand. Restarting turns a transient driver failure into a retry
/// loop visible on UART instead of a silent hang.
/// shortcut: bounded retries then reboot; add an NVS failure counter and an OTA
/// rollback guard if a permanent boot loop is ever observed on hardware.
fn fatal_restart(reason: &str) -> ! {
    error!("{reason}; restarting in 5 s");
    println!("[FATAL] {reason}; restarting in 5 s");
    thread::sleep(Duration::from_secs(5));
    unsafe { esp_idf_sys::esp_restart() };
    #[allow(unreachable_code)]
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}
