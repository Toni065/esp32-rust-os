use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

static MANAGEMENT_TOKEN: Mutex<Option<[u8; 16]>> = Mutex::new(None);
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
const SESSION_TTL: Duration = Duration::from_secs(30 * 60);

struct Session {
    token: [u8; 16],
    expires: Instant,
}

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
    authorize_with_session(host, origin, supplied, None, None)
}

pub fn authorize_with_session(
    host: Option<&str>,
    origin: Option<&str>,
    supplied: Option<&str>,
    session_header: Option<&str>,
    cookie_header: Option<&str>,
) -> bool {
    if !authorize_ap_host(host) {
        return false;
    }
    let origin_allowed =
        origin.is_none() || matches!(origin, Some("http://192.168.4.1" | "http://192.168.4.1:80"));
    if let Some(header) = session_header {
        if origin_allowed && authorize_session_value(header) {
            return true;
        }
    }
    if let Some(cookie) = cookie_header {
        if let Some(value) = cookie
            .split(';')
            .map(str::trim)
            .find_map(|item| item.strip_prefix("rustos_session="))
        {
            if origin_allowed && authorize_session_value(value) {
                return true;
            }
        }
    }
    // Bearer token: a custom header cannot be set cross-origin without CORS, so a
    // missing `Origin` (which is every same-origin GET/HEAD the browser sends) is
    // not evidence of a cross-site caller. Only a *present, foreign* origin is.
    if crate::config::AP_PASSWORD.is_empty() || !origin_allowed {
        return false;
    }
    let Some(supplied) = supplied else {
        return false;
    };
    authorize_legacy_token(supplied)
}

fn authorize_legacy_token(supplied: &str) -> bool {
    let Ok(stored) = MANAGEMENT_TOKEN.lock() else {
        return false;
    };
    let Some(token) = stored.as_ref() else {
        return false;
    };
    constant_time_hex_eq(token, supplied.as_bytes())
}

fn authorize_session_value(supplied: &str) -> bool {
    if supplied.len() != 32 {
        return false;
    }
    let Ok(stored) = SESSION.lock() else {
        return false;
    };
    let Some(session) = stored.as_ref() else {
        return false;
    };
    if Instant::now() >= session.expires {
        return false;
    }
    let expected = encode_hex(&session.token);
    expected
        .as_bytes()
        .iter()
        .zip(supplied.as_bytes())
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

pub fn pair(host: Option<&str>, origin: Option<&str>, pin: &str) -> Result<String, &'static str> {
    if !matches!(host, Some("192.168.4.1" | "192.168.4.1:80")) {
        return Err("pairing requires the local AP host");
    }
    if matches!(origin, Some(origin) if origin != "http://192.168.4.1" && origin != "http://192.168.4.1:80")
    {
        return Err("pairing requires the local AP origin");
    }
    if crate::config::AP_PASSWORD.is_empty() {
        return Err("pairing disabled: open AP is management-locked");
    }
    if pin.len() != crate::config::AP_PASSWORD.len()
        || pin
            .as_bytes()
            .iter()
            .zip(crate::config::AP_PASSWORD.as_bytes())
            .fold(0u8, |diff, (left, right)| diff | (left ^ right))
            != 0
    {
        return Err("invalid pairing PIN");
    }

    let mut token = [0u8; 16];
    unsafe {
        esp_idf_sys::esp_fill_random(token.as_mut_ptr().cast(), token.len());
    }
    let encoded = encode_hex(&token);
    let mut stored = SESSION.lock().map_err(|_| "session lock poisoned")?;
    *stored = Some(Session {
        token,
        expires: Instant::now() + SESSION_TTL,
    });
    Ok(encoded)
}

pub fn pair_cookie(session: &str) -> String {
    format!("rustos_session={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age=1800")
}

pub fn clear_session() -> Result<(), &'static str> {
    let mut stored = SESSION.lock().map_err(|_| "session lock poisoned")?;
    *stored = None;
    Ok(())
}

/// Public, non-secret status for pairing UX. Never includes the token or AP password.
pub fn status_json() -> String {
    let management_enabled = !crate::config::AP_PASSWORD.is_empty();
    let token_ready = MANAGEMENT_TOKEN
        .lock()
        .map(|stored| stored.is_some())
        .unwrap_or(false);
    let session_ready = SESSION
        .lock()
        .map(|stored| {
            stored
                .as_ref()
                .is_some_and(|session| Instant::now() < session.expires)
        })
        .unwrap_or(false);
    let mode = if crate::config::AP_PASSWORD.is_empty() {
        "open-ap-locked"
    } else {
        "pin-session"
    };
    format!(
        "{{\"access_mode\":\"{mode}\",\"management_enabled\":{management_enabled},\"pairing_required\":{management_enabled},\"session_ready\":{session_ready},\"token_ready\":{token_ready},\"token_delivery\":\"UART-fallback\"}}"
    )
}

fn authorize_ap_host(host: Option<&str>) -> bool {
    matches!(host, Some("192.168.4.1" | "192.168.4.1:80"))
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
