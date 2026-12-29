//! Build-time configuration for the local setup AP and the dashboard login.
//!
//! Two independent locks exist and they are deliberately different things:
//! the AP PSK (radio link, optional) and the dashboard login (management). The
//! login defaults below are public knowledge in this repository, so they are a
//! convenience lock for a bench device, not a secret. Rebuild with
//! `RUSTOS_OWNER` / `RUSTOS_PASSWORD` for anything that matters.

pub const AP_SSID: &str = "ESP32-RustOS";
pub const AP_PASSWORD: &str = match option_env!("RUSTOS_AP_PASSWORD") {
    Some(password) => password,
    None => "",
};
pub const AP_CHANNEL: u8 = 1;
pub const AP_MAX_CONNECTIONS: u16 = 4;
pub const HTTP_PORT: u16 = 80;
pub const AP_IPV4: &str = "192.168.4.1";

/// Dashboard login. Defaults are the values requested for this device; the
/// firmware warns at boot when they are still the public ones.
pub const OWNER: &str = match option_env!("RUSTOS_OWNER") {
    Some(owner) => owner,
    None => "Hertod",
};
pub const PASSWORD: &str = match option_env!("RUSTOS_PASSWORD") {
    Some(password) => password,
    None => "Tekos065",
};

#[cfg(feature = "wifi-sta")]
pub const WIFI_NVS_NAMESPACE: &str = "rustos";
#[cfg(feature = "wifi-sta")]
pub const WIFI_NVS_CREDENTIALS: &str = "sta_creds";

/// True when the firmware was built without private credentials.
pub fn uses_default_credentials() -> bool {
    option_env!("RUSTOS_PASSWORD").is_none() || option_env!("RUSTOS_OWNER").is_none()
}

/// True when the radio link itself is unencrypted (open AP).
pub fn ap_is_open() -> bool {
    AP_PASSWORD.is_empty()
}

/// Compiled feature set as a JSON array. The dashboard hides routes that are not
/// part of this build instead of offering buttons that can only answer 404.
/// `cfg!` keeps this free of serde_json, which is an optional dependency.
pub fn features_json() -> String {
    let mut out = String::from("[");
    let mut written = 0usize;
    for (enabled, name) in [
        (cfg!(feature = "wifi-sta"), "wifi-sta"),
        (cfg!(feature = "terminal"), "terminal"),
        (cfg!(feature = "device-probe"), "device-probe"),
        (cfg!(feature = "ble"), "ble"),
    ] {
        if !enabled {
            continue;
        }
        if written > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(name);
        out.push('"');
        written += 1;
    }
    out.push(']');
    out
}

/// Configuration sanity check. An empty AP password intentionally creates an
/// open setup AP; management is protected by the dashboard login instead.
pub fn validate() -> Result<(), &'static str> {
    if AP_SSID.is_empty() || AP_SSID.len() > 32 {
        return Err("AP SSID must contain 1 to 32 bytes");
    }
    if !AP_PASSWORD.is_empty() && !(8..=63).contains(&AP_PASSWORD.len()) {
        return Err("AP password must be empty or contain 8 to 63 bytes");
    }
    if !(1..=13).contains(&AP_CHANNEL) {
        return Err("AP channel must be between 1 and 13");
    }
    if OWNER.is_empty() || OWNER.len() > 32 {
        return Err("dashboard owner must contain 1 to 32 bytes");
    }
    if PASSWORD.len() < 8 || PASSWORD.len() > 63 {
        return Err("dashboard password must contain 8 to 63 bytes");
    }
    Ok(())
}
