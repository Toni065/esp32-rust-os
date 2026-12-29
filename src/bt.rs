//! Bluetooth status and power switch.
//!
//! `esp-idf-svc` 0.50 exposes no BLE/NimBLE host API, and calling the controller
//! through raw FFI without the Kconfig + link step would abort the device at
//! runtime, so no host is started here. The switch is real but honest: it is
//! wired to a state-changing endpoint that refuses to claim a state the firmware
//! cannot reach and reports the exact blocker, instead of a dead button that
//! prints "unavailable" forever. When a host is linked, `HOST_LINKED` and the two
//! branches in `set_power` are the only places that change.

use core::sync::atomic::{AtomicBool, Ordering};

const MIN_HEAP_FOR_BLE_START: u32 = 72 * 1024;

/// No BLE host is linked in this firmware. Flipping this without linking NimBLE
/// would make `set_power(true)` a lie and, worse, an abort at runtime.
const HOST_LINKED: bool = false;

static REQUESTED_ON: AtomicBool = AtomicBool::new(false);

pub fn status_json() -> String {
    let free = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let heap_ready = free >= MIN_HEAP_FOR_BLE_START;
    let requested = REQUESTED_ON.load(Ordering::Acquire);
    let reason = if !HOST_LINKED {
        "NimBLE host is not linked in this build; power-on has nothing to start"
    } else if !heap_ready {
        "insufficient free heap; BLE start refused"
    } else {
        "host linked; ready to start"
    };
    format!(
        "{{\"feature\":\"ble\",\"host_linked\":{HOST_LINKED},\"powered_on\":false,\"requested_on\":{requested},\"heap_ready\":{heap_ready},\"free_heap_bytes\":{free},\"minimum_start_heap_bytes\":{MIN_HEAP_FOR_BLE_START},\"reason\":\"{reason}\"}}"
    )
}

/// Turns the radio on or off. Turning on fails while no host is linked; turning
/// off always succeeds because the radio is already off.
pub fn set_power(enabled: bool) -> Result<String, &'static str> {
    if enabled && !HOST_LINKED {
        crate::events::record("bt", "power-on refused: no BLE host linked");
        return Err("BLE host is not linked in this build; power-on has nothing to start");
    }
    REQUESTED_ON.store(enabled, Ordering::Release);
    crate::events::record("bt", if enabled { "power-on" } else { "power-off" });
    Ok(status_json())
}
