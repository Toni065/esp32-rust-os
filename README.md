# Rust-OS MVP — ESP32 DevKit V1 / ESP-IDF 5.2.2

Wi-Fi AP firmware for ESP32-WROOM-32: `ESP32-RustOS` at `192.168.4.1`, offline embedded dashboard, and JSON health/stat endpoints. Target is `xtensa-esp32-espidf`, 4 MB flash, DIO 40 MHz. The default AP is open and intended only for local setup. Management mutations are disabled while the AP is open.

## Optional Phase 2 features and management security

The default build keeps all Phase 2 features disabled. Build opt-in features with Cargo's `--features` option: `wifi-sta` enables AP+STA Wi-Fi management, `terminal` enables the bounded allowlist console, `device-probe` enables read-only system diagnostics, and `ble` enables BLE preflight endpoints only. BLE scan and advertising remain unavailable until a NimBLE host is linked and owned by the firmware.

`wifi-sta` requires a compile-time `RUSTOS_AP_PASSWORD` containing 8 to 63 bytes. This WPA2 password protects the AP; configuration fails rather than enabling credential-management routes over an open AP. When a protected AP is configured, startup generates a random per-boot management token and prints it to UART only as:

```text
[SECURITY][PAIRING-TOKEN-BEGIN]
X-RustOS-Token=<32 lowercase hexadecimal characters>
[SECURITY][PAIRING-TOKEN-END]
```

The non-secret `GET /api/security/status` returns `open-ap-locked` when the AP is open or `pin-session` when a WPA2 AP password enables management. It reports `session_ready`, `token_ready`, and `token_delivery: "UART-fallback"` but never the token or AP password. For a protected local build, `POST /api/auth/pair` accepts the exact AP password/PIN and creates a 30-minute HttpOnly/SameSite=Strict session cookie; no UART copy is required. The dashboard shows an estimated session countdown and `POST /api/auth/disconnect` revokes the active in-memory session. The optional `X-RustOS-Session` header and legacy `X-RustOS-Token` remain supported. Mutations still require `Host: 192.168.4.1` (or `:80`) and a matching same-AP `Origin` when supplied. Reboot additionally requires exact body `REBOOT`. The 500 ms process-wide mutation cooldown and request-size limits are safeguards, not authentication.

For an explicit local/dev-only build, pass an environment override when invoking Cargo, for example `RUSTOS_AP_PASSWORD=99999999 cargo build ...`. Do not add `99999999` to source, `.cargo/config.toml`, `sdkconfig.defaults`, or the public workflow. The public CI artifact continues to use the separate, clearly marked `ci-only-not-a-device-credential` sentinel and is not a production credential.

The trust boundary is deliberately narrow and must not be overstated: the pairing PIN **is** the WPA2 AP password, so a management session grants exactly the authority a client already had by associating with the AP. The session cookie adds drive-by/CSRF protection and a 30-minute lifetime, not privilege separation from an associated peer, and the PIN travels as a plain-text HTTP body once. The per-boot token printed on UART is a static bearer secret for the lifetime of that boot: `POST /api/auth/disconnect` revokes the session only, never the token; a reboot is what rotates it. Any change that needs real separation between "can join the AP" and "can manage the device" requires a distinct pairing secret, which is not implemented.

These controls do not provide transport encryption: the dashboard and API use plain HTTP, so credentials and management-token traffic on the AP are not encrypted in transit. Wi-Fi credentials are stored in a single NVS blob but NVS encryption is not enabled; physical flash access can expose them. Do not treat this configuration as suitable for production or an untrusted environment.

The dashboard's telemetry polling can be paused manually and is paused during Wi-Fi scan/connect operations to avoid overlapping requests. Request timeouts are client-side bounds; a browser `Failed to fetch` indicates a network/transport failure and is not evidence of an HTTP authorization response. The countdown is local UI bookkeeping and may be invalidated early if another client pairs, so the server response remains authoritative.

Unit tests for pure logic (limits, hex/session encoding, the NVS credential blob, cookie parsing) live in `src/protocol.rs` and run in CI on the host build via `rustc --test src/protocol.rs`; they do not need a board. Anything that touches ESP-IDF stays untested by CI and must be verified on hardware.

The terminal is not a shell. Its allowlist is read-only except for `reboot confirm`, which schedules a reboot; it does not expose arbitrary commands, GPIO writes, or bus probing. Device diagnostics are read-only and do not scan hardware buses.

## Phase 3 architecture guardrails

Current boundaries: STA/APSTA connection and one saved credential profile are available only in the `wifi-sta` build; connection attempts retain the AP fallback. Multi-profile management and a user-facing auto-reconnect toggle are not implemented. mDNS discovery (`rustos.local` and `/api/discovery`), OTA slot inspection/update, and host-backed plugin protocol endpoints are not implemented; do not infer readiness from the architecture guidance below. Host-backed plugins must remain on the companion host: any future ESP32 bridge must accept only bounded, allowlisted JSON/NDJSON primitives and never load raw plugin binaries. OTA work remains constrained to ESP-IDF's existing `ota_0`/`ota_1` slots with SHA-256 verification and rollback metadata; it must not reuse the HTTP pairing body or session budget. BLE stays preflight-only with `503` scan/advertise responses until NimBLE is linked and coexistence is tested.

## Default and Phase 2 CI images

CI uploads two different merged images. `esp32-rustos-mvp-bin` contains the default-feature release `esp32_rustos_full.bin`; feature-gated routes (`/api/wifi/scan`, `/api/wifi/connect`, `/api/wifi/clear`, `/api/term*`, `/api/device`, and `/api/bt/*`) are absent and return 404. The base `/api/wifi/status` endpoint remains available. `esp32-rustos-phase2-bin` contains `esp32_rustos_phase2_test.bin`, built with `wifi-sta,terminal,device-probe,ble` from its own Rust ELF and target directory. CI uses the public `RUSTOS_AP_PASSWORD=ci-only-not-a-device-credential` sentinel for this test image only. Never deploy that image; rebuild with a private password in a trusted environment.

Both merged images are independently checked against the generated partition table and their own Rust ELF-derived app at `0x20000`, with bootloader/table layout validated at `0x1000` and `0x8000`. Only after the default artifact is uploaded does CI start the separate Phase 2 build, preventing its failure from discarding the default artifact. A fully successful workflow uploads both artifacts. The final `always()` cleanup removes `target`, `target-phase2`, `.embuild`, merged/test images, and temporary evidence from the job workspace—even after a failed build—and reports remaining runner disk space; it does not remove `/home/esp/.rustup` or `/home/esp/.cargo`.

After all HTTP handlers register successfully, UART logs report which feature-gated route groups are active or absent. On the Phase 2 image, the Wi-Fi, terminal, and device routes require the per-boot token where applicable. BLE remains preflight-only: `/api/bt/scan` and `/api/bt/advertise` return HTTP 503; neither scan nor advertising is implemented.

## Forensic conclusion: why `app_main()` returned

The boot log alone does **not** identify a linker-symbol winner: `Returned from app_main()` proves that the function selected by the ESP-IDF main task returned, but not which object supplied it. A correct image containing this repository's `app_main()` cannot return normally because it enters `firmware_main() -> !` and loops after startup errors.

The critical release-pipeline defect is that the previous workflow merged every image listed in ESP-IDF's generated `flasher_args.json`. That manifest belongs to the native CMake project generated by `esp-idf-sys`; its app image is not the final Cargo-linked Rust executable. The `Project name: libespidf` boot banner is consistent with flashing that native build app instead of the Rust ELF. The prior CI inspected symbols in `target/.../release/rust-os-mvp` but did not prove those ELF bytes were what it merged and flashed. Thus an ELF with a Rust `app_main` could pass symbol checks while a different app image was placed in the merged binary. This diagnosis is strongly supported by the build architecture and log, but final proof requires the failed run's old merged binary/map file, which was not supplied.

The updated workflow deliberately uses the Cargo-linked Rust ELF as the app input: `esptool elf2image` derives `rust-os-mvp-app.bin`, while the ESP-IDF manifest is used only for bootloader, partition table, and optional OTA metadata. It asserts the app offset and byte-for-byte inclusion in the merged image. CI also checks one strong `T app_main` in the Rust ELF and archives `nm`, `objdump`, `readelf`, constructors, dependency feature graph, and hashes. The resulting raw merged image has a gap at address `0x0`; standard ESP32 bootloader starts at `0x1000`, Rust app starts at `0x20000`. Therefore a requirement for `0xE9` at raw-image byte 0 is incorrect; enforce `0xE9` at flash addresses `0x1000` and `0x20000` instead.

## Decision matrix

| File | Decision | Reason |
|---|---|---|
| `Cargo.toml` | Keep / harden | Keep compatible ESP-IDF stack; `default-features=false`, `std` only on `esp-idf-sys`, `lto=false`, `strip=none` while boot investigation is active. |
| `Cargo.lock` | Keep | Locked dependency truth for reproducible CI. |
| `.cargo/config.toml` | Refactor | Keep Xtensa target and ldproxy; stage `partitions.csv` via documented `ESP_IDF_GLOB_*`, not depth-dependent relative paths. |
| `build.rs` | Keep / guard | Verify inputs and track config changes; ESP-IDF environment setup remains owned by `esp-idf-sys`/`embuild`. |
| `sdkconfig.defaults` | Refactor | Keep ESP32, 4 MB DIO/40 MHz, table offset `0x8000`, 16 KiB main stack; use staged CSV basename. |
| `partitions.csv` | Keep | Keep NVS/otadata/OTA0/OTA1/storage/coredump addresses, especially `ota_0=0x20000`. |
| `src/main.rs` | Refactor | Keep one explicit `app_main`, ROM first-byte diagnostics, panic hook, no-return lifecycle. |
| `src/sys_stats.rs` | Keep / harden | Keep 32-bit-safe atomics and only known ESP-IDF APIs; no `AtomicI64` or unavailable chip-info API. |
| `src/wifi.rs` | Keep | Preserve AP SSID/address, explicit netif/DHCP, ownership of NVS/event loop/netif/Wi-Fi. |
| `src/web_server.rs` | Keep | Keep limits/routes and body check on reboot; retry at boot orchestration. |
| `src/web_ui.rs` | Keep | UI remains embedded/offline; unrelated redesign rejected. |
| `.github/workflows/build-esp32.yml` | Replace release logic | Keep image/container and build target; do not merge native CMake app as Rust app. Enforce ELF-symbol and payload gates. |
| `README.md` | Replace stale flash guidance | Document ELF-vs-native-app distinction, offsets, AP/reboot security, and evidence needed. |

## Rejected hypotheses / recurring errors

- **“`binstart` alone explains the returned app_main.”** Rejected as proven root cause. ESP-IDF `esp-idf-sys 0.36.1` source shows its `binstart` shim calls the compiler-generated C `main`; but the current lock disables default features and `main.rs` defines `app_main` directly. A returned-function log alone cannot prove a duplicate. CI must inspect symbol binding (`T` vs weak `W`) and the actual app bytes.
- **“LTO/strip definitely removed startup.”** Rejected as evidenced cause. Current main branch already uses `lto=false`, `strip="none"`; the reported e7ce4b7 image still fails. We retain these conservative settings during proof, but they are not the identified image-provenance defect.
- **“Raise main task stack or UART log level fixes the absent AP.”** Rejected as a root-cause fix. The ROM marker and diagnostics are useful to localize execution, but they cannot repair flashing the wrong app payload.
- **`AtomicI64` on Xtensa.** Invalid hypothesis/API: 32-bit Xtensa does not promise 64-bit atomic operations; source uses `AtomicU32`/`AtomicBool` and wrapping arithmetic.
- **`esp_chip_info` binding.** Rejected; current bindings omit it in this build configuration. Stats report revision as `null` rather than calling an unverified FFI.
- **Partition CSV relative depth.** Rejected as robust. The prior six-parent path can break when the generated target directory layout changes. The documented `ESP_IDF_GLOB_PARTITIONS_*` copy into the IDF generated project makes the basename stable.
- **`0xE9` at merged byte `0x0`.** Rejected: bootloader flash address is `0x1000`; raw image padding from address zero is not executable image header. Validate the two real image positions.
- **OTA blank data file.** If ESP-IDF omits the all-`0xff` `ota_data_initial.bin`, leave the region erased. With no factory partition, ESP-IDF bootloader selects `ota_0`; app offset remains `0x20000`.

## Build and CI outputs

CI container: `espressif/idf-rust:esp32_latest`, `--user root`, sources `/home/esp/export-esp.sh`, pins ESP-IDF `v5.2.2`, and runs:

```sh
cargo +esp build --release --locked --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

The CI gate rejects `binstart`, requires exactly one strong global `app_main` in each Rust ELF, derives each app image from its corresponding ELF, and independently verifies its merged image and partition-table bytes. The default artifact uses `target`; the opt-in test firmware uses `target-phase2` and a CI-only WPA2 password sentinel. CI uploads `esp32-rustos-mvp-bin` and `esp32-rustos-phase2-bin` separately. After upload attempts, it cleans generated workspace files and reports disk space without touching `/home/esp/.rustup` or `/home/esp/.cargo`. CI success and hardware boot are separate acceptance gates.

## Flash runbook (115200 baud)

Download the workflow artifact. Confirm checksum first:

```sh
sha256sum -c esp32_rustos_full.bin.sha256
```

Erase and write the merged raw image from offset zero (this clears NVS/config):

```sh
python3 -m esptool --chip esp32 --port /dev/ttyUSB0 erase_flash
python3 -m esptool --chip esp32 --port /dev/ttyUSB0 --baud 460800 \
  write_flash --flash_mode dio --flash_freq 40m --flash_size 4MB \
  0x0 esp32_rustos_full.bin
```

ESP Flash Download Tool: chip ESP32, DIO, 40 MHz, 4 MB; select merged image at address `0x0`. Do not flash the merged image at `0x1000`. For source/ELF flashing, use the Cargo/espflash project flow, not the merged raw artifact:

```sh
cargo espflash flash --release --monitor --port /dev/ttyUSB0
```

Serial 115200 should show, in order, `[Rust-OS] app_main entered`, `[BOOT] reset_reason=...`, `[BOOT] link_patches`, numbered startup stages, `AP active: SSID=ESP32-RustOS IP=192.168.4.1`, then HTTP dashboard status. If `[Rust-OS] app_main entered` is absent while IDF says app_main returned, retain the flash readback and compare it to the artifact; the CI symbol report alone cannot establish which bytes reached the board.

Connect to `ESP32-RustOS`; test `/`, `/api/stats`, and `/api/health`. On the default open setup AP, management mutations (including reboot) are disabled. With a compile-time WPA2 AP password, `POST /api/reboot` additionally requires same-origin `Host`/`Origin` headers and exact body `REBOOT`; it is still not strong authentication.

## Verification boundary

The GitHub Actions build verifies the Xtensa default release, Rust ELF entry-point and merged-image layout, artifact checksum, and opt-in feature compile. It does not substitute for flashing the image to an ESP32 and checking the 115200-baud startup log, AP broadcast, HTTP endpoints, or runtime heap. BLE remains preflight-only until a NimBLE host is linked and tested on hardware.
