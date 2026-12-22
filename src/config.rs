//! Default, local-only access point settings for the MVP.

pub const AP_SSID: &str = "ESP32-RustOS";
pub const AP_PASSWORD: &str = "";
pub const AP_CHANNEL: u8 = 1;
pub const AP_MAX_CONNECTIONS: u16 = 4;
pub const HTTP_PORT: u16 = 80;
pub const AP_IPV4: &str = "192.168.4.1";

/// Configuration sanity check. An empty password intentionally creates an open setup AP.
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
    Ok(())
}
