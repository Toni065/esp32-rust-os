use embedded_svc::wifi::{AccessPointConfiguration, AuthMethod, Configuration};
use esp_idf_hal::peripherals::Peripherals;
use esp_idf_svc::{eventloop::EspSystemEventLoop, nvs::EspDefaultNvsPartition, wifi::EspWifi};
use std::{thread, time::Duration};

pub type RunningWifi = EspWifi<'static>;

pub fn start_ap() -> anyhow_free::Result<RunningWifi> {
    crate::config::validate().map_err(anyhow_free::Error::Static)?;
    let peripherals = Peripherals::take().map_err(|_| anyhow_free::Error::Static("ESP32 peripherals already taken"))?;
    let sysloop = EspSystemEventLoop::take().map_err(|_| anyhow_free::Error::Static("event loop initialization failed"))?;
    let nvs = EspDefaultNvsPartition::take().map_err(|_| anyhow_free::Error::Static("NVS initialization failed"))?;
    let mut wifi = EspWifi::new(peripherals.modem, sysloop, Some(nvs))
        .map_err(|e| anyhow_free::Error::Owned(format!("Wi-Fi driver initialization: {e}")))?;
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
    })).map_err(|e| anyhow_free::Error::Owned(format!("AP configuration: {e}")))?;

    let mut last_error = None;
    for attempt in 1..=3 {
        match wifi.start() {
            Ok(()) => return Ok(wifi),
            Err(e) => {
                last_error = Some(format!("AP start attempt {attempt}/3: {e}"));
                let _ = wifi.stop();
                thread::sleep(Duration::from_secs(2));
            }
        }
    }
    Err(anyhow_free::Error::Owned(last_error.unwrap_or_else(|| "AP start failed".into())))
}

pub mod anyhow_free {
    #[derive(Debug)]
    pub enum Error { Static(&'static str), Owned(String) }
    impl core::fmt::Display for Error {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self { Self::Static(s) => f.write_str(s), Self::Owned(s) => f.write_str(s) }
        }
    }
    pub type Result<T> = core::result::Result<T, Error>;
}
