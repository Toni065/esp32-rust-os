//! Read-only system probe with no implicit bus or GPIO access.

pub fn report_json() -> String {
    let internal_8bit = unsafe {
        esp_idf_sys::heap_caps_get_free_size(
            esp_idf_sys::MALLOC_CAP_INTERNAL | esp_idf_sys::MALLOC_CAP_8BIT,
        )
    };
    let dma = unsafe { esp_idf_sys::heap_caps_get_free_size(esp_idf_sys::MALLOC_CAP_DMA) };
    let reset = unsafe { esp_idf_sys::esp_reset_reason() } as u32;
    format!(
        "{{\"reset_reason_code\":{},\"free_heap_bytes\":{},\"minimum_free_heap_bytes\":{},\"heap_caps\":{{\"internal_8bit_free\":{},\"dma_free\":{}}},\"task_watermarks\":null,\"partitions\":\"use partition table artifact; runtime enumeration not enabled\",\"bus_scan\":\"not run: requires board-specific pin mapping\"}}",
        reset,
        unsafe { esp_idf_sys::esp_get_free_heap_size() },
        unsafe { esp_idf_sys::esp_get_minimum_free_heap_size() },
        internal_8bit,
        dma,
    )
}
