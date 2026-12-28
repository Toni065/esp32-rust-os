# Forensic audit and release-overhaul log

**Audit base:** upstream `main` at `e7ce4b7b9f00e14b9da5413e2cee7f8c58a56793` (`Overhaul ESP32 app_main boot diagnostics and ELF CI`, Dec 22 2026). The audited release-pipeline changes landed on `main` through commits `9e485c4`, `570a232`, and `bf6f94f`; the CI run IDs that verified them are listed in section E.

## A. Repository and dependency truth

Inventory audited: `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `build.rs`, `partitions.csv`, `sdkconfig.defaults`, `.github/workflows/build-esp32.yml`, and every tracked Rust module: `src/main.rs`, `src/config.rs`, `src/wifi.rs`, `src/sys_stats.rs`, `src/web_server.rs`, `src/web_ui.rs`.

Current `Cargo.toml` disables default features for `esp-idf-sys` and enables `std` without `binstart`; `esp-idf-svc` has `std`/`experimental`; release profile is conservatively `lto=false`, `strip=none`, `panic=abort`. CI gates this graph against `binstart` and one strong final `app_main` symbol. Lockfile remains unchanged.

### Raw FFI and atomic inventory

| Source call/type | Use | Target compatibility/evidence boundary |
|---|---|---|
| `esp_idf_sys::link_patches()` | ESP-IDF Rust patches | Public esp-idf-sys helper, retained; called after ROM-first marker. |
| `esp_idf_sys::esp_reset_reason()` | Reset diagnostic | ESP-IDF 5.2.2 Xtensa build succeeded with this binding in the ROM diagnostics path. |
| `esp_idf_sys::esp_get_free_heap_size()` / `esp_get_minimum_free_heap_size()` | Boot/panic/live memory metrics | ESP-IDF heap APIs, u32 return. |
| `esp_idf_sys::esp_timer_get_time()` | monotonic timestamp | ESP-IDF timer API returns signed 64-bit time; immediately converted to seconds then stored only in `AtomicU32`. |
| `esp_idf_sys::wifi_sta_list_t` + `esp_wifi_ap_get_sta_list()` + `ESP_OK` | AP station count | ESP-IDF Wi-Fi AP station-list API; exact bindings compiled in the Xtensa workflow. Error maps to zero rather than panicking. |
| `esp_idf_sys::esp_restart()` | confirmed reboot endpoint | ESP-IDF restart API. |
| Manual `esp_rom_printf` declaration | earliest UART diagnostic | Declared variadic C ABI with `c_int` result; only static NUL-terminated format strings are passed. CI verifies link resolution and retains ELF section/symbol layout evidence; device UART still requires hardware. |
| `AtomicBool`, `AtomicU32` | uptime init/value | Both supported native 32-bit atomics on Xtensa LX6; no `AtomicI64` remains. `Wrapping` arithmetic handles counter wrap. |

`esp_chip_info` is absent from the source and not used; chip revision is reported as unavailable/null. No fabricated binding or raw memory layout is introduced beyond `zeroed()` for the C station list returned by IDF. The successful Xtensa workflow closes the target-binding compile check; hardware runtime behavior remains a separate gate.

## B. Entry point and image provenance

The new branch retains one strategy: `#![no_main]` plus one exported `#[no_mangle] pub extern "C" fn app_main()`. `esp-idf-sys` default features are disabled, so its `binstart` shim is not part of the feature graph. The application function prints a ROM/UART marker before logger setup and enters a `-> !` firmware loop; startup errors sleep/loop and cannot return normally.

The repository's previous CI had a provenance hole: it verified `app_main` in Cargo's `target/.../release/rust-os-mvp` ELF, but created the downloadable merged file by including all files in the generated ESP-IDF `flasher_args.json`. esp-idf-sys 0.36's native cargo driver separately builds the CMake target `libespidf.elf` to provide ESP-IDF native libraries/bindings. Its `flasher_args.json` describes that native CMake app, not the final Cargo-linked Rust ELF. The boot banner's project name `libespidf` is consistent with this mismatch. The reported image version/hash can still reflect a rebuilt helper while the released app payload is the wrong ELF.

The new CI path now:

1. runs `nm`, `objdump -t`, and `readelf -Ws` on the actual Cargo ELF;
2. requires exactly one globally defined strong `T app_main`, rejects `binstart`, and records the native helper's `app_main` separately for comparison;
3. converts the Cargo ELF using ESP-IDF-compatible `esptool elf2image`;
4. takes all non-app flash components from the one IDF flash manifest, but replaces its `0x20000` app with the image derived from the Cargo ELF;
5. validates `0xE9` at bootloader offset `0x1000` and Rust app offset `0x20000`, confirms merged app bytes equal the derived app byte-for-byte, and records SHA-256 of merged image, app image, and ELF;
6. parses the generated partition-table binary, compares every partition name/offset/size against `partitions.csv`, and byte-compares the exact table image at merged offset `0x8000`.

An ESP32 merged raw image normally has erased/pad bytes at address `0x0`; bootloader begins at `0x1000`. A requirement for `0xE9` at raw offset zero would reject a correct layout and is intentionally not used.

## C. Keep/refactor/replace/delete matrix

| File | Decision | Exact change/purpose |
|---|---|---|
| `Cargo.toml` | Keep | Preserve 0.50.1/0.36.0/0.45.0 aligned stack, no default `binstart`, conservative release optimization. |
| `Cargo.lock` | Keep | Locked inputs remain unchanged. |
| `.cargo/config.toml` | Refactor | Stage `partitions.csv` via `ESP_IDF_GLOB_PARTITIONS_*`; retain Xtensa `ldproxy` and build-std settings. |
| `build.rs` | Keep | Existing input/rerun tracking and embuild hook retained. |
| `sdkconfig.defaults` | Refactor | Replace depth-sensitive six-parent CSV reference with staged basename `partitions.csv`; preserve target/flash/table config and 16 KiB app task stack. |
| `partitions.csv` | Keep | Preserve the 4 MB layout, especially `ota_0` at `0x20000`. |
| `src/main.rs` | Refactor | Keep explicit entry point and stages; ROM marker/heap/reset line now precedes `link_patches` and logger. |
| `src/sys_stats.rs` | Keep | Keep 32-bit-safe uptime and existing IDF APIs; no `esp_chip_info`. |
| `src/wifi.rs` | Keep | Keep AP SSID/address, DHCP, owned NVS/eventloop/netif/Wi-Fi. |
| `src/web_server.rs` | Keep | Keep server limits, APIs, reboot body guard, delayed restart. |
| `src/web_ui.rs` | Keep | Avoid unrelated visual rewrite; offline embedded UI stays intact. |
| `.github/workflows/build-esp32.yml` | Replace release assembly | Keep requested CI container/toolchain/build; derive final application image from Cargo ELF instead of native CMake app. Add symbol, payload, hash, and evidence gates. |
| `README.md` | Replace stale guidance | Explain image provenance, 0x1000/0x20000 positions, AP risk, checksum/flash and UART checks. |
| `docs/postmortems/app-main-and-image-provenance.md` | Add | Record audit boundary, API inventory, decisions, evolution, and verification status. |

No unrelated UI redesign or dormant OTA/terminal implementation is added.

## D. Evolution log (hypotheses and outcomes)

### Cycle 1 — entrypoint feature toggle
- Hypothesis: re-enabling `binstart` fixes immediate return. **Rejected**: current tree already has `default-features=false`, `std`, and a direct app_main. Toggling features would create a duplicate/ambiguous strategy without explaining why correct Rust code doesn't log.
- Fix: preserve the explicit app_main and make its earliest marker ROM-direct.

### Cycle 2 — `AtomicI64`/missing `esp_chip_info`
- Hypothesis: these account for the latest image's zero logs. **Rejected for this boot symptom**; historical compile defects were already addressed upstream and are independent of an image that reaches ESP-IDF `app_main` but never prints.
- Fix: retain u32/bool atomic state; no chip-info call. Audit table now catalogs all raw bindings.

### Cycle 3 — LTO/strip/main-stack/log-level
- Hypothesis: compiler strips the Rust entrypoint. **Not established**. Reported image was built with LTO off and strip none and still exhibited the issue. Current release profile remains conservative; CI records symbol types and sections, rather than guessing from profile flags.
- Fix: fail if final Cargo ELF lacks exactly one strong `T app_main`; record `nm`/`objdump`/`readelf` evidence.

### Cycle 4 — wrong artifact source
- Hypothesis: workflow merged native ESP-IDF helper's app instead of Cargo final app. **Strongly supported, not yet proven against the old `.bin`**: esp-idf-sys native driver builds `libespidf.elf`, boot log reports project `libespidf`, and prior workflow merges CMake manifest's app after inspecting a separate Cargo ELF.
- Fix: replace only release image assembly, explicitly insert Rust ELF-derived app at partition offset `0x20000`, byte-compare merged payload, and hash inputs/output.

### Cycle 5 — brittle partition and merge offsets
- Hypothesis: six-level relative CSV path and blind manifest merge are safe. **Rejected**: path depends on target directory depth; manifest's app entry is not necessarily the Rust app. Raw merge has erased gap at zero, bootloader at `0x1000`, app at `0x20000`.
- Fix: stage CSV with documented `ESP_IDF_GLOB_*`; merge all native manifest components except replace app; assert partition CSV offset and image magic/bytes.

### Cycle 6 — partition-table byte provenance
- Hypothesis: checking only the CSV app offset leaves open whether the generated table bytes actually flashed at `0x8000` describe the same layout. **Accepted as an evidence gap.**
- Fix: parse each binary partition-table entry, compare all name/offset/size tuples with `partitions.csv`, then compare the exact ESP-IDF table bytes with the merged image at `0x8000`.

## E. Verification state and PR status

Passed locally:
- `cargo fmt -- --check`, `cargo metadata --locked --no-deps`, `git diff --check`, workflow YAML parsing, and embedded Python AST parsing.

Passed in GitHub Actions:
- Run `51063325076` on commit `9e485c4a63c689876efa664411e8fb0b5b84b53c`: Xtensa release build, no-binstart feature gate, exactly one strong Rust `T app_main`, ELF-derived app image, merged flash image, and artifact upload all succeeded.
- The Rust ELF's `app_main` was `0x400d6878`; the native helper separately contained `T app_main` at `0x400e292c`. The workflow records the latter for comparison but never uses its app payload.
- `rust-os-mvp-app.bin` was 1,048,448 bytes, began with image magic `0xE9`, and contained the ROM `app_main` marker. CI compared those app bytes with the merged image at `0x20000`; it also checked bootloader magic at `0x1000` and asserted `ota_0` at `0x20000` within the CSV partition size.
- Run `51064409475` on commit `570a232a15a650f329a1ad47e3b80f5fda7c9ddd` succeeded, including the generated partition-table binary comparison against all seven `partitions.csv` entries and exact table-byte comparison at merged offset `0x8000`.
- Downloaded artifact `esp32-rustos-mvp-bin` contains `dependency-features.txt`, `rust-os-mvp.nm.txt`, `native-libespidf-app-main.txt`, `rust-os-mvp-app.image-info.txt`, ELF section/symbol layout evidence, and merged/app/ELF checksum files. `sha256sum -c` passed for all three checksums after download.
- Run `51065205185` on commit `bf6f94f1b5bf21c9fd346ac81775bdab4e4e9d11` also succeeded. Its merged image was 1,179,520 bytes; the artifact contains the run-specific merged/app/ELF hashes and confirms Rust `T app_main` at `0x400d6878`, separately from native helper `T app_main` at `0x400e292c`.

Hardware verification boundary:
- The target board is not attached to this session. No claim is made that the image was flashed or that UART/AP/HTTP behavior was observed on physical hardware.
- Fresh erase/flash, UART at 115200 baud, AP broadcast, and `/`, `/api/stats`, `/api/health` checks in the README remain release acceptance steps.

## Decision matrix (moved here from README.md)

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

## Rejected hypotheses / recurring errors (moved here from README.md)

- **“`binstart` alone explains the returned app_main.”** Rejected as proven root cause. ESP-IDF `esp-idf-sys 0.36.1` source shows its `binstart` shim calls the compiler-generated C `main`; but the current lock disables default features and `main.rs` defines `app_main` directly. A returned-function log alone cannot prove a duplicate. CI must inspect symbol binding (`T` vs weak `W`) and the actual app bytes.
- **“LTO/strip definitely removed startup.”** Rejected as evidenced cause. Current main branch already uses `lto=false`, `strip="none"`; the reported e7ce4b7 image still fails. We retain these conservative settings during proof, but they are not the identified image-provenance defect.
- **“Raise main task stack or UART log level fixes the absent AP.”** Rejected as a root-cause fix. The ROM marker and diagnostics are useful to localize execution, but they cannot repair flashing the wrong app payload.
- **`AtomicI64` on Xtensa.** Invalid hypothesis/API: 32-bit Xtensa does not promise 64-bit atomic operations; source uses `AtomicU32`/`AtomicBool` and wrapping arithmetic.
- **`esp_chip_info` binding.** Rejected; current bindings omit it in this build configuration. Stats report revision as `null` rather than calling an unverified FFI.
- **Partition CSV relative depth.** Rejected as robust. The prior six-parent path can break when the generated target directory layout changes. The documented `ESP_IDF_GLOB_PARTITIONS_*` copy into the IDF generated project makes the basename stable.
- **`0xE9` at merged byte `0x0`.** Rejected: bootloader flash address is `0x1000`; raw image padding from address zero is not executable image header. Validate the two real image positions.
- **OTA blank data file.** If ESP-IDF omits the all-`0xff` `ota_data_initial.bin`, leave the region erased. With no factory partition, ESP-IDF bootloader selects `ota_0`; app offset remains `0x20000`.
