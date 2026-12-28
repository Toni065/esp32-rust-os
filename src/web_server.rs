use core::sync::atomic::{AtomicU32, Ordering};
use esp_idf_svc::{
    http::{
        server::{Configuration, EspHttpServer},
        Method,
    },
    io::{Read, Write},
};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use crate::protocol::{CLEAR_CONFIRM, MAX_JSON_BODY, MAX_PIN_BODY, MAX_TERM_BODY, REBOOT_CONFIRM};

pub type RunningServer = EspHttpServer<'static>;
const MUTATION_COOLDOWN_MS: u32 = 500;

// One cooldown slot per mutating endpoint. A single process-wide slot meant a
// failed pairing, or one client scanning every 500 ms, starved every other
// client's reboot. 32-bit atomics only: Xtensa has no 64-bit atomics here.
static PAIR_COOLDOWN: AtomicU32 = AtomicU32::new(0);
static REBOOT_COOLDOWN: AtomicU32 = AtomicU32::new(0);
static WIFI_COOLDOWN: AtomicU32 = AtomicU32::new(0);
static TERM_COOLDOWN: AtomicU32 = AtomicU32::new(0);

fn cooldown_ok(slot: &AtomicU32) -> bool {
    let now = crate::sys_stats::monotonic_millis();
    let previous = slot.swap(now, Ordering::AcqRel);
    // 0 means "never used", so the first call after boot is always allowed.
    previous == 0 || now.wrapping_sub(previous) >= MUTATION_COOLDOWN_MS
}

fn error_json(message: &str) -> String {
    let mut escaped = String::with_capacity(message.len() + 8);
    for ch in message.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    format!("{{\"error\":\"{escaped}\"}}")
}

/// Bounded body read shared by every POST route.
///
/// `Content-Length` is rejected *before* any byte is consumed, so an oversized
/// body can never leave a keep-alive connection desynchronised. `buf` must be one
/// byte longer than `max`, otherwise "exactly at the limit" and "more than the
/// limit" are indistinguishable on a body sent without `Content-Length`.
fn read_body<R: Read>(
    reader: &mut R,
    declared_len: Option<usize>,
    max: usize,
    buf: &mut [u8],
) -> Result<usize, BodyError> {
    if declared_len.is_some_and(|len| len > max) {
        return Err(BodyError::TooLarge);
    }
    let mut used = 0usize;
    while used < buf.len() {
        match reader.read(&mut buf[used..]) {
            Ok(0) => break,
            Ok(count) => used += count,
            Err(_) => return Err(BodyError::Io),
        }
    }
    if used > max {
        return Err(BodyError::TooLarge);
    }
    if used == 0 {
        return Err(BodyError::Empty);
    }
    Ok(used)
}

enum BodyError {
    TooLarge,
    Empty,
    Io,
}

impl BodyError {
    fn response(&self) -> (u16, &'static str) {
        match self {
            Self::TooLarge => (413, "{\"error\":\"body exceeds the endpoint limit\"}"),
            Self::Empty => (400, "{\"error\":\"request body required\"}"),
            Self::Io => (500, "{\"error\":\"request body read failed\"}"),
        }
    }
}

pub fn start(wifi: Arc<Mutex<crate::wifi::RunningWifi>>) -> Result<RunningServer, String> {
    let mut server = EspHttpServer::new(&Configuration {
        http_port: crate::config::HTTP_PORT,
        stack_size: 16384,
        // A browser opens ~6 connections per host; 4 made lru_purge evict live
        // dashboard sessions. LWIP_MAX_SOCKETS is 16, IDF keeps a few for DNS.
        // shortcut: 8 sockets, raise only after measuring heap with two browsers.
        max_open_sockets: 8,
        max_sessions: 16,
        session_timeout: Duration::from_secs(30 * 60),
        max_uri_handlers: 32,
        lru_purge_enable: true,
        ..Default::default()
    })
    .map_err(|e| format!("HTTP server initialization: {e}"))?;

    server
        .fn_handler("/", Method::Get, |request| {
            let mut response = request.into_response(
                200,
                Some("text/html; charset=utf-8"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(crate::web_ui::INDEX_HTML.as_bytes())
        })
        .map_err(|e| format!("register dashboard route: {e}"))?;

    server
        .fn_handler("/api/stats", Method::Get, |request| {
            let body = crate::sys_stats::json();
            let mut response = request.into_response(
                200,
                Some("application/json"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register stats route: {e}"))?;

    server
        .fn_handler("/api/health", Method::Get, |request| {
            let body = crate::sys_stats::health_json();
            let mut response = request.into_response(
                200,
                Some("application/json"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register health route: {e}"))?;

    server
        .fn_handler("/api/security/status", Method::Get, |request| {
            let body = crate::security::status_json();
            let mut response = request.into_response(
                200,
                Some("application/json"),
                &[("Cache-Control", "no-store")],
            )?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register security status route: {e}"))?;

    server
        .fn_handler("/api/auth/pair", Method::Post, |mut request| {
            if request.header("Content-Type") != Some("application/json")
                && request.header("Content-Type") != Some("text/plain")
            {
                let mut response = request.into_response(415, Some("application/json"), &[])?;
                return response.write_all(
                    b"{\"error\":\"Content-Type must be application/json or text/plain\"}",
                );
            }
            if !cooldown_ok(&PAIR_COOLDOWN) {
                let mut response = request.into_response(429, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"pairing rate limit\"}");
            }
            let declared = request
                .header("Content-Length")
                .and_then(|value| value.parse::<usize>().ok());
            let mut body = [0u8; MAX_PIN_BODY + 1];
            let used = match read_body(&mut request, declared, MAX_PIN_BODY, &mut body) {
                Ok(used) => used,
                Err(error) => {
                    let (status, message) = error.response();
                    let mut response =
                        request.into_response(status, Some("application/json"), &[])?;
                    return response.write_all(message.as_bytes());
                }
            };
            let pin = core::str::from_utf8(&body[..used]).ok();
            let paired = pin.map(|pin| {
                crate::security::pair(request.header("Host"), request.header("Origin"), pin)
            });
            crate::security::wipe_secret(&mut body);
            let Some(paired) = paired else {
                let mut response = request.into_response(400, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"pairing PIN must be UTF-8\"}");
            };
            match paired {
                Ok(session) => {
                    let cookie = crate::security::pair_cookie(&session);
                    let mut response = request.into_response(
                        200,
                        Some("application/json"),
                        &[
                            ("Cache-Control", "no-store"),
                            ("Set-Cookie", cookie.as_str()),
                        ],
                    )?;
                    response
                        .write_all(b"{\"status\":\"paired\",\"session_cookie\":\"rustos_session\"}")
                }
                Err(error) => {
                    let mut response = request.into_response(403, Some("application/json"), &[])?;
                    response.write_all(error_json(error).as_bytes())
                }
            }
        })
        .map_err(|e| format!("register pairing route: {e}"))?;

    server
        .fn_handler("/api/auth/disconnect", Method::Post, |request| {
            if !crate::security::authorize_with_session(
                request.header("Host"),
                request.header("Origin"),
                request.header("X-RustOS-Token"),
                request.header("X-RustOS-Session"),
                request.header("Cookie"),
            ) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"management authorization required\"}");
            }
            if !cooldown_ok(&PAIR_COOLDOWN) {
                let mut response = request.into_response(429, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"mutation rate limit\"}");
            }
            match crate::security::clear_session() {
                Ok(()) => {
                    let mut response = request.into_response(
                        200,
                        Some("application/json"),
                        &[
                            ("Cache-Control", "no-store"),
                            (
                                "Set-Cookie",
                                "rustos_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
                            ),
                        ],
                    )?;
                    response.write_all(b"{\"status\":\"disconnected\"}")
                }
                Err(error) => {
                    let mut response = request.into_response(500, Some("application/json"), &[])?;
                    response.write_all(error_json(error).as_bytes())
                }
            }
        })
        .map_err(|e| format!("register disconnect route: {e}"))?;

    server
        .fn_handler("/api/reboot", Method::Post, |mut request| {
            if !crate::security::authorize_with_session(
                request.header("Host"),
                request.header("Origin"),
                request.header("X-RustOS-Token"),
                request.header("X-RustOS-Session"),
                request.header("Cookie"),
            ) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"management authorization required\"}");
            }
            if !cooldown_ok(&REBOOT_COOLDOWN) {
                let mut response = request.into_response(429, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"mutation rate limit\"}");
            }
            let declared = request
                .header("Content-Length")
                .and_then(|value| value.parse::<usize>().ok());
            let mut body = [0u8; REBOOT_CONFIRM.len() + 1];
            let used = match read_body(&mut request, declared, REBOOT_CONFIRM.len(), &mut body) {
                Ok(used) => used,
                Err(error) => {
                    let (status, message) = error.response();
                    let mut response =
                        request.into_response(status, Some("application/json"), &[])?;
                    return response.write_all(message.as_bytes());
                }
            };
            if &body[..used] != REBOOT_CONFIRM {
                let mut response = request.into_response(400, Some("text/plain"), &[])?;
                return response.write_all(b"POST body must be REBOOT");
            }
            let mut response = request.into_response(202, Some("application/json"), &[])?;
            response.write_all(b"{\"status\":\"rebooting\"}")?;
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(700));
                unsafe {
                    esp_idf_sys::esp_restart();
                }
            });
            Ok(())
        })
        .map_err(|e| format!("register reboot route: {e}"))?;

    server
        .fn_handler("/api/wifi/status", Method::Get, {
            let wifi = Arc::clone(&wifi);
            move |request| {
                let body = match wifi.lock() {
                    Ok(guard) => guard.status_json(),
                    Err(_) => error_json("Wi-Fi manager lock poisoned"),
                };
                let mut response = request.into_response(200, Some("application/json"), &[])?;
                response.write_all(body.as_bytes())
            }
        })
        .map_err(|e| format!("register Wi-Fi status route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/scan", Method::Get, {
            let wifi = Arc::clone(&wifi);
            move |request| {
                if !crate::security::authorize_with_session(
                    request.header("Host"),
                    request.header("Origin"),
                    request.header("X-RustOS-Token"),
                    request.header("X-RustOS-Session"),
                    request.header("Cookie"),
                ) {
                    let mut response = request.into_response(403, Some("application/json"), &[])?;
                    return response
                        .write_all(b"{\"error\":\"management authorization required\"}");
                }
                if !cooldown_ok(&WIFI_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"scan rate limit\"}");
                }
                let body = match wifi.lock() {
                    Ok(mut guard) => guard.scan_json().map_err(|e| e.to_string()),
                    Err(_) => Err("Wi-Fi manager lock poisoned".to_owned()),
                };
                match body {
                    Ok(body) => {
                        let mut response =
                            request.into_response(200, Some("application/json"), &[])?;
                        response.write_all(body.as_bytes())
                    }
                    Err(error) => {
                        let mut response =
                            request.into_response(503, Some("application/json"), &[])?;
                        response.write_all(error_json(&error).as_bytes())
                    }
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi scan route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/connect", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                if !crate::security::authorize_with_session(
                    request.header("Host"),
                    request.header("Origin"),
                    request.header("X-RustOS-Token"),
                    request.header("X-RustOS-Session"),
                    request.header("Cookie"),
                ) {
                    let mut response = request.into_response(403, Some("application/json"), &[])?;
                    return response
                        .write_all(b"{\"error\":\"management authorization required\"}");
                }
                if request.header("Content-Type") != Some("application/json") {
                    let mut response = request.into_response(415, Some("application/json"), &[])?;
                    return response
                        .write_all(b"{\"error\":\"Content-Type must be application/json\"}");
                }
                if !cooldown_ok(&WIFI_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"mutation rate limit\"}");
                }
                let declared = request
                    .header("Content-Length")
                    .and_then(|value| value.parse::<usize>().ok());
                let mut body = [0u8; MAX_JSON_BODY + 1];
                let used = match read_body(&mut request, declared, MAX_JSON_BODY, &mut body) {
                    Ok(used) => used,
                    Err(error) => {
                        let (status, message) = error.response();
                        let mut response =
                            request.into_response(status, Some("application/json"), &[])?;
                        return response.write_all(message.as_bytes());
                    }
                };
                let payload: serde_json::Value = match serde_json::from_slice(&body[..used]) {
                    Ok(value) => value,
                    Err(_) => {
                        let mut response =
                            request.into_response(400, Some("application/json"), &[])?;
                        return response.write_all(b"{\"error\":\"expected a JSON object\"}");
                    }
                };
                crate::security::wipe_secret(&mut body);
                if payload.get("confirm").and_then(|v| v.as_str()) != Some("CONNECT") {
                    let mut response = request.into_response(400, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"confirm must be CONNECT\"}");
                }
                let ssid = payload.get("ssid").and_then(|v| v.as_str()).unwrap_or("");
                let password = payload
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let mode = payload
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("apsta");
                let timeout = payload
                    .get("timeout_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(10000)
                    .min(30000) as u32;
                let result = match wifi.lock() {
                    Ok(mut guard) => guard.connect_client(ssid, password, mode, timeout, true),
                    Err(_) => Err(crate::wifi::anyhow_free::Error::Static(
                        "Wi-Fi manager lock poisoned",
                    )),
                };
                match result {
                    Ok(body) => {
                        let mut response =
                            request.into_response(200, Some("application/json"), &[])?;
                        response.write_all(body.as_bytes())
                    }
                    Err(error) => {
                        let status = match &error {
                            crate::wifi::anyhow_free::Error::Static(
                                "Wi-Fi manager lock poisoned",
                            ) => 503,
                            crate::wifi::anyhow_free::Error::Static(_) => 400,
                            crate::wifi::anyhow_free::Error::Owned(message)
                                if message.contains("timed out") =>
                            {
                                504
                            }
                            crate::wifi::anyhow_free::Error::Owned(_) => 503,
                        };
                        let body = error_json(&error.to_string());
                        let mut response =
                            request.into_response(status, Some("application/json"), &[])?;
                        response.write_all(body.as_bytes())
                    }
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi connect route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/clear", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                if !crate::security::authorize_with_session(
                    request.header("Host"),
                    request.header("Origin"),
                    request.header("X-RustOS-Token"),
                    request.header("X-RustOS-Session"),
                    request.header("Cookie"),
                ) {
                    let mut response = request.into_response(403, Some("application/json"), &[])?;
                    return response
                        .write_all(b"{\"error\":\"management authorization required\"}");
                }
                if !cooldown_ok(&WIFI_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"mutation rate limit\"}");
                }
                let declared = request
                    .header("Content-Length")
                    .and_then(|value| value.parse::<usize>().ok());
                let mut body = [0u8; CLEAR_CONFIRM.len() + 1];
                let used = match read_body(&mut request, declared, CLEAR_CONFIRM.len(), &mut body)
                {
                    Ok(used) => used,
                    Err(error) => {
                        let (status, message) = error.response();
                        let mut response =
                            request.into_response(status, Some("application/json"), &[])?;
                        return response.write_all(message.as_bytes());
                    }
                };
                if &body[..used] != CLEAR_CONFIRM {
                    let mut response = request.into_response(400, Some("text/plain"), &[])?;
                    return response.write_all(b"POST body must be CLEAR");
                }
                let body = match wifi.lock() {
                    Ok(mut guard) => match guard.clear_saved_credentials() {
                        Ok(()) => Ok(format!(
                        "{{\"status\":\"cleared\",\"mode\":\"{}\"}}",
                        crate::sys_stats::wifi_mode()
                    )),
                        Err(e) => Err(e.to_string()),
                    },
                    Err(_) => Err("Wi-Fi manager lock poisoned".to_owned()),
                };
                match body {
                    Ok(body) => {
                        let mut response =
                            request.into_response(200, Some("application/json"), &[])?;
                        response.write_all(body.as_bytes())
                    }
                    Err(error) => {
                        let mut response =
                            request.into_response(500, Some("application/json"), &[])?;
                        response.write_all(error_json(&error).as_bytes())
                    }
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi clear route: {e}"))?;

    #[cfg(feature = "device-probe")]
    server
        .fn_handler("/api/device", Method::Get, |request| {
            let body = crate::device_probe::report_json();
            let mut response = request.into_response(200, Some("application/json"), &[])?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register device probe route: {e}"))?;

    #[cfg(feature = "ble")]
    server
        .fn_handler("/api/bt/status", Method::Get, |request| {
            let body = crate::bt::status_json();
            let mut response = request.into_response(200, Some("application/json"), &[])?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register BT status route: {e}"))?;

    #[cfg(feature = "ble")]
    server
        .fn_handler("/api/bt/scan", Method::Post, |request| {
            if !crate::security::authorize_with_session(
                request.header("Host"),
                request.header("Origin"),
                request.header("X-RustOS-Token"),
                request.header("X-RustOS-Session"),
                request.header("Cookie"),
            ) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"management authorization required\"}");
            }
            let body = crate::bt::scan_json().unwrap_or_else(|e| error_json(e));
            let mut response = request.into_response(503, Some("application/json"), &[])?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register BT scan route: {e}"))?;

    #[cfg(feature = "ble")]
    server
        .fn_handler("/api/bt/advertise", Method::Post, |request| {
            if !crate::security::authorize_with_session(
                request.header("Host"),
                request.header("Origin"),
                request.header("X-RustOS-Token"),
                request.header("X-RustOS-Session"),
                request.header("Cookie"),
            ) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"management authorization required\"}");
            }
            let body = crate::bt::advertise()
                .map(|_| "{\"status\":\"unavailable\"}".to_owned())
                .unwrap_or_else(|e| error_json(e));
            let mut response = request.into_response(503, Some("application/json"), &[])?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register BT advertise route: {e}"))?;

    #[cfg(feature = "terminal")]
    server
        .fn_handler("/api/term", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                if !crate::security::authorize_with_session(
                    request.header("Host"),
                    request.header("Origin"),
                    request.header("X-RustOS-Token"),
                    request.header("X-RustOS-Session"),
                    request.header("Cookie"),
                ) {
                    let mut response = request.into_response(403, Some("application/json"), &[])?;
                    return response
                        .write_all(b"{\"error\":\"management authorization required\"}");
                }
                if !cooldown_ok(&TERM_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"terminal rate limit\"}");
                }
                let declared = request
                    .header("Content-Length")
                    .and_then(|value| value.parse::<usize>().ok());
                let mut body = [0u8; MAX_TERM_BODY + 1];
                let used = match read_body(&mut request, declared, MAX_TERM_BODY, &mut body) {
                    Ok(used) => used,
                    Err(error) => {
                        let (status, message) = error.response();
                        let mut response =
                            request.into_response(status, Some("application/json"), &[])?;
                        return response.write_all(message.as_bytes());
                    }
                };
                let command = match core::str::from_utf8(&body[..used]) {
                    Ok(line) => line,
                    Err(_) => {
                        let mut response =
                            request.into_response(400, Some("application/json"), &[])?;
                        return response.write_all(b"{\"error\":\"command must be UTF-8\"}");
                    }
                };
                let output = match (wifi.lock(), crate::terminal::TERMINAL.lock()) {
                    (Ok(wifi), Ok(mut terminal)) => terminal.execute(command, &wifi),
                    _ => "ERR terminal or Wi-Fi lock poisoned".to_owned(),
                };
                let body = serde_json::json!({"output": output}).to_string();
                let mut response = request.into_response(200, Some("application/json"), &[])?;
                response.write_all(body.as_bytes())
            }
        })
        .map_err(|e| format!("register terminal route: {e}"))?;

    #[cfg(feature = "terminal")]
    server
        .fn_handler("/api/term/history", Method::Get, |request| {
            if !crate::security::authorize_with_session(
                request.header("Host"),
                request.header("Origin"),
                request.header("X-RustOS-Token"),
                request.header("X-RustOS-Session"),
                request.header("Cookie"),
            ) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"management authorization required\"}");
            }
            let body = match crate::terminal::TERMINAL.lock() {
                Ok(terminal) => terminal.history_json(),
                Err(_) => error_json("terminal lock poisoned"),
            };
            let mut response = request.into_response(200, Some("application/json"), &[])?;
            response.write_all(body.as_bytes())
        })
        .map_err(|e| format!("register terminal history route: {e}"))?;

    server
        .fn_handler("/health", Method::Get, |request| {
            let mut response = request.into_ok_response()?;
            response.write_all(b"ok")
        })
        .map_err(|e| format!("register legacy health route: {e}"))?;

    log::info!("[HTTP] URI handlers registered: /, /api/stats, /api/health, /api/security/status, /api/auth/pair, /api/reboot, /api/wifi/status, /health");
    #[cfg(feature = "wifi-sta")]
    log::info!("[HTTP] Phase 2 Wi-Fi handlers registered: /api/wifi/scan, /api/wifi/connect, /api/wifi/clear");
    #[cfg(not(feature = "wifi-sta"))]
    log::info!("[HTTP] Phase 2 Wi-Fi handlers absent (feature wifi-sta disabled)");
    #[cfg(feature = "terminal")]
    log::info!("[HTTP] Phase 2 terminal handlers registered: /api/term, /api/term/history");
    #[cfg(not(feature = "terminal"))]
    log::info!("[HTTP] Phase 2 terminal handlers absent (feature terminal disabled)");
    #[cfg(feature = "device-probe")]
    log::info!("[HTTP] Phase 2 device handler registered: /api/device");
    #[cfg(not(feature = "device-probe"))]
    log::info!("[HTTP] Phase 2 device handler absent (feature device-probe disabled)");
    #[cfg(feature = "ble")]
    log::info!("[HTTP] Phase 2 BT preflight handlers registered: /api/bt/status, /api/bt/scan, /api/bt/advertise (scan/advertise return unavailable)");
    #[cfg(not(feature = "ble"))]
    log::info!("[HTTP] Phase 2 BT handler absent (feature ble disabled)");
    Ok(server)
}
