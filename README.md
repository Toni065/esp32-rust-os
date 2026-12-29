# Rust-OS MVP — ESP32 DevKit V1 / ESP-IDF 5.2.2

Wi-Fi AP firmware for ESP32-WROOM-32: hotspot `ESP32-RustOS` at `192.168.4.1`, an offline embedded dashboard, and JSON health/stat endpoints. Target is `xtensa-esp32-espidf`, 4 MB flash, DIO 40 MHz. The device comes up once as `sta + softAP` and keeps that mode for the whole boot, so scanning and connecting to another network never tears the hotspot down under the browser. The dashboard is protected by a login; the AP PSK is optional (open by default) and is a separate, radio-level lock.

## Dashboard login and management security

Open the dashboard at `http://192.168.4.1` and sign in with the owner name and password. The defaults requested for this device are **`Hertod`** / **`Tekos065`**; both are compiled in as public defaults, so rebuild with `RUSTOS_OWNER` and `RUSTOS_PASSWORD` before the device leaves the bench:

```sh
RUSTOS_OWNER='<owner>' RUSTOS_PASSWORD='<8-63 characters>' cargo +esp build --release --locked \
  --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort --features wifi-sta,terminal,device-probe,ble
```

There is **no pairing token and no PIN**. A UART-printed token was useless in practice: the device is managed from a phone across the room, where nobody can read a serial console. Login is a `POST /api/auth/login` with a JSON body `{"owner": "...", "password": "..."}`; a correct pair creates a 30-minute `HttpOnly; SameSite=Strict` session cookie (`rustos_session`), and `POST /api/auth/logout` revokes it. Five consecutive failures lock sign-in for 60 seconds. `GET /api/auth/status` is public and returns only non-secrets (whether a session exists, whether the AP is open, whether the credentials are the compiled-in defaults) — never the password.

Session routes require `Host: 192.168.4.1` (or `:80`) and a same-AP `Origin` when the browser sends one, so the management surface does not answer on a foreign host. `REBOOT`, `CLEAR` and `CONNECT` keep their explicit confirmation bodies, and every mutating endpoint keeps its own 500 ms cooldown slot. Those are rate and CSRF safeguards, not authentication.

The trust boundary stays narrow: anyone who can join the AP **and** know the owner/password can manage the device, and the login travelling over plain HTTP gives no transport encryption. Wi-Fi credentials are stored in one unencrypted NVS blob. Do not reuse a password from another service, and do not treat this as production-grade access control.

### Hotspot survival during scan and connect

Earlier firmware reconfigured the driver for every scan (`ap` → `sta+softAP`) and restored it afterwards, and the connect path could `stop()` the radio. Each switch deauthenticated the client whose HTTP request was still in flight, which produced exactly this on the console and on the phone:

```text
wifi:mode : sta + softAP
station <mac> leave, AID = 1
wifi:mode : softAP
httpd_sock_err: error in send : 104
ESP_ERR_HTTPD_RESP_SEND
```

The dashboard vanished, the hotspot looked dead, scans never returned, and the client had to rejoin. The fix removes the cause instead of retrying:

- The driver is configured as `Configuration::Mixed(_, ap)` before the single `start()` and never changes mode again, so no scan or connect can stop the radio.
- `GET /api/wifi/scan` runs `scan_n::<16>()` on that live driver and changes nothing.
- `POST /api/wifi/connect` validates the request, stores the profile, applies only the STA half, calls `connect()` and answers `202` **before** the link comes up. Later `/api/wifi/status` polls finish the attempt (a successful connect clears it, a 45 s timeout resets the STA half). Answering first matters because a single ESP32 radio forces the softAP onto the STA channel: a successful connect can drop the requesting phone for a second or two, and a reply that is still queued when that happens would be lost exactly as before. The dashboard polls instead of awaiting, tolerates the brief disconnection, and never reloads the page.

What is still true, and cannot be designed away on one radio: joining a network on another channel moves the hotspot to that channel and briefly deauthenticates its clients. The dashboard recovers on its own; a device that must never move should stay off the STA network.

### Device log without a serial cable

`GET /api/events` returns a 24-entry ring of boot/mode/scan/connect/login events held in RAM (times are milliseconds since boot; the ring is volatile and wraps). The dashboard's **Log** tab and the terminal's `events` command read it. This replaces the serial monitor for the "what happened while I was not looking" question; UART output still exists for flashing and panic forensics.

### Bluetooth

`GET /api/bt/status` reports the honest state and `POST /api/bt/power` accepts `{"enabled": true|false}`. `esp-idf-svc` 0.50 exposes no NimBLE host API, so no host is linked: switching the radio **on** records the attempt, answers `503` with the blocker, and the UI switch falls back to off. Switching it off succeeds. The endpoint is a real state change with an honest refusal, not a decorative button and not a fake success.

### Terminal

The terminal tab is a full console view with a button palette for every allowlisted command. It is not a shell: `help`, `status`, `heap`, `wifi`, `netif`, `gpio`, `bt`, `events` are read-only, and only `reboot confirm` (guarded by a typed `REBOOT` confirmation) changes state. It does not expose arbitrary commands, GPIO writes, or bus probing. Device diagnostics are read-only and do not scan hardware buses.

Unit tests for pure logic (limits, hex/session encoding, JSON escaping, the NVS credential blob, cookie parsing) live in `src/protocol.rs` and run in CI on the host build via `rustc --test src/protocol.rs`; they do not need a board. Anything that touches ESP-IDF stays untested by CI and must be verified on hardware.

## Phase 3 architecture guardrails

Current boundaries: STA connection and one saved credential profile are available only in the `wifi-sta` build; the device always runs APSTA, so a failed or timed-out connect resets the STA half and the hotspot keeps serving. There is no AP-only fallback anymore because there is no mode switch to fall back from. Multi-profile management and a user-facing auto-reconnect toggle are not implemented. mDNS discovery (`rustos.local` and `/api/discovery`), OTA slot inspection/update, and host-backed plugin protocol endpoints are not implemented; do not infer readiness from the architecture guidance below. Host-backed plugins must remain on the companion host: any future ESP32 bridge must accept only bounded, allowlisted JSON/NDJSON primitives and never load raw plugin binaries. OTA work remains constrained to ESP-IDF's existing `ota_0`/`ota_1` slots with SHA-256 verification and rollback metadata; it must not reuse the dashboard login body or the session budget. BLE stays preflight-only: `/api/bt/power` answers `503` while no NimBLE host is linked, and coexistence stays untested until one is.

## Local build prerequisites

`cargo` alone is not enough; nothing below is installed by this repository:

```sh
cargo install espup --locked && espup install   # installs the `esp` toolchain
. $HOME/export-esp.sh                           # IDF + Xtensa environment for this shell
cargo install cargo-espflash --locked           # flashing/monitor
```

Default image (Phase 2 routes absent; the dashboard login still applies):

```sh
cargo +esp build --release --locked --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

Local management image. The AP password is optional (an empty value means an open setup AP), the dashboard login is not; never commit either secret:

```sh
RUSTOS_OWNER='<owner>' RUSTOS_PASSWORD='<8-63 private characters>' \
RUSTOS_AP_PASSWORD='<8-63 private characters>' cargo +esp build --release --locked \
  --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort \
  --features wifi-sta,terminal,device-probe,ble
```

Host unit tests for the pure protocol logic (no board, no ESP-IDF):

```sh
rustc --edition 2021 --test src/protocol.rs -o /tmp/protocol-tests && /tmp/protocol-tests
```

## Default and Phase 2 CI images

CI uploads two different merged images. `esp32-rustos-mvp-bin` contains the default-feature release `esp32_rustos_full.bin`; feature-gated routes (`/api/wifi/scan`, `/api/wifi/connect`, `/api/wifi/disconnect`, `/api/wifi/clear`, `/api/term*`, `/api/device`, `/api/bt/status`, `/api/bt/power`) are absent and return 404. `/api/wifi/status` and `/api/events` are always present, and every management route still requires a dashboard session. `esp32-rustos-phase2-bin` contains `esp32_rustos_phase2_test.bin`, built with `wifi-sta,terminal,device-probe,ble` from its own Rust ELF and target directory. CI uses the public `RUSTOS_AP_PASSWORD=ci-only-not-a-device-credential` sentinel for this test image only. Never deploy that image; rebuild with a private password in a trusted environment.

Both merged images are independently checked against the generated partition table and their own Rust ELF-derived app at `0x20000`, with bootloader/table layout validated at `0x1000` and `0x8000`. Only after the default artifact is uploaded does CI start the separate Phase 2 build, preventing its failure from discarding the default artifact. A fully successful workflow uploads both artifacts. The final `always()` cleanup removes `target`, `target-phase2`, `.embuild`, merged/test images, and temporary evidence from the job workspace—even after a failed build—and reports remaining runner disk space; it does not remove `/home/esp/.rustup` or `/home/esp/.cargo`.

After all HTTP handlers register successfully, UART logs report which feature-gated route groups are active or absent, and the boot banner prints the login owner (never the password). BLE remains preflight-only: `/api/bt/power` returns HTTP 503 for `{"enabled": true}`; nothing is advertised or scanned.

## Forensic history

The released image once booted `libespidf`'s native CMake helper app instead of the Cargo-linked Rust ELF, so `app_main()` returned and the AP never started. The current workflow derives the app image from the Rust ELF, takes only bootloader/partition/OTA metadata from ESP-IDF's manifest, and byte-compares the merged result. The full audit — API inventory, decision matrix, evolution log, and every rejected hypothesis (binstart, LTO, `AtomicI64`, `0xE9` at offset `0`) — is in [`docs/postmortems/app-main-and-image-provenance.md`](docs/postmortems/app-main-and-image-provenance.md); the duplicate-key AP netif fix is in [`docs/postmortems/ap-netif-duplicate-key.md`](docs/postmortems/ap-netif-duplicate-key.md), and the hotspot death during scan/connect is in [`docs/postmortems/hotspot-mode-switch.md`](docs/postmortems/hotspot-mode-switch.md).

## Build and CI outputs

CI container: `espressif/idf-rust:esp32_latest`, `--user root`, sources `/home/esp/export-esp.sh`, pins ESP-IDF `v5.2.2`, and runs:

```sh
cargo +esp build --release --locked --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

The CI gate rejects `binstart`, requires exactly one strong global `app_main` in each Rust ELF, derives each app image from its corresponding ELF, and independently verifies its merged image and partition-table bytes. Both cargo builds also tee into `build-log.txt`; when the job fails, that log is uploaded as the `esp32-rustos-build-log` artifact and the first compiler errors are emitted as check annotations, because this runner's job logs are not retrievable. CI also runs `cargo fmt --all -- --check` (when the `esp` toolchain actually ships `rustfmt`; otherwise the step warns and skips, because espup toolchains do not support rustup components) and executes the pure-logic unit tests with `rustc --test src/protocol.rs`, so formatting and protocol regressions fail the build without a board. Those tests cover limits, hex/session encoding, cookie parsing and the NVS credential blob only: nothing that touches ESP-IDF is covered by CI. The default artifact uses `target`; the opt-in test firmware uses `target-phase2` and a CI-only WPA2 password sentinel. CI uploads `esp32-rustos-mvp-bin` and `esp32-rustos-phase2-bin` separately. After upload attempts, it cleans generated workspace files and reports disk space without touching `/home/esp/.rustup` or `/home/esp/.cargo`. CI success and hardware boot are separate acceptance gates.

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

Serial 115200 should show, in order, `[Rust-OS] app_main entered`, `[BOOT] reset_reason=...`, `[BOOT] link_patches`, numbered startup stages, `hotspot active: SSID=ESP32-RustOS IP=192.168.4.1 login owner=...`, then HTTP dashboard status. If `[Rust-OS] app_main entered` is absent while IDF says app_main returned, retain the flash readback and compare it to the artifact; the CI symbol report alone cannot establish which bytes reached the board.

Connect to `ESP32-RustOS`, open `http://192.168.4.1`, and sign in. Test `/api/health` (public), `/api/stats` (session), `/api/events` (session), and a Wi-Fi scan followed by a connect: the hotspot must stay associated throughout, which is the regression this release fixes. `POST /api/reboot` additionally requires same-origin `Host`/`Origin` headers and the exact body `REBOOT`; the login is still not strong authentication over plain HTTP.

## Verification boundary

The GitHub Actions build verifies the Xtensa default release, Rust ELF entry-point and merged-image layout, artifact checksum, and opt-in feature compile. It does not substitute for flashing the image to an ESP32 and checking the 115200-baud startup log, AP broadcast, HTTP endpoints, or runtime heap. BLE remains preflight-only until a NimBLE host is linked and tested on hardware.
