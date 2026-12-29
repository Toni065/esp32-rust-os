#![no_main]

#[cfg(feature = "ble")]
mod bt;
mod config;
#[cfg(feature = "device-probe")]
mod device_probe;
mod events;
mod protocol;
mod security;
mod sys_stats;
#[cfg(feature = "terminal")]
mod terminal;
mod web_server;
mod web_ui;
mod wifi;

use core::ffi::CStr;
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

/// Earliest possible UART write: usable before the logger exists. `&CStr` makes
/// the NUL termination a type-level guarantee instead of a hand-written `\0`.
fn rom_banner(message: &CStr) {
    unsafe {
        let _ = rom_printf(message.as_ptr());
    }
}

fn rom_boot_metrics() {
    let reset = unsafe { esp_idf_sys::esp_reset_reason() } as u32;
    let free = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let minimum = unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() };
    unsafe {
        let _ = rom_printf(
            c"[BOOT] reset_reason=%u free_heap=%u min_free_heap=%u\r\n".as_ptr(),
            reset,
            free,
            minimum,
        );
    }
}

/// Explicit ESP-IDF entry point. `esp-idf-sys`'s binstart shim is deliberately
/// disabled: this symbol makes the firmware startup path explicit and auditable.
#[no_mangle]
pub extern "C" fn app_main() {
    rom_banner(c"[Rust-OS] app_main entered\r\n");
    rom_boot_metrics();
    rom_banner(c"[BOOT] link_patches\r\n");
    esp_idf_sys::link_patches();
    raw_boot_banner();
    std::panic::set_hook(Box::new(panic_hook));
    EspLogger::initialize_default();
    log::set_max_level(LevelFilter::Info);
    if let Err(error) = security::initialize() {
        error!("Dashboard login initialization failed: {error}");
    }
    events::record("boot", "app_main reached");
    info!("Starting Rust-OS; ESP-IDF entrypoint reached");
    firmware_main();
}

fn raw_boot_banner() {
    println!("========================================");
    println!("[Rust-OS] {}", sys_stats::boot_diagnostics());
    println!("========================================");
}

fn panic_hook(info: &std::panic::PanicHookInfo<'_>) {
    rom_banner(c"[PANIC] Rust panic before or during firmware startup\r\n");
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
    // Startup stages go to the logger only. The ROM banner exists for the two
    // moments that must survive a broken logger: entry and panic.
    info!("[1/5] NVS");
    info!("[2/5] EventLoop");
    info!("[3/5] Netif");
    info!("[4/5] Starting Wi-Fi AP (driver retries internally)");
    let wifi = Arc::new(Mutex::new(start_wifi_or_restart()));
    sys_stats::mark_started();
    info!("Hotspot active: SSID={} IP={}", config::AP_SSID, config::AP_IPV4);
    println!(
        "[Rust-OS] hotspot active: SSID={} IP={} login owner={}",
        config::AP_SSID,
        config::AP_IPV4,
        config::OWNER
    );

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
    events::record("http", "dashboard listening on 192.168.4.1");
    info!("Dashboard at http://192.168.4.1 (login) ; events at /api/events");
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
