use embedded_svc::ipv4::{Configuration as IpConfiguration, Mask, RouterConfiguration, Subnet};
use embedded_svc::wifi::{AccessPointConfiguration, AuthMethod, Configuration};
use esp_idf_hal::peripherals::Peripherals;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    netif::{EspNetif, NetifConfiguration},
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use std::{net::Ipv4Addr, thread, time::Duration};

pub struct RunningWifi {
    _sysloop: EspSystemEventLoop,
    _nvs: EspDefaultNvsPartition,
    _wifi: EspWifi<'static>,
}

pub fn start_ap() -> anyhow_free::Result<RunningWifi> {
    crate::config::validate().map_err(anyhow_free::Error::Static)?;
    let peripherals = Peripherals::take()
        .map_err(|_| anyhow_free::Error::Static("ESP32 peripherals already taken"))?;
    let sysloop = EspSystemEventLoop::take()
        .map_err(|_| anyhow_free::Error::Static("event loop initialization failed"))?;
    let nvs = EspDefaultNvsPartition::take()
        .map_err(|_| anyhow_free::Error::Static("NVS initialization failed"))?;
    let mut wifi = EspWifi::new(peripherals.modem, sysloop.clone(), Some(nvs.clone()))
        .map_err(|e| anyhow_free::Error::Owned(format!("Wi-Fi driver initialization: {e}")))?;

    let mut ap_netif_config = NetifConfiguration::wifi_default_router();
    // EspWifi::new() already creates the default WIFI_AP_DEF and WIFI_STA_DEF
    // interfaces. Use a unique key for the replacement AP to avoid a duplicate.
    ap_netif_config.key = "RUSTOS_AP"
        .try_into()
        .map_err(|_| anyhow_free::Error::Static("invalid AP netif key"))?;
    ap_netif_config.ip_configuration = Some(IpConfiguration::Router(RouterConfiguration {
        subnet: Subnet {
            gateway: Ipv4Addr::new(192, 168, 4, 1),
            mask: Mask(24),
        },
        dhcp_enabled: true,
        dns: None,
        secondary_dns: None,
    }));
    let ap_netif = EspNetif::new_with_conf(&ap_netif_config)
        .map_err(|e| anyhow_free::Error::Owned(format!("AP netif initialization: {e}")))?;
    // Keep EspWifi's existing STA netif and replace only its default AP netif.
    let old_ap_netif = wifi
        .swap_netif_ap(ap_netif)
        .map_err(|e| anyhow_free::Error::Owned(format!("AP netif replacement: {e}")))?;
    drop(old_ap_netif);

    let ssid = crate::config::AP_SSID
        .try_into()
        .map_err(|_| anyhow_free::Error::Static("invalid AP SSID"))?;
    let password = crate::config::AP_PASSWORD
        .try_into()
        .map_err(|_| anyhow_free::Error::Static("invalid AP password"))?;
    wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
        ssid,
        password,
        channel: crate::config::AP_CHANNEL,
        auth_method: if crate::config::AP_PASSWORD.is_empty() {
            AuthMethod::None
        } else {
            AuthMethod::WPA2Personal
        },
        ssid_hidden: false,
        max_connections: crate::config::AP_MAX_CONNECTIONS,
        ..Default::default()
    }))
    .map_err(|e| anyhow_free::Error::Owned(format!("AP configuration: {e}")))?;

    let mut last_error = None;
    for attempt in 1..=3 {
        match wifi.start() {
            Ok(()) => {
                return Ok(RunningWifi {
                    _sysloop: sysloop,
                    _nvs: nvs,
                    _wifi: wifi,
                })
            }
            Err(e) => {
                let start_error = format!("AP start attempt {attempt}/3: {e}");
                if let Err(stop_error) = wifi.stop() {
                    return Err(anyhow_free::Error::Owned(format!(
                        "{start_error}; Wi-Fi cleanup after failed start: {stop_error}"
                    )));
                }
                last_error = Some(start_error);
                if attempt < 3 {
                    thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }
    Err(anyhow_free::Error::Owned(
        last_error.unwrap_or_else(|| "AP start failed".into()),
    ))
}

pub mod anyhow_free {
    #[derive(Debug)]
    pub enum Error {
        Static(&'static str),
        Owned(String),
    }
    impl core::fmt::Display for Error {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::Static(s) => f.write_str(s),
                Self::Owned(s) => f.write_str(s),
            }
        }
    }
    pub type Result<T> = core::result::Result<T, Error>;
}
