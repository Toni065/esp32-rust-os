# AP netif duplicate-key failure

`EspWifi::new()` in the locked `esp-idf-svc 0.50.1` creates and attaches both default STA and AP netifs. `NetifConfiguration::wifi_default_router()` also uses the `WIFI_AP_DEF` key. Creating that second AP while the default is still attached can fail in ESP-IDF with a duplicate-key `ESP_ERR_INVALID_ARG`. Creating and swapping in another default STA netif would duplicate `WIFI_STA_DEF` as well.

The fix keeps the existing STA netif, assigns the replacement AP the unique `RUSTOS_AP` key, and calls `swap_netif_ap`. In 0.50.1 this consumes the replacement netif and returns `Result<EspNetif, EspError>` containing the detached old AP on success. The old AP is dropped only after replacement succeeds. The configured router address remains `192.168.4.1/24` with DHCP enabled.

`RUSTOS_AP` is a 9-byte, NUL-terminated key; ESP-IDF 5.2.2 copies the supplied key with `strdup` and detects duplicates by key lookup, with no fixed-size key limit in this configuration path.

AP start remains limited to three attempts. After a failed `start`, `stop` must succeed before retrying; cleanup errors are returned with the original start error rather than being ignored. `RunningWifi` owns the event loop, NVS partition, and `EspWifi` (including both netifs) for the application lifetime.

The exact-version API and ESP-IDF source have been reviewed. Xtensa build and merged-image verification passed in [run 51077877789](https://github.com/Toni065/esp32-rust-os/actions/runs/51077877789) for source commit `bb7828a`. Physical UART, AP, and HTTP behavior still require a board test.
