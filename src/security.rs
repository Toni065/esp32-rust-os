//! Dashboard login and session handling.
//!
//! There is deliberately no UART pairing token and no PIN: this device runs where
//! nobody can watch a serial console, so the operator signs in once in the
//! browser with owner + password (`RUSTOS_OWNER` / `RUSTOS_PASSWORD`, public
//! defaults in `config.rs`). That is a convenience lock for a trusted local
//! network, not a secret store: anyone who knows the defaults and can reach the
//! AP can log in. Five consecutive failures lock sign-in for a minute, which
//! only blunts automated guessing.
//!
//! The AP PSK (when configured) still protects the radio link itself; the login
//! protects management. Either one alone is enough to reach the dashboard, so
//! keep both set when the device leaves the bench.

use crate::protocol::{constant_time_eq, cookie_value, encode_hex, is_session_token};
use core::sync::atomic::{AtomicU32, Ordering};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const SESSION_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_FAILED_LOGINS: u32 = 5;
const LOCKOUT_MS: u32 = 60_000;

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static FAILED_LOGINS: AtomicU32 = AtomicU32::new(0);
static LOCKED_UNTIL_MS: AtomicU32 = AtomicU32::new(0);

struct Session {
    token: [u8; 16],
    expires: Instant,
}

pub struct Login {
    pub session: String,
    pub expires_in_s: u64,
}

pub enum LoginError {
    Locked(u32),
    BadCredentials,
    Unavailable,
}

impl LoginError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Locked(_) => 429,
            Self::BadCredentials => 401,
            Self::Unavailable => 503,
        }
    }

    pub fn json(&self) -> String {
        match self {
            Self::Locked(retry_after_s) => format!(
                "{{\"error\":\"too many failed logins; retry in {retry_after_s}s\",\"retry_after_s\":{retry_after_s}}}"
            ),
            Self::BadCredentials => "{\"error\":\"owner or password is wrong\"}".to_owned(),
            Self::Unavailable => "{\"error\":\"session store unavailable\"}".to_owned(),
        }
    }
}

/// Boot-time check: never fail startup over credentials, but say loudly when the
/// public defaults are in use.
pub fn initialize() -> Result<(), &'static str> {
    if crate::config::uses_default_credentials() {
        log::warn!(
            "Dashboard login uses the public default owner/password; rebuild with RUSTOS_OWNER and RUSTOS_PASSWORD"
        );
        crate::events::record("auth", "login uses public default credentials");
    } else {
        crate::events::record("auth", "login uses build-time credentials");
    }
    if crate::config::ap_is_open() {
        crate::events::record("auth", "AP is open: login is the only gate");
    }
    Ok(())
}

pub fn login(owner: &str, password: &str) -> Result<Login, LoginError> {
    if let Some(retry_after_s) = locked_for_s() {
        return Err(LoginError::Locked(retry_after_s));
    }

    // Both comparisons always run: rejecting the owner must not be measurably
    // faster than rejecting the password.
    let owner_ok = constant_time_eq(crate::config::OWNER.as_bytes(), owner.as_bytes());
    let password_ok = constant_time_eq(crate::config::PASSWORD.as_bytes(), password.as_bytes());
    if !(owner_ok & password_ok) {
        note_failure();
        crate::events::record("auth", "login rejected");
        return Err(LoginError::BadCredentials);
    }

    note_success();
    let mut token = [0u8; 16];
    unsafe {
        esp_idf_sys::esp_fill_random(token.as_mut_ptr().cast(), token.len());
    }
    let encoded = encode_hex(&token);
    let Ok(mut stored) = SESSION.lock() else {
        return Err(LoginError::Unavailable);
    };
    *stored = Some(Session {
        token,
        expires: Instant::now() + SESSION_TTL,
    });
    crate::events::record("auth", "login accepted");
    Ok(Login {
        session: encoded,
        expires_in_s: SESSION_TTL.as_secs(),
    })
}

pub fn logout() -> Result<(), &'static str> {
    let mut stored = SESSION.lock().map_err(|_| "session lock poisoned")?;
    *stored = None;
    crate::events::record("auth", "logout");
    Ok(())
}

/// Host/Origin gate shared by the login route and every session route: the
/// management surface only answers on the device hotspot address.
pub fn authorize_local(host: Option<&str>, origin: Option<&str>) -> bool {
    // A missing Origin is normal (every same-origin GET); a foreign one is not.
    authorize_ap_host(host)
        && (origin.is_none()
            || matches!(origin, Some("http://192.168.4.1" | "http://192.168.4.1:80")))
}

pub fn authorize(
    host: Option<&str>,
    origin: Option<&str>,
    session_header: Option<&str>,
    cookie_header: Option<&str>,
) -> bool {
    if !authorize_local(host, origin) {
        return false;
    }
    if let Some(value) = session_header {
        if authorize_session_value(value) {
            return true;
        }
    }
    if let Some(cookie) = cookie_header {
        if let Some(value) = cookie_value(cookie, "rustos_session") {
            if authorize_session_value(value) {
                return true;
            }
        }
    }
    false
}

fn authorize_session_value(supplied: &str) -> bool {
    if !is_session_token(supplied) {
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
    constant_time_eq(encode_hex(&session.token).as_bytes(), supplied.as_bytes())
}

pub fn session_cookie(session: &str) -> String {
    format!("rustos_session={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age=1800")
}

pub fn cleared_cookie() -> &'static str {
    "rustos_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
}

/// Public, non-secret status for the login screen.
pub fn status_json() -> String {
    let (session_ready, expires_in_s) = SESSION
        .lock()
        .map(|stored| match stored.as_ref() {
            Some(session) => {
                let remaining = session.expires.saturating_duration_since(Instant::now());
                (
                    !remaining.is_zero(),
                    remaining.as_secs(),
                )
            }
            None => (false, 0),
        })
        .unwrap_or((false, 0));
    format!(
        "{{\"login_required\":true,\"session_ready\":{session_ready},\"session_expires_in_s\":{expires_in_s},\"ap_open\":{},\"default_credentials\":{},\"owner\":\"{}\"}}",
        crate::config::ap_is_open(),
        crate::config::uses_default_credentials(),
        crate::protocol::escape_json(crate::config::OWNER),
    )
}

fn locked_for_s() -> Option<u32> {
    let until = LOCKED_UNTIL_MS.load(Ordering::Acquire);
    if until == 0 {
        return None;
    }
    let now = crate::sys_stats::monotonic_millis();
    let remaining = until.wrapping_sub(now) as i32;
    if remaining > 0 {
        Some(((remaining as u32) + 999) / 1000)
    } else {
        None
    }
}

fn note_failure() {
    let failures = FAILED_LOGINS
        .fetch_add(1, Ordering::AcqRel)
        .saturating_add(1);
    if failures >= MAX_FAILED_LOGINS {
        let now = crate::sys_stats::monotonic_millis();
        LOCKED_UNTIL_MS.store(now.wrapping_add(LOCKOUT_MS), Ordering::Release);
        FAILED_LOGINS.store(0, Ordering::Release);
        crate::events::record("auth", "sign-in locked for 60s after 5 failures");
    }
}

fn note_success() {
    FAILED_LOGINS.store(0, Ordering::Release);
    LOCKED_UNTIL_MS.store(0, Ordering::Release);
}

fn authorize_ap_host(host: Option<&str>) -> bool {
    matches!(host, Some("192.168.4.1" | "192.168.4.1:80"))
}

/// Best-effort secret wipe. `fill(0)` alone is a dead store once the buffer is
/// dropped; passing it through `black_box` keeps the wipe observable.
pub fn wipe_secret(bytes: &mut [u8]) {
    bytes.fill(0);
    core::hint::black_box(&mut *bytes);
}
