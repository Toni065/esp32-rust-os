use embedded_svc::wifi::{AccessPointConfiguration, AuthMethod, Configuration};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use esp_idf_hal::peripherals::Peripherals;

pub type RunningWifi = EspWifi<'static>;

pub fn start_ap() -> anyhow_free::Result<RunningWifi> {
    crate::config::validate().map_err(anyhow_free::Error::Static)?;
    let peripherals = Peripherals::take().map_err(|_| anyhow_free::Error::Static("ESP32 peripherals already taken"))?;
    let sysloop = EspSystemEventLoop::take().map_err(|_| anyhow_free::Error::Static("event loop initialization failed"))?;
    let nvs = EspDefaultNvsPartition::take().map_err(|_| anyhow_free::Error::Static("NVS initialization failed"))?;
    let mut wifi = EspWifi::new(peripherals.modem, sysloop, Some(nvs))
        .map_err(|_| anyhow_free::Error::Static("Wi-Fi driver initialization failed"))?;
    let ssid = crate::config::AP_SSID.try_into().map_err(|_| anyhow_free::Error::Static("invalid AP SSID"))?;
    let password = crate::config::AP_PASSWORD.try_into().map_err(|_| anyhow_free::Error::Static("invalid AP password"))?;
    wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
        ssid,
        password,
        channel: crate::config::AP_CHANNEL,
        auth_method: if crate::config::AP_PASSWORD.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
        ssid_hidden: false,
        max_connections: crate::config::AP_MAX_CONNECTIONS,
        ..Default::default()
    })).map_err(|_| anyhow_free::Error::Static("AP configuration failed"))?;
    wifi.start().map_err(|_| anyhow_free::Error::Static("AP start failed"))?;
    Ok(wifi)
}

/// Tiny static error type to avoid pulling in a general-purpose error framework.
pub mod anyhow_free {
    #[derive(Debug)]
    pub enum Error { Static(&'static str) }
    pub type Result<T> = core::result::Result<T, Error>;
}
