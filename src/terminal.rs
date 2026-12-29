//! Bounded allowlist console. This is not an operating-system shell.
use heapless::{Deque, String as FixedString};
use std::sync::Mutex;

pub static TERMINAL: Mutex<Terminal> = Mutex::new(Terminal::new());

pub struct Terminal {
    history: Deque<FixedString<128>, 8>,
}

impl Terminal {
    pub const fn new() -> Self {
        Self {
            history: Deque::new(),
        }
    }

    pub fn execute(&mut self, input: &str, wifi: &crate::wifi::RunningWifi) -> String {
        let line = input.trim();
        if line.is_empty()
            || line.len() > 128
            || line.bytes().any(|b| b == 0 || (b < 0x20 && b != b'\t'))
        {
            return "ERR input must be 1..128 printable bytes".to_owned();
        }
        let mut saved = FixedString::<128>::new();
        if saved.push_str(line).is_ok() {
            if self.history.is_full() {
                let _ = self.history.pop_front();
            }
            let _ = self.history.push_back(saved);
        }
        match line {
            "help" => {
                "help | status | heap | wifi | netif | gpio | bt | events | reboot confirm"
                    .to_owned()
            }
            "status" => crate::sys_stats::json(),
            "heap" => format!(
                "free={} min_free={}",
                unsafe { esp_idf_sys::esp_get_free_heap_size() },
                unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() }
            ),
            "wifi" | "wifi status" | "netif" => wifi.status_json(),
            "events" | "log" | "dmesg" => crate::events::tail(12),
            "gpio" | "gpio status" => {
                "GPIO is read-only; no board pin map or writes enabled".to_owned()
            }
            #[cfg(feature = "ble")]
            "bt" | "bt status" => crate::bt::status_json(),
            #[cfg(not(feature = "ble"))]
            "bt" | "bt status" => "BLE feature not built".to_owned(),
            "reboot confirm" => {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    unsafe {
                        esp_idf_sys::esp_restart();
                    }
                });
                "reboot accepted".to_owned()
            }
            _ => "ERR unsupported command; type help".to_owned(),
        }
    }

    pub fn history_json(&self) -> String {
        let items: Vec<&str> = self.history.iter().map(|s| s.as_str()).collect();
        serde_json::json!({"history": items}).to_string()
    }
}
