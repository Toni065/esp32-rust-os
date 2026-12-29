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

use crate::protocol::{MAX_LOGIN_BODY, REBOOT_CONFIRM};
#[cfg(feature = "wifi-sta")]
use crate::protocol::CLEAR_CONFIRM;
#[cfg(any(feature = "wifi-sta", feature = "ble"))]
use crate::protocol::MAX_JSON_BODY;
#[cfg(feature = "terminal")]
use crate::protocol::MAX_TERM_BODY;

pub type RunningServer = EspHttpServer<'static>;
const MUTATION_COOLDOWN_MS: u32 = 500;

// One cooldown slot per mutating endpoint. A single process-wide slot meant one
// client scanning every 500 ms starved every other client's reboot. 32-bit
// atomics only: Xtensa has no 64-bit atomics here.
static AUTH_COOLDOWN: AtomicU32 = AtomicU32::new(0);
static REBOOT_COOLDOWN: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "ble")]
static BT_COOLDOWN: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "wifi-sta")]
static WIFI_COOLDOWN: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "terminal")]
static TERM_COOLDOWN: AtomicU32 = AtomicU32::new(0);

fn cooldown_ok(slot: &AtomicU32) -> bool {
    let now = crate::sys_stats::monotonic_millis();
    let previous = slot.swap(now, Ordering::AcqRel);
    // 0 means "never used", so the first call after boot is always allowed.
    previous == 0 || now.wrapping_sub(previous) >= MUTATION_COOLDOWN_MS
}

fn error_json(message: &str) -> String {
    format!(
        "{{\"error\":\"{}\"}}",
        crate::protocol::escape_json(message)
    )
}

/// 401 for every management route that ran without a live session.
macro_rules! require_login {
    ($request:expr) => {
        if !crate::security::authorize(
            $request.header("Host"),
            $request.header("Origin"),
            $request.header("X-RustOS-Session"),
            $request.header("Cookie"),
        ) {
            let mut response =
                $request.into_response(401, Some("application/json"), &[("Cache-Control", "no-store")])?;
            return response.write_all(b"{\"error\":\"login required\",\"login_required\":true}");
        }
    };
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

/// JSON reply for the common case. A macro, not a function: the handler argument
/// type is `Request<&mut EspHttpConnection>` and naming it here would pin the
/// firmware to one esp-idf-svc signature for no benefit.
macro_rules! json_body {
    ($request:expr, $status:expr, $body:expr) => {{
        let mut response = $request.into_response(
            $status,
            Some("application/json"),
            &[("Cache-Control", "no-store")],
        )?;
        response.write_all($body.as_bytes())
    }};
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

    // Browsers ask for this even when the page inlines an icon; answering keeps
    // the event log free of noise that looks like a firmware fault.
    server
        .fn_handler("/favicon.ico", Method::Get, |request| {
            request.into_response(204, None, &[]).map(|_response| ())
        })
        .map_err(|e| format!("register favicon route: {e}"))?;

    server
        .fn_handler("/health", Method::Get, |request| {
            let mut response = request.into_ok_response()?;
            response.write_all(b"ok")
        })
        .map_err(|e| format!("register legacy health route: {e}"))?;

    server
        .fn_handler("/api/health", Method::Get, |request| {
            json_body!(request, 200, crate::sys_stats::health_json())
        })
        .map_err(|e| format!("register health route: {e}"))?;

    // Public on purpose: the login screen needs to know whether a session exists
    // and whether the credentials are the public defaults.
    server
        .fn_handler("/api/auth/status", Method::Get, |request| {
            json_body!(request, 200, crate::security::status_json())
        })
        .map_err(|e| format!("register auth status route: {e}"))?;

    server
        .fn_handler("/api/auth/login", Method::Post, |mut request| {
            if request.header("Content-Type") != Some("application/json") {
                let mut response =
                    request.into_response(415, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"Content-Type must be application/json\"}");
            }
            if !crate::security::authorize_local(request.header("Host"), request.header("Origin")) {
                let mut response = request.into_response(403, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"login must come from the device hotspot\"}");
            }
            if !cooldown_ok(&AUTH_COOLDOWN) {
                let mut response = request.into_response(429, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"login rate limit\"}");
            }
            let declared = request
                .header("Content-Length")
                .and_then(|value| value.parse::<usize>().ok());
            let mut body = [0u8; MAX_LOGIN_BODY + 1];
            let used = match read_body(&mut request, declared, MAX_LOGIN_BODY, &mut body) {
                Ok(used) => used,
                Err(error) => {
                    let (status, message) = error.response();
                    let mut response =
                        request.into_response(status, Some("application/json"), &[])?;
                    return response.write_all(message.as_bytes());
                }
            };
            let parsed = serde_json::from_slice::<serde_json::Value>(&body[..used]);
            crate::security::wipe_secret(&mut body);
            let Ok(payload) = parsed else {
                let mut response = request.into_response(400, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"expected a JSON object\"}");
            };
            let owner = payload.get("owner").and_then(|v| v.as_str()).unwrap_or("");
            let password = payload
                .get("password")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match crate::security::login(owner, password) {
                Ok(login) => {
                    let cookie = crate::security::session_cookie(&login.session);
                    let mut response = request.into_response(
                        200,
                        Some("application/json"),
                        &[
                            ("Cache-Control", "no-store"),
                            ("Set-Cookie", cookie.as_str()),
                        ],
                    )?;
                    let body = format!(
                        "{{\"status\":\"ok\",\"owner\":\"{}\",\"expires_in_s\":{}}}",
                        crate::protocol::escape_json(crate::config::OWNER),
                        login.expires_in_s
                    );
                    response.write_all(body.as_bytes())
                }
                Err(error) => {
                    let mut response =
                        request.into_response(error.status(), Some("application/json"), &[])?;
                    response.write_all(error.json().as_bytes())
                }
            }
        })
        .map_err(|e| format!("register login route: {e}"))?;

    server
        .fn_handler("/api/auth/logout", Method::Post, |request| {
            require_login!(request);
            match crate::security::logout() {
                Ok(()) => {
                    let mut response = request.into_response(
                        200,
                        Some("application/json"),
                        &[
                            ("Cache-Control", "no-store"),
                            ("Set-Cookie", crate::security::cleared_cookie()),
                        ],
                    )?;
                    response.write_all(b"{\"status\":\"logged_out\"}")
                }
                Err(error) => {
                    let mut response = request.into_response(500, Some("application/json"), &[])?;
                    response.write_all(error_json(error).as_bytes())
                }
            }
        })
        .map_err(|e| format!("register logout route: {e}"))?;

    server
        .fn_handler("/api/stats", Method::Get, |request| {
            require_login!(request);
            json_body!(request, 200, crate::sys_stats::json())
        })
        .map_err(|e| format!("register stats route: {e}"))?;

    server
        .fn_handler("/api/events", Method::Get, |request| {
            require_login!(request);
            json_body!(request, 200, crate::events::json())
        })
        .map_err(|e| format!("register events route: {e}"))?;

    server
        .fn_handler("/api/reboot", Method::Post, |mut request| {
            require_login!(request);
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
            crate::events::record("sys", "reboot requested over HTTP");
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
                require_login!(request);
                let body = match wifi.lock() {
                    Ok(mut guard) => {
                        #[cfg(feature = "wifi-sta")]
                        guard.tick();
                        guard.status_json()
                    }
                    Err(_) => error_json("Wi-Fi manager lock poisoned"),
                };
                json_body!(request, 200, body)
            }
        })
        .map_err(|e| format!("register Wi-Fi status route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/scan", Method::Get, {
            let wifi = Arc::clone(&wifi);
            move |request| {
                require_login!(request);
                if !cooldown_ok(&WIFI_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"scan rate limit\"}");
                }
                match wifi.lock() {
                    Ok(mut guard) => match guard.scan_json() {
                        Ok(body) => json_body!(request, 200, body),
                        Err(error) => json_body!(request, 503, error_json(&error.to_string())),
                    },
                    Err(_) => json_body!(request, 503, error_json("Wi-Fi manager lock poisoned")),
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi scan route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/connect", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                require_login!(request);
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
                let parsed = serde_json::from_slice::<serde_json::Value>(&body[..used]);
                crate::security::wipe_secret(&mut body);
                let Ok(payload) = parsed else {
                    let mut response =
                        request.into_response(400, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"expected a JSON object\"}");
                };
                if payload.get("confirm").and_then(|v| v.as_str()) != Some("CONNECT") {
                    let mut response = request.into_response(400, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"confirm must be CONNECT\"}");
                }
                let ssid = payload.get("ssid").and_then(|v| v.as_str()).unwrap_or("");
                let password = payload
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match wifi.lock() {
                    Ok(mut guard) => match guard.connect_begin(ssid, password, true) {
                        Ok(body) => json_body!(request, 202, body),
                        Err(error) => {
                            let status = match &error {
                                crate::wifi::anyhow_free::Error::Static(_) => 400,
                                crate::wifi::anyhow_free::Error::Owned(_) => 503,
                            };
                            json_body!(request, status, error_json(&error.to_string()))
                        }
                    },
                    Err(_) => json_body!(
                        request,
                        503,
                        error_json("Wi-Fi manager lock poisoned")
                    ),
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi connect route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/disconnect", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |request| {
                require_login!(request);
                if !cooldown_ok(&WIFI_COOLDOWN) {
                    let mut response = request.into_response(429, Some("application/json"), &[])?;
                    return response.write_all(b"{\"error\":\"mutation rate limit\"}");
                }
                match wifi.lock() {
                    Ok(mut guard) => match guard.disconnect_client() {
                        Ok(body) => json_body!(request, 200, body),
                        Err(error) => json_body!(request, 503, error_json(&error.to_string())),
                    },
                    Err(_) => json_body!(request, 503, error_json("Wi-Fi manager lock poisoned")),
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi disconnect route: {e}"))?;

    #[cfg(feature = "wifi-sta")]
    server
        .fn_handler("/api/wifi/clear", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                require_login!(request);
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
                match wifi.lock() {
                    Ok(mut guard) => match guard.clear_saved_credentials() {
                        Ok(()) => {
                            let body = format!(
                                "{{\"status\":\"cleared\",\"mode\":\"{}\"}}",
                                crate::sys_stats::wifi_mode()
                            );
                            json_body!(request, 200, body)
                        }
                        Err(error) => {
                            json_body!(request, 503, error_json(&error.to_string()))
                        }
                    },
                    Err(_) => json_body!(request, 503, error_json("Wi-Fi manager lock poisoned")),
                }
            }
        })
        .map_err(|e| format!("register Wi-Fi clear route: {e}"))?;

    #[cfg(feature = "device-probe")]
    server
        .fn_handler("/api/device", Method::Get, |request| {
            require_login!(request);
            json_body!(request, 200, crate::device_probe::report_json())
        })
        .map_err(|e| format!("register device probe route: {e}"))?;

    #[cfg(feature = "ble")]
    server
        .fn_handler("/api/bt/status", Method::Get, |request| {
            require_login!(request);
            json_body!(request, 200, crate::bt::status_json())
        })
        .map_err(|e| format!("register BT status route: {e}"))?;

    // The switch is wired to a real state change; while no BLE host is linked it
    // answers 503 with the blocker instead of pretending to have turned on.
    #[cfg(feature = "ble")]
    server
        .fn_handler("/api/bt/power", Method::Post, |mut request| {
            require_login!(request);
            if !cooldown_ok(&BT_COOLDOWN) {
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
            let parsed = serde_json::from_slice::<serde_json::Value>(&body[..used]);
            let Some(enabled) = parsed
                .ok()
                .and_then(|payload| payload.get("enabled").and_then(|v| v.as_bool()))
            else {
                let mut response = request.into_response(400, Some("application/json"), &[])?;
                return response.write_all(b"{\"error\":\"JSON body {\\\"enabled\\\":bool} required\"}");
            };
            match crate::bt::set_power(enabled) {
                Ok(body) => json_body!(request, 200, body),
                Err(error) => json_body!(request, 503, error_json(error)),
            }
        })
        .map_err(|e| format!("register BT power route: {e}"))?;

    #[cfg(feature = "terminal")]
    server
        .fn_handler("/api/term", Method::Post, {
            let wifi = Arc::clone(&wifi);
            move |mut request| {
                require_login!(request);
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
                let body = format!(
                    "{{\"command\":\"{}\",\"output\":\"{}\"}}",
                    crate::protocol::escape_json(command.trim()),
                    crate::protocol::escape_json(&output)
                );
                json_body!(request, 200, body)
            }
        })
        .map_err(|e| format!("register terminal route: {e}"))?;

    #[cfg(feature = "terminal")]
    server
        .fn_handler("/api/term/history", Method::Get, |request| {
            require_login!(request);
            let body = match crate::terminal::TERMINAL.lock() {
                Ok(terminal) => terminal.history_json(),
                Err(_) => error_json("terminal lock poisoned"),
            };
            json_body!(request, 200, body)
        })
        .map_err(|e| format!("register terminal history route: {e}"))?;

    log::info!("[HTTP] public: /, /health, /api/health, /api/auth/status, /api/auth/login");
    log::info!("[HTTP] session: /api/stats, /api/events, /api/auth/logout, /api/reboot, /api/wifi/status");
    #[cfg(feature = "wifi-sta")]
    log::info!("[HTTP] session: /api/wifi/scan, /api/wifi/connect, /api/wifi/disconnect, /api/wifi/clear");
    #[cfg(not(feature = "wifi-sta"))]
    log::info!("[HTTP] Phase 2 Wi-Fi handlers absent (feature wifi-sta disabled)");
    #[cfg(feature = "terminal")]
    log::info!("[HTTP] session: /api/term, /api/term/history");
    #[cfg(not(feature = "terminal"))]
    log::info!("[HTTP] Phase 2 terminal handlers absent (feature terminal disabled)");
    #[cfg(feature = "device-probe")]
    log::info!("[HTTP] session: /api/device");
    #[cfg(not(feature = "device-probe"))]
    log::info!("[HTTP] Phase 2 device handler absent (feature device-probe disabled)");
    #[cfg(feature = "ble")]
    log::info!("[HTTP] session: /api/bt/status, /api/bt/power (power-on answers 503 until a BLE host is linked)");
    #[cfg(not(feature = "ble"))]
    log::info!("[HTTP] Phase 2 BT handler absent (feature ble disabled)");
    Ok(server)
}
