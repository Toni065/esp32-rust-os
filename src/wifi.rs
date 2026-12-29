use embedded_svc::ipv4::{Configuration as IpConfiguration, Mask, RouterConfiguration, Subnet};
use embedded_svc::wifi::{
    AccessPointConfiguration, AuthMethod, ClientConfiguration, Configuration,
};
use esp_idf_hal::peripherals::Peripherals;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    netif::{EspNetif, NetifConfiguration},
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use std::{net::Ipv4Addr, thread, time::Duration};

/// The driver comes up as `sta + softAP` once and stays there for the whole boot.
///
/// Every earlier version switched mode at runtime (`ap` -> `sta+softAP` -> `ap`)
/// around each scan and connect. Each switch stops the radio, which deauthenticates
/// the client whose HTTP request is still in flight: `wifi:mode : sta + softAP`,
/// then `station ... leave`, then `wifi:mode : softAP`, then
/// `httpd_sock_err: error in send : 104`. The dashboard disappeared, the hotspot
/// looked dead, and the scan reply never arrived. Keeping one mode for the whole
/// boot removes the cause instead of hiding it with retries.
pub struct RunningWifi {
    _sysloop: EspSystemEventLoop,
    _nvs: EspDefaultNvsPartition,
    _wifi: EspWifi<'static>,
    /// Set while a STA connection attempt is in flight. The attempt is started by
    /// one request and finished by later `/api/wifi/status` polls, because the
    /// reply to the request that starts it must leave the device before the radio
    /// can rescan channels.
    #[cfg(feature = "wifi-sta")]
    attempt: Option<Attempt>,
}

#[cfg(feature = "wifi-sta")]
struct Attempt {
    deadline: std::time::Instant,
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

#[cfg(feature = "wifi-sta")]
fn client_configuration(
    ssid: &str,
    password: &str,
) -> Result<ClientConfiguration, anyhow_free::Error> {
    Ok(ClientConfiguration {
        ssid: ssid
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid STA SSID"))?,
        password: password
            .try_into()
            .map_err(|_| anyhow_free::Error::Static("invalid STA password"))?,
        auth_method: if password.is_empty() {
            AuthMethod::None
        } else {
            AuthMethod::WPA2Personal
        },
        ..Default::default()
    })
}

impl RunningWifi {
    pub fn status_json(&self) -> String {
        let connected = self._wifi.driver().is_sta_connected().unwrap_or(false);
        let (mode, sta_ssid) = match self._wifi.get_configuration() {
            Ok(Configuration::Mixed(client, _)) if !client.ssid.is_empty() => {
                ("APSTA", String::from(client.ssid.as_str()))
            }
            Ok(Configuration::Mixed(_, _)) => ("APSTA", String::new()),
            Ok(Configuration::AccessPoint(_)) => ("AP", String::new()),
            Ok(Configuration::Client(_)) => ("STA", String::new()),
            Ok(Configuration::None) => ("none", String::new()),
            Err(_) => ("unknown", String::new()),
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
        #[cfg(feature = "wifi-sta")]
        let connecting = self.attempt.is_some();
        #[cfg(not(feature = "wifi-sta"))]
        let connecting = false;
        format!(
            "{{\"mode\":\"{mode}\",\"ap_ssid\":\"{}\",\"ap_ip\":\"{}\",\"ap_open\":{},\"sta_connected\":{},\"sta_ip\":\"{sta_ip}\",\"sta_ssid\":\"{}\",\"client_configured\":{},\"connecting\":{connecting},\"rssi_dbm\":{rssi},\"password_redacted\":true}}",
            crate::config::AP_SSID,
            crate::config::AP_IPV4,
            crate::config::ap_is_open(),
            connected,
            crate::protocol::escape_json(&sta_ssid),
            !sta_ssid.is_empty(),
        )
    }

    /// Scans on the live APSTA driver. No mode switch, no `stop()`: see the
    /// `RunningWifi` comment for what that used to do to the operator's session.
    #[cfg(feature = "wifi-sta")]
    pub fn scan_json(&mut self) -> Result<String, anyhow_free::Error> {
        match self._wifi.get_configuration() {
            Ok(Configuration::Mixed(_, _)) => {}
            Ok(_) => {
                return Err(anyhow_free::Error::Static(
                    "Wi-Fi driver is not in APSTA mode; restart the device",
                ))
            }
            Err(e) => return Err(anyhow_free::Error::Owned(format!("read Wi-Fi mode: {e}"))),
        }
        let (aps, count) = self
            ._wifi
            .scan_n::<16>()
            .map_err(|e| anyhow_free::Error::Owned(format!("Wi-Fi scan: {e}")))?;
        let mut networks = Vec::with_capacity(count);
        for ap in aps.iter().take(count) {
            networks.push(format!(
                "{{\"ssid\":\"{}\",\"channel\":{},\"signal_strength\":{},\"auth_method\":\"{}\",\"secure\":{}}}",
                crate::protocol::escape_json(ap.ssid.as_str()),
                ap.channel,
                ap.signal_strength,
                crate::protocol::escape_json(&format!("{:?}", ap.auth_method)),
                !matches!(ap.auth_method, None | Some(AuthMethod::None)),
            ));
        }
        crate::events::record("wifi", &format!("scan found {count} networks"));
        Ok(format!(
            "{{\"count\":{},\"networks\":[{}]}}",
            networks.len(),
            networks.join(",")
        ))
    }

    /// Starts a STA connection and returns immediately.
    ///
    /// The result is observed by later `/api/wifi/status` polls (`tick()`), not by
    /// this call: on a single radio the softAP has to follow the STA channel, so a
    /// successful connect can drop the very client that asked for it for a second
    /// or two. Answering first and reporting afterwards keeps the reply alive and
    /// keeps the hotspot serving instead of holding the Wi-Fi lock for 30 s.
    #[cfg(feature = "wifi-sta")]
    pub fn connect_begin(
        &mut self,
        ssid: &str,
        password: &str,
        persist: bool,
    ) -> Result<String, anyhow_free::Error> {
        crate::protocol::validate_credentials(ssid, password)
            .map_err(anyhow_free::Error::Static)?;
        // Saved before the attempt so the profile survives a reboot even if the
        // link drops mid-handshake; a bad profile is removable from the dashboard.
        let saved = if persist {
            match self.save_credentials(ssid, password) {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("Could not save Wi-Fi credentials: {error}");
                    false
                }
            }
        } else {
            false
        };
        self.apply_client(client_configuration(ssid, password)?)?;
        if !self
            ._wifi
            .is_started()
            .map_err(|e| anyhow_free::Error::Owned(format!("check Wi-Fi state: {e}")))?
        {
            self._wifi
                .start()
                .map_err(|e| anyhow_free::Error::Owned(format!("Wi-Fi start: {e}")))?;
        }
        if let Err(error) = self._wifi.connect() {
            return Err(self.revert_after(format!("STA connect start: {error}")));
        }
        self.attempt = Some(Attempt {
            deadline: std::time::Instant::now() + Duration::from_secs(45),
        });
        crate::events::record("wifi", &format!("connecting to {ssid}"));
        Ok(format!(
            "{{\"status\":\"connecting\",\"mode\":\"apsta\",\"ssid\":\"{}\",\"ssid_saved\":{saved}}}",
            crate::protocol::escape_json(ssid),
        ))
    }

    /// Finishes or abandons a pending connection attempt. Called from the status
    /// route, so an attempt ends even when the operator closes the tab.
    #[cfg(feature = "wifi-sta")]
    pub fn tick(&mut self) {
        let Some(deadline) = self.attempt.as_ref().map(|attempt| attempt.deadline) else {
            return;
        };
        let connected = self._wifi.driver().is_sta_connected().unwrap_or(false);
        let has_ip = self
            ._wifi
            .sta_netif()
            .get_ip_info()
            .map(|info| !info.ip.is_unspecified())
            .unwrap_or(false);
        if connected && has_ip {
            self.attempt = None;
            crate::events::record("wifi", "STA connected");
            return;
        }
        if std::time::Instant::now() < deadline {
            return;
        }
        self.attempt = None;
        crate::events::record("wifi", "connect timed out; STA half reset, hotspot kept");
        if let Err(error) = self.revert_client() {
            log::warn!("Could not reset the STA half after a timeout: {error}");
        }
    }

    /// Applies a STA half and keeps the AP half untouched.
    #[cfg(feature = "wifi-sta")]
    fn apply_client(&mut self, client: ClientConfiguration) -> Result<(), anyhow_free::Error> {
        self._wifi
            .set_configuration(&Configuration::Mixed(client, ap_configuration()?))
            .map_err(|e| anyhow_free::Error::Owned(format!("Wi-Fi APSTA configuration: {e}")))?;
        crate::sys_stats::set_wifi_mode(crate::sys_stats::WifiMode::ApSta);
        Ok(())
    }

    /// Drops the STA half while the AP keeps serving the dashboard.
    #[cfg(feature = "wifi-sta")]
    fn revert_client(&mut self) -> Result<(), anyhow_free::Error> {
        let _ = self._wifi.disconnect();
        self.apply_client(ClientConfiguration::default())
    }

    #[cfg(feature = "wifi-sta")]
    fn revert_after(&mut self, reason: String) -> anyhow_free::Error {
        match self.revert_client() {
            Ok(()) => anyhow_free::Error::Owned(format!("{reason}; hotspot stays up")),
            Err(restore) => anyhow_free::Error::Owned(format!(
                "{reason}; hotspot still up but STA reset failed: {restore}"
            )),
        }
    }

    /// Stops trying the current network without forgetting it.
    #[cfg(feature = "wifi-sta")]
    pub fn disconnect_client(&mut self) -> Result<String, anyhow_free::Error> {
        self.revert_client()?;
        crate::events::record("wifi", "STA disconnected by operator");
        Ok("{\"status\":\"disconnected\",\"mode\":\"apsta\"}".to_owned())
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
        crate::events::record("wifi", "saved credentials cleared");
        self.revert_client()
    }

    /// Boot-time reconnect. Non-blocking like a dashboard request, so a saved
    /// network that no longer answers cannot delay the HTTP server's start.
    #[cfg(feature = "wifi-sta")]
    fn reconnect_saved(&mut self) {
        match self.saved_credentials() {
            Ok(Some((ssid, password))) => {
                crate::events::record("wifi", &format!("reconnecting saved network {ssid}"));
                if let Err(error) = self.connect_begin(&ssid, &password, false) {
                    log::warn!("Saved Wi-Fi did not connect; hotspot keeps serving: {error}");
                }
            }
            Ok(None) => crate::events::record("wifi", "no saved STA network"),
            Err(error) => log::warn!("Saved Wi-Fi credentials are unavailable: {error}"),
        }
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

    // Configure APSTA before the first start: the mode is then fixed for this boot.
    wifi.set_configuration(&Configuration::Mixed(
        ClientConfiguration::default(),
        ap_configuration()?,
    ))
    .map_err(|e| anyhow_free::Error::Owned(format!("APSTA configuration: {e}")))?;

    let mut last_error = None;
    for attempt in 1..=3 {
        match wifi.start() {
            Ok(()) => {
                let mut running = RunningWifi {
                    _sysloop: sysloop,
                    _nvs: nvs,
                    _wifi: wifi,
                    #[cfg(feature = "wifi-sta")]
                    attempt: None,
                };
                crate::sys_stats::set_wifi_mode(crate::sys_stats::WifiMode::ApSta);
                crate::events::record(
                    "wifi",
                    &format!(
                        "APSTA up: AP {} at {}",
                        crate::config::AP_SSID,
                        crate::config::AP_IPV4
                    ),
                );
                #[cfg(feature = "wifi-sta")]
                running.reconnect_saved();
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
