use std::sync::Mutex;

static MANAGEMENT_TOKEN: Mutex<Option<[u8; 16]>> = Mutex::new(None);

pub fn initialize() -> Result<Option<String>, &'static str> {
    if crate::config::AP_PASSWORD.is_empty() {
        return Ok(None);
    }

    let mut token = [0u8; 16];
    unsafe {
        esp_idf_sys::esp_fill_random(token.as_mut_ptr().cast(), token.len());
    }
    let encoded = encode_hex(&token);
    let mut stored = MANAGEMENT_TOKEN
        .lock()
        .map_err(|_| "management token lock poisoned")?;
    *stored = Some(token);
    Ok(Some(encoded))
}

pub fn authorize(host: Option<&str>, origin: Option<&str>, supplied: Option<&str>) -> bool {
    if !authorize_ap_origin(host, origin) {
        return false;
    }
    let Some(supplied) = supplied else {
        return false;
    };
    let Ok(stored) = MANAGEMENT_TOKEN.lock() else {
        return false;
    };
    let Some(token) = stored.as_ref() else {
        return false;
    };
    constant_time_hex_eq(token, supplied.as_bytes())
}

/// Public, non-secret status for pairing UX. Never includes the token or AP password.
pub fn status_json() -> String {
    let (access_mode, management_enabled) = if crate::config::AP_PASSWORD.is_empty() {
        ("open-ap-locked", false)
    } else {
        ("token-required", true)
    };
    let token_ready = MANAGEMENT_TOKEN
        .lock()
        .map(|stored| stored.is_some())
        .unwrap_or(false);
    format!(
        "{{\"access_mode\":\"{access_mode}\",\"management_enabled\":{management_enabled},\"token_ready\":{token_ready},\"token_delivery\":\"UART-only\"}}"
    )
}

pub fn authorize_ap_origin(host: Option<&str>, origin: Option<&str>) -> bool {
    !crate::config::AP_PASSWORD.is_empty()
        && matches!(host, Some("192.168.4.1" | "192.168.4.1:80"))
        && matches!(origin, Some("http://192.168.4.1" | "http://192.168.4.1:80"))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn constant_time_hex_eq(token: &[u8; 16], supplied: &[u8]) -> bool {
    if supplied.len() != 32 {
        return false;
    }
    let expected = encode_hex(token);
    expected
        .as_bytes()
        .iter()
        .zip(supplied)
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

#[cfg(test)]
mod tests {
    use super::{constant_time_hex_eq, encode_hex};

    #[test]
    fn token_encoding_is_lowercase_hex() {
        assert_eq!(encode_hex(&[0x01, 0xab, 0xff]), "01abff");
    }

    #[test]
    fn token_comparison_rejects_bad_values() {
        let token = [0x5a; 16];
        assert!(constant_time_hex_eq(&token, encode_hex(&token).as_bytes()));
        assert!(!constant_time_hex_eq(&token, b"wrong"));
        assert!(!constant_time_hex_eq(
            &token,
            b"00000000000000000000000000000000"
        ));
    }
}
