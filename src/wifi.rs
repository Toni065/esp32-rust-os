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

fn ap_configuration() -> Result<AccessPointConfiguration, anyhow_free::Error> {
    Ok(AccessPointConfiguration {
        ssid: crate::config::AP_SSID
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid AP SSID"))?,
        password: crate::config::AP_PASSWORD
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid AP password"))?,
        channel: crate::config::AP_CHANNEL,
        auth_method: if crate::config::AP_PASSWORD.is_empty() {
            AuthMethod::None
        } else {
            AuthMethod::WPA2Personal
        },
        ssid_hidden: false,
        max_connections: crate::config::AP_MAX_CONNECTIONS,
        ..Default::default()
    })
}

impl RunningWifi {
    pub fn status_json(&self) -> String {
        let connected = self._wifi.driver().is_sta_connected().unwrap_or(false);
        let mode = match self._wifi.get_configuration() {
            Ok(Configuration::AccessPoint(_)) => "AP",
            Ok(Configuration::Client(_)) => "STA",
            Ok(Configuration::Mixed(_, _)) => "APSTA",
            _ => "unknown",
        };
        let sta_ip = if connected {
            self._wifi
                .sta_netif()
                .get_ip_info()
                .map(|value| value.ip.to_string())
                .unwrap_or_else(|_| "0.0.0.0".to_owned())
        } else {
            "0.0.0.0".to_owned()
        };
        let rssi = if connected {
            self._wifi.get_rssi().unwrap_or(0)
        } else {
            0
        };
        format!(
            "{{\"mode\":\"{mode}\",\"ap_ssid\":\"{}\",\"ap_ip\":\"{}\",\"sta_connected\":{},\"sta_ip\":\"{}\",\"rssi_dbm\":{},\"password_redacted\":true}}",
            crate::config::AP_SSID,
            crate::config::AP_IPV4,
            connected,
            sta_ip,
            rssi,
        )
    }

    #[cfg(feature = "wifi-sta")]
    pub fn scan_json(&mut self) -> Result<String, anyhow_free::Error> {
        let previous = self
            ._wifi
            .get_configuration()
            .map_err(|e| anyhow_free::Error::Owned(format!("read Wi-Fi mode: {e}")))?;
        self._wifi
            .set_configuration(&Configuration::Mixed(
                embedded_svc::wifi::ClientConfiguration::default(),
                ap_configuration()?,
            ))
            .map_err(|e| anyhow_free::Error::Owned(format!("enable APSTA for scan: {e}")))?;
        let scan = self._wifi.scan_n::<16>();
        let restore = self._wifi.set_configuration(&previous);
        let (aps, count) = match (scan, restore) {
            (Ok(result), Ok(())) => result,
            (Err(scan_error), Ok(())) => {
                return Err(anyhow_free::Error::Owned(format!(
                    "Wi-Fi scan: {scan_error}"
                )))
            }
            (Ok(_), Err(restore_error)) => {
                return Err(anyhow_free::Error::Owned(format!(
                    "restore Wi-Fi mode after scan: {restore_error}"
                )))
            }
            (Err(scan_error), Err(restore_error)) => {
                return Err(anyhow_free::Error::Owned(format!(
                    "Wi-Fi scan failed: {scan_error}; restore mode failed: {restore_error}"
                )))
            }
        };
        let mut networks = Vec::with_capacity(count);
        for ap in aps.iter().take(count) {
            networks.push(serde_json::json!({
                "ssid": ap.ssid.as_str(),
                "channel": ap.channel,
                "signal_strength": ap.signal_strength,
                "auth_method": format!("{:?}", ap.auth_method),
            }));
        }
        Ok(serde_json::json!({"count": networks.len(), "networks": networks}).to_string())
    }

    #[cfg(feature = "wifi-sta")]
    pub fn connect_client(
        &mut self,
        ssid: &str,
        password: &str,
        mode: &str,
        timeout_ms: u32,
        persist: bool,
    ) -> Result<String, anyhow_free::Error> {
        crate::protocol::validate_credentials(ssid, password)
            .map_err(anyhow_free::Error::Static)?;
        if !(1..=30_000).contains(&timeout_ms) {
            return Err(anyhow_free::Error::Static("timeout_ms must be 1 to 30000"));
        }
        if mode != "apsta" {
            return Err(anyhow_free::Error::Static(
                "only apsta mode is supported by remote management",
            ));
        }
        let client_ssid: heapless::String<32> = ssid
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid STA SSID"))?;
        let client_password: heapless::String<64> = password
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid STA password"))?;
        let client_conf = embedded_svc::wifi::ClientConfiguration {
            ssid: client_ssid,
            password: client_password,
            auth_method: if password.is_empty() {
                AuthMethod::None
            } else {
                AuthMethod::WPA2Personal
            },
            ..Default::default()
        };
        let configuration = Configuration::Mixed(client_conf, ap_configuration()?);
        // Reconfigure in place first: the response to this request is travelling
        // over the AP this call is changing, so a stop/start cycle drops it and
        // the caller sees a network error on success. Only fall back to the
        // destructive sequence if the driver refuses the mode change while
        // started.
        // shortcut: in-place APSTA, upgrade to a worker thread + polled status if
        // the driver is later found to reject in-place mode changes on hardware.
        let config_error = if self._wifi.set_configuration(&configuration).is_ok() {
            None
        } else {
            match self._wifi.stop() {
                Ok(()) => self._wifi.set_configuration(&configuration).err(),
                Err(stop_error) => {
                    let fallback = self.restore_ap();
                    return Err(anyhow_free::Error::Owned(format!(
                        "Wi-Fi stop: {stop_error}; AP fallback: {}",
                        fallback.map_or_else(|e| e.to_string(), |_| "restored".to_owned())
                    )));
                }
            }
        };
        if let Some(error) = config_error {
            let fallback = self.restore_ap();
            return Err(anyhow_free::Error::Owned(format!(
                "Wi-Fi configuration: {error}; AP fallback: {}",
                fallback.map_or_else(|e| e.to_string(), |_| "restored".to_owned())
            )));
        }
        if !self
            ._wifi
            .is_started()
            .map_err(|e| anyhow_free::Error::Owned(format!("check Wi-Fi state: {e}")))?
        {
            if let Err(error) = self._wifi.start() {
                let fallback = self.restore_ap();
                return Err(anyhow_free::Error::Owned(format!(
                    "Wi-Fi start: {error}; AP fallback: {}",
                    fallback.map_or_else(|e| e.to_string(), |_| "restored".to_owned())
                )));
            }
        }
        if let Err(error) = self._wifi.connect() {
            let fallback = self.restore_ap();
            return Err(anyhow_free::Error::Owned(format!(
                "STA connect start: {error}; AP fallback: {}",
                fallback.map_or_else(|e| e.to_string(), |_| "restored".to_owned())
            )));
        }

        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64);
        while std::time::Instant::now() < deadline {
            let connected = self._wifi.driver().is_sta_connected().unwrap_or(false);
            let has_ip = self
                ._wifi
                .sta_netif()
                .get_ip_info()
                .map(|info| !info.ip.is_unspecified())
                .unwrap_or(false);
            if connected && has_ip {
                if persist {
                    self.save_credentials(ssid, password)?;
                }
                crate::sys_stats::set_wifi_mode(crate::sys_stats::WifiMode::ApSta);
                return Ok(serde_json::json!({
                    "status":"connected","mode":"apsta","ssid_saved":persist
                })
                .to_string());
            }
            thread::sleep(Duration::from_millis(250));
        }
        let fallback = self.restore_ap();
        Err(anyhow_free::Error::Owned(format!(
            "STA connection timed out; AP fallback: {}",
            fallback.map_or_else(|e| e.to_string(), |_| "restored".to_owned())
        )))
    }

    #[cfg(feature = "wifi-sta")]
    fn save_credentials(&self, ssid: &str, password: &str) -> Result<(), anyhow_free::Error> {
        let mut nvs = esp_idf_svc::nvs::EspNvs::new(
            self._nvs.clone(),
            crate::config::WIFI_NVS_NAMESPACE,
            true,
        )
        .map_err(|e| anyhow_free::Error::Owned(format!("open credential NVS: {e}")))?;
        let mut blob = crate::protocol::encode_credentials(ssid, password)
            .map_err(anyhow_free::Error::Static)?;
        let result = nvs.set_blob(crate::config::WIFI_NVS_CREDENTIALS, &blob);
        crate::security::wipe_secret(&mut blob);
        result.map_err(|e| anyhow_free::Error::Owned(format!("save Wi-Fi credentials: {e}")))
    }

    #[cfg(feature = "wifi-sta")]
    fn saved_credentials(&self) -> Result<Option<(String, String)>, anyhow_free::Error> {
        let nvs = esp_idf_svc::nvs::EspNvs::new(
            self._nvs.clone(),
            crate::config::WIFI_NVS_NAMESPACE,
            false,
        )
        .map_err(|e| anyhow_free::Error::Owned(format!("open credential NVS: {e}")))?;
        let mut buffer = [0u8; crate::protocol::MAX_CREDENTIAL_BLOB];
        let stored = nvs
            .get_blob(crate::config::WIFI_NVS_CREDENTIALS, &mut buffer)
            .map_err(|e| anyhow_free::Error::Owned(format!("read Wi-Fi credentials: {e}")));
        let decoded = match stored {
            Ok(Some(blob)) => crate::protocol::decode_credentials(blob)
                .map_err(anyhow_free::Error::Static)
                .map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        crate::security::wipe_secret(&mut buffer);
        decoded
    }

    #[cfg(feature = "wifi-sta")]
    pub fn clear_saved_credentials(&mut self) -> Result<(), anyhow_free::Error> {
        let mut nvs = esp_idf_svc::nvs::EspNvs::new(
            self._nvs.clone(),
            crate::config::WIFI_NVS_NAMESPACE,
            true,
        )
        .map_err(|e| anyhow_free::Error::Owned(format!("open credential NVS: {e}")))?;
        nvs.remove(crate::config::WIFI_NVS_CREDENTIALS)
            .map_err(|e| anyhow_free::Error::Owned(format!("clear Wi-Fi credentials: {e}")))?;
        drop(nvs);
        self.restore_ap()
    }

    #[cfg(feature = "wifi-sta")]
    fn restore_ap(&mut self) -> Result<(), anyhow_free::Error> {
        let _ = self._wifi.disconnect();
        crate::sys_stats::set_wifi_mode(crate::sys_stats::WifiMode::Ap);
        self._wifi
            .set_configuration(&Configuration::AccessPoint(ap_configuration()?))
            .map_err(|e| anyhow_free::Error::Owned(format!("restore AP configuration: {e}")))?;
        if !self
            ._wifi
            .is_started()
            .map_err(|e| anyhow_free::Error::Owned(format!("check Wi-Fi state: {e}")))?
        {
            self._wifi
                .start()
                .map_err(|e| anyhow_free::Error::Owned(format!("restore AP start: {e}")))?;
        }
        Ok(())
    }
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

    wifi.set_configuration(&Configuration::AccessPoint(ap_configuration()?))
        .map_err(|e| anyhow_free::Error::Owned(format!("AP configuration: {e}")))?;

    let mut last_error = None;
    for attempt in 1..=3 {
        match wifi.start() {
            Ok(()) => {
                let mut running = RunningWifi {
                    _sysloop: sysloop,
                    _nvs: nvs,
                    _wifi: wifi,
                };
                crate::sys_stats::set_wifi_mode(crate::sys_stats::WifiMode::Ap);
                #[cfg(feature = "wifi-sta")]
                match running.saved_credentials() {
                    Ok(Some((ssid, password))) => {
                        if let Err(error) =
                            running.connect_client(&ssid, &password, "apsta", 6000, false)
                        {
                            log::warn!("Saved Wi-Fi credentials did not connect; AP remains active: {error}");
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!(
                            "Saved Wi-Fi credentials are unavailable; AP remains active: {error}"
                        );
                    }
                }
                return Ok(running);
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
