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
    println!("[Rust-OS] app_main entered");
    esp_idf_sys::link_patches();
    EspLogger::initialize_default();
    log::set_max_level(LevelFilter::Info);
    info!("Starting Rust-OS; ESP-IDF entrypoint reached");
    firmware_main();
}

fn firmware_main() -> ! {
    info!("Starting Wi-Fi AP (driver retries internally)");
    let _wifi = match wifi::start_ap() {
        Ok(wifi) => wifi,
        Err(e) => {
            error!("Wi-Fi AP failed after retries: {e}");
            loop { thread::sleep(Duration::from_secs(10)); }
        }
    };
    sys_stats::mark_started();
    info!("AP active: SSID={} IP=192.168.4.1", config::AP_SSID);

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
            loop { thread::sleep(Duration::from_secs(10)); }
        }
    };
    info!("Dashboard at http://192.168.4.1; stats at /api/stats; health at /api/health");
    loop { thread::sleep(Duration::from_secs(60)); }
}
