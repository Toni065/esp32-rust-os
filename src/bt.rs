//! BLE feature gate and resource preflight.
//! No BLE host is started here; scan/advertise remain unavailable until NimBLE is linked and owned.

const MIN_HEAP_FOR_BLE_START: u32 = 72 * 1024;

pub fn status_json() -> String {
    let free = unsafe { esp_idf_sys::esp_get_free_heap_size() };
    let heap_ready = free >= MIN_HEAP_FOR_BLE_START;
    let reason = if !heap_ready {
        "insufficient free heap; BLE start refused"
    } else {
        "BLE controller/host is not linked in this build; no scan/advertising is started"
    };
    format!(
        "{{\"feature\":\"ble\",\"ready\":false,\"heap_ready\":{},\"free_heap_bytes\":{},\"minimum_start_heap_bytes\":{},\"reason\":\"{}\"}}",
        heap_ready, free, MIN_HEAP_FOR_BLE_START, reason
    )
}

pub fn scan_json() -> Result<String, &'static str> {
    Err("BLE scan unavailable: NimBLE host is not linked/owned in this build")
}

pub fn advertise() -> Result<(), &'static str> {
    Err("BLE advertise unavailable: NimBLE host is not linked/owned in this build")
}
