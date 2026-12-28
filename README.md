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

## Local build prerequisites

`cargo` alone is not enough; nothing below is installed by this repository:

```sh
cargo install espup --locked && espup install   # installs the `esp` toolchain
. $HOME/export-esp.sh                           # IDF + Xtensa environment for this shell
cargo install cargo-espflash --locked           # flashing/monitor
```

Default image (Phase 2 routes absent, management locked because the AP is open):

```sh
cargo +esp build --release --locked --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

Local management-capable image (`wifi-sta` refuses to build without a private password; never commit it):

```sh
RUSTOS_AP_PASSWORD='<8-63 private characters>' cargo +esp build --release --locked \
  --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort \
  --features wifi-sta,terminal,device-probe
```

Host unit tests for the pure protocol logic (no board, no ESP-IDF):

```sh
rustc --edition 2021 --test src/protocol.rs -o /tmp/protocol-tests && /tmp/protocol-tests
```

## Default and Phase 2 CI images

CI uploads two different merged images. `esp32-rustos-mvp-bin` contains the default-feature release `esp32_rustos_full.bin`; feature-gated routes (`/api/wifi/scan`, `/api/wifi/connect`, `/api/wifi/clear`, `/api/term*`, `/api/device`, and `/api/bt/*`) are absent and return 404. The base `/api/wifi/status` endpoint remains available. `esp32-rustos-phase2-bin` contains `esp32_rustos_phase2_test.bin`, built with `wifi-sta,terminal,device-probe,ble` from its own Rust ELF and target directory. CI uses the public `RUSTOS_AP_PASSWORD=ci-only-not-a-device-credential` sentinel for this test image only. Never deploy that image; rebuild with a private password in a trusted environment.

Both merged images are independently checked against the generated partition table and their own Rust ELF-derived app at `0x20000`, with bootloader/table layout validated at `0x1000` and `0x8000`. Only after the default artifact is uploaded does CI start the separate Phase 2 build, preventing its failure from discarding the default artifact. A fully successful workflow uploads both artifacts. The final `always()` cleanup removes `target`, `target-phase2`, `.embuild`, merged/test images, and temporary evidence from the job workspace—even after a failed build—and reports remaining runner disk space; it does not remove `/home/esp/.rustup` or `/home/esp/.cargo`.

After all HTTP handlers register successfully, UART logs report which feature-gated route groups are active or absent. On the Phase 2 image, the Wi-Fi, terminal, and device routes require the per-boot token where applicable. BLE remains preflight-only: `/api/bt/scan` and `/api/bt/advertise` return HTTP 503; neither scan nor advertising is implemented.

## Forensic history

The released image once booted `libespidf`'s native CMake helper app instead of the Cargo-linked Rust ELF, so `app_main()` returned and the AP never started. The current workflow derives the app image from the Rust ELF, takes only bootloader/partition/OTA metadata from ESP-IDF's manifest, and byte-compares the merged result. The full audit — API inventory, decision matrix, evolution log, and every rejected hypothesis (binstart, LTO, `AtomicI64`, `0xE9` at offset `0`) — is in [`docs/postmortems/app-main-and-image-provenance.md`](docs/postmortems/app-main-and-image-provenance.md); the duplicate-key AP netif fix is in [`docs/postmortems/ap-netif-duplicate-key.md`](docs/postmortems/ap-netif-duplicate-key.md).

## Build and CI outputs

CI container: `espressif/idf-rust:esp32_latest`, `--user root`, sources `/home/esp/export-esp.sh`, pins ESP-IDF `v5.2.2`, and runs:

```sh
cargo +esp build --release --locked --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

The CI gate rejects `binstart`, requires exactly one strong global `app_main` in each Rust ELF, derives each app image from its corresponding ELF, and independently verifies its merged image and partition-table bytes. CI also runs `cargo fmt --all -- --check` (when the `esp` toolchain actually ships `rustfmt`; otherwise the step warns and skips, because espup toolchains do not support rustup components) and executes the pure-logic unit tests with `rustc --test src/protocol.rs`, so formatting and protocol regressions fail the build without a board. Those tests cover limits, hex/session encoding, cookie parsing and the NVS credential blob only: nothing that touches ESP-IDF is covered by CI. The default artifact uses `target`; the opt-in test firmware uses `target-phase2` and a CI-only WPA2 password sentinel. CI uploads `esp32-rustos-mvp-bin` and `esp32-rustos-phase2-bin` separately. After upload attempts, it cleans generated workspace files and reports disk space without touching `/home/esp/.rustup` or `/home/esp/.cargo`. CI success and hardware boot are separate acceptance gates.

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
