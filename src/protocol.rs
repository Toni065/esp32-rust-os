//! Pure protocol helpers: limits, hex/session encoding, credential blob, cookies.
//!
//! This module stays free of ESP-IDF symbols *and* of `crate::` references on
//! purpose: CI compiles it standalone (`rustc --test src/protocol.rs`), which is
//! how the firmware gets host-run unit tests without an ESP32 or QEMU.
//!
//! shortcut: host tests run through standalone `rustc --test`; upgrade to a
//! `rustos-core` workspace crate once the ESP-IDF toolchain can regenerate
//! `Cargo.lock` (the CI build uses `--locked`).

pub const MAX_JSON_BODY: usize = 256;
pub const MAX_LOGIN_BODY: usize = 160;
pub const MAX_TERM_BODY: usize = 128;
pub const MAX_SSID: usize = 32;
pub const MAX_PASSWORD: usize = 63;
/// Two length prefixes plus the longest accepted SSID and password.
pub const MAX_CREDENTIAL_BLOB: usize = 2 + MAX_SSID + MAX_PASSWORD;
pub const SESSION_TOKEN_HEX: usize = 32;
pub const REBOOT_CONFIRM: &[u8] = b"REBOOT";
pub const CLEAR_CONFIRM: &[u8] = b"CLEAR";

/// Lowercase hex encoding of a 16-byte token.
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Length-checked comparison whose running time does not depend on the values.
pub fn constant_time_eq(expected: &[u8], supplied: &[u8]) -> bool {
    if expected.len() != supplied.len() {
        return false;
    }
    expected
        .iter()
        .zip(supplied)
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

/// Escaped body of a JSON string (no surrounding quotes).
pub fn escape_json(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// A 32-character lowercase-hex session token.
pub fn is_session_token(value: &str) -> bool {
    value.len() == SESSION_TOKEN_HEX
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Value of `name` in a `Cookie` header, if present.
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').map(str::trim).find_map(|item| {
        item.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
    })
}

/// Shared credential limits for the AP-STA profile. Empty means an open network.
pub fn validate_credentials(ssid: &str, password: &str) -> Result<(), &'static str> {
    if ssid.is_empty() || ssid.len() > MAX_SSID {
        return Err("SSID must contain 1 to 32 bytes");
    }
    if password.len() > MAX_PASSWORD {
        return Err("password must be at most 63 bytes");
    }
    if !password.is_empty() && password.len() < 8 {
        return Err("WPA password must be empty or 8 to 63 bytes");
    }
    Ok(())
}

/// NVS blob layout: `ssid_len`, `password_len`, ssid, password.
pub fn encode_credentials(ssid: &str, password: &str) -> Result<Vec<u8>, &'static str> {
    validate_credentials(ssid, password)?;
    let mut blob = Vec::with_capacity(2 + ssid.len() + password.len());
    blob.push(ssid.len() as u8);
    blob.push(password.len() as u8);
    blob.extend_from_slice(ssid.as_bytes());
    blob.extend_from_slice(password.as_bytes());
    Ok(blob)
}

pub fn decode_credentials(blob: &[u8]) -> Result<(String, String), &'static str> {
    if blob.len() < 2 {
        return Err("stored Wi-Fi credentials are malformed");
    }
    let ssid_len = blob[0] as usize;
    let password_len = blob[1] as usize;
    if ssid_len == 0
        || ssid_len > MAX_SSID
        || password_len > MAX_PASSWORD
        || blob.len() != 2 + ssid_len + password_len
    {
        return Err("stored Wi-Fi credentials are malformed");
    }
    let ssid = core::str::from_utf8(&blob[2..2 + ssid_len])
        .map_err(|_| "stored Wi-Fi SSID is not UTF-8")?;
    let password = core::str::from_utf8(&blob[2 + ssid_len..])
        .map_err(|_| "stored Wi-Fi password is not UTF-8")?;
    Ok((ssid.to_owned(), password.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_encoding_is_lowercase_hex() {
        assert_eq!(encode_hex(&[0x01, 0xab, 0xff]), "01abff");
    }

    #[test]
    fn token_comparison_rejects_bad_values() {
        let token = [0x5a; 16];
        assert!(constant_time_eq(
            encode_hex(&token).as_bytes(),
            encode_hex(&token).as_bytes()
        ));
        assert!(!constant_time_eq(encode_hex(&token).as_bytes(), b"wrong"));
        assert!(!constant_time_eq(
            encode_hex(&token).as_bytes(),
            b"00000000000000000000000000000000"
        ));
    }

    #[test]
    fn session_tokens_must_be_32_lowercase_hex() {
        assert!(is_session_token("0123456789abcdef0123456789abcdef"));
        assert!(!is_session_token("0123456789ABCDEF0123456789abcdef"));
        assert!(!is_session_token("0123456789abcdef"));
        assert!(!is_session_token("0123456789abcdef0123456789abcdeg"));
    }

    #[test]
    fn json_escaping_handles_quotes_and_controls() {
        assert_eq!(escape_json("plain"), "plain");
        assert_eq!(escape_json("a\"b"), "a\\\"b");
        assert_eq!(escape_json("a\\b"), "a\\\\b");
        assert_eq!(escape_json("line\nbreak"), "line\\nbreak");
        assert_eq!(escape_json("tab\there"), "tab\\there");
        assert_eq!(escape_json("bell\u{7}"), "bell ");
    }

    #[test]
    fn cookie_lookup_ignores_neighbouring_values() {
        let header = "theme=dark; rustos_session=abc123; other=1";
        assert_eq!(cookie_value(header, "rustos_session"), Some("abc123"));
        assert_eq!(cookie_value("rustos_sessionish=x", "rustos_session"), None);
        assert_eq!(cookie_value("theme=dark", "rustos_session"), None);
    }

    #[test]
    fn credentials_round_trip_within_limits() {
        let blob = encode_credentials("NOPAN", "correct horse").expect("valid credentials");
        assert_eq!(blob.len(), 2 + 5 + 13);
        let (ssid, password) = decode_credentials(&blob).expect("decodes");
        assert_eq!(ssid, "NOPAN");
        assert_eq!(password, "correct horse");
    }

    #[test]
    fn credentials_reject_out_of_limit_values() {
        assert!(encode_credentials("", "12345678").is_err());
        assert!(encode_credentials(&"a".repeat(MAX_SSID + 1), "12345678").is_err());
        assert!(encode_credentials("NOPAN", "short").is_err());
        assert!(encode_credentials("NOPAN", &"a".repeat(MAX_PASSWORD + 1)).is_err());
        assert!(encode_credentials("NOPAN", "").is_ok());
    }

    #[test]
    fn credential_blob_rejects_malformed_input() {
        assert!(decode_credentials(&[]).is_err());
        assert!(decode_credentials(&[5, 8]).is_err());
        assert!(decode_credentials(&[0, 0]).is_err());
        assert!(decode_credentials(&[9, 8, b'a', b'b']).is_err());
        // Declared password length larger than the remaining bytes.
        let mut blob = encode_credentials("NOPAN", "12345678").expect("valid");
        blob[1] = MAX_PASSWORD as u8;
        assert!(decode_credentials(&blob).is_err());
    }

    #[test]
    fn credential_blob_never_exceeds_the_nvs_buffer() {
        let blob = encode_credentials(&"s".repeat(MAX_SSID), &"p".repeat(MAX_PASSWORD))
            .expect("max-size credentials");
        assert_eq!(blob.len(), MAX_CREDENTIAL_BLOB);
    }
}
