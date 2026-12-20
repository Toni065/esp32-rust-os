mod config;
mod sys_stats;
mod web_server;
mod web_ui;
mod wifi;

use esp_idf_svc::log::EspLogger;
use log::{error, info};
use std::{thread, time::Duration};

fn main() {
    esp_idf_sys::link_patches();
    EspLogger::initialize_default();
    info!("Starting Rust-OS MVP");

    let _wifi = match wifi::start_ap() {
        Ok(wifi) => wifi,
        Err(e) => {
            error!("Wi-Fi startup error: {:?}", e);
            loop { thread::sleep(Duration::from_secs(60)); }
        }
    };
    sys_stats::mark_started();
    info!("AP is active; connect to {} at http://192.168.4.1", config::AP_SSID);

    let _server = match web_server::start() {
        Ok(server) => server,
        Err(e) => {
            error!("HTTP server startup error: {}", e);
            loop { thread::sleep(Duration::from_secs(60)); }
        }
    };
    info!("Dashboard and /api/stats are serving");
    loop { thread::sleep(Duration::from_secs(60)); }
}
