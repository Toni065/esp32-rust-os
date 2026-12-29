//! Bounded in-RAM event ring.
//!
//! This exists because the board is used where no serial console is attached:
//! `GET /api/events` is the only way to see what the firmware did before the
//! dashboard loaded (boot, mode changes, scan/connect results, login failures).
//! Fixed capacity, no allocation per read, and no dependency on the network
//! stack being healthy.

use core::fmt::Write;
use heapless::{Deque, String as FixedString};
use std::sync::Mutex;

/// A small ring is enough for "what happened before I opened the page": 24 entries
/// cover several minutes of activity and cost ~3.5 KiB of static RAM.
const CAPACITY: usize = 24;
const ENTRY_SIZE: usize = 144;

pub type Entry = FixedString<ENTRY_SIZE>;

static EVENTS: Mutex<Deque<Entry, CAPACITY>> = Mutex::new(Deque::new());

/// Appends one event. Truncation on overflow is deliberate: an event must never
/// allocate its way into an out-of-memory rebuild.
pub fn record(tag: &str, message: &str) {
    let mut entry = Entry::new();
    let _ = write!(
        entry,
        "[{}ms] {} {}",
        crate::sys_stats::monotonic_millis(),
        tag,
        message
    );
    if let Ok(mut events) = EVENTS.lock() {
        if events.is_full() {
            let _ = events.pop_front();
        }
        let _ = events.push_back(entry);
    }
}

/// Oldest-first JSON array of the ring contents.
pub fn json() -> String {
    let Ok(events) = EVENTS.lock() else {
        return "{\"count\":0,\"events\":[]}".to_owned();
    };
    let mut out = String::with_capacity(48 + events.len() * 48);
    let _ = write!(out, "{{\"count\":{},\"events\":[", events.len());
    for (index, event) in events.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&crate::protocol::escape_json(event));
        out.push('"');
    }
    out.push_str("]}");
    out
}

/// Plain-text tail for the terminal (`events` command).
pub fn tail(limit: usize) -> String {
    let Ok(events) = EVENTS.lock() else {
        return "ERR event ring unavailable".to_owned();
    };
    let skip = events.len().saturating_sub(limit);
    let mut out = String::with_capacity(limit * 32);
    for event in events.iter().skip(skip) {
        out.push_str(event);
        out.push('\n');
    }
    if out.is_empty() {
        out.push_str("(no events yet)");
    }
    out
}
