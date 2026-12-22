# Rust-OS MVP 1 — dashboard AP ESP32

MVP ini menyajikan dashboard HTML/CSS/JS yang tertanam di firmware, Wi-Fi AP `ESP32-RustOS`, dan endpoint JSON `/api/stats`. AP tidak memakai password secara default (akses terbuka; hanya gunakan untuk setup dekat perangkat). Konfigurasi berada di `src/config.rs`.

## Batas cakupan

Belum diimplementasikan: STA/router join dan auto-reconnect, penyimpanan konfigurasi Wi-Fi ke NVS, mDNS, OTA/rollback, terminal, kendali GPIO/PWM/ADC, file manager, TLS, WebSocket, dan telemetri per-core/task. Firmware tidak mengaku telah mendukung fitur tersebut. Statistik yang tersedia: waktu sejak app boot, free/minimum heap, jumlah core/revisi chip, mode AP, SSID dan alamat AP.

## Build prerequisites

Gunakan Linux/macOS, Rust stable terbaru (rustup), ESP-IDF 5.2.2, Python/esptool, CMake, Ninja, dan toolchain Xtensa yang dipasang dengan `espup`. Dependency `esp-idf-sys` membangun ESP-IDF melalui `embuild`; konfigurasi environment harus tersedia sebelum build. Instal dan aktifkan toolchain:

```sh
cargo install espup
espup install
# buka shell baru atau source file export yang ditampilkan oleh espup
rustup update stable
rustup component add rust-src
cargo install espflash
cargo install cargo-espflash
python -m pip install esptool
```

Verifikasi `rustc --version`, `xtensa-esp32-elf-gcc --version`, dan `echo $IDF_TOOLS_PATH`. Di Windows gunakan WSL2.

## Build

Dari direktori proyek setelah menyiapkan toolchain Xtensa dan ESP-IDF 5.2.2:

```sh
cargo +esp build --release --locked \
  --target xtensa-esp32-espidf -Zbuild-std=std,panic_abort
```

GitHub Actions menjalankan build tersebut di image `espressif/idf-rust:esp32_latest`, lalu menggabungkan file flash sesuai manifest ESP-IDF. Artifact `esp32_rustos_full.bin` tersedia dengan nama `esp32-rustos-mvp-bin` setelah workflow berhasil.

## Runtime endpoints

- `GET http://192.168.4.1/` — dashboard embedded.
- `GET http://192.168.4.1/api/stats` — telemetry JSON.
- `GET http://192.168.4.1/api/health` — health JSON.
- `POST http://192.168.4.1/api/reboot` dengan body persis `REBOOT` — memulai reboot 700 ms kemudian.

AP bersifat terbuka secara default. Endpoint reboot **bukan autentikasi kuat**; siapa pun yang dapat menjangkau AP dapat mengirim permintaan reboot. Jangan menganggapnya sebagai kontroller produksi, jangan pasang perangkat pada jaringan tidak tepercaya, dan hanya gunakan untuk setup lokal.

## Flash

Cara termudah (membangun dan flash app, termasuk tabel partisi/bootloader yang dikelola build ESP-IDF):

```sh
cargo espflash flash --release --monitor
```

Atau `espflash flash --monitor target/xtensa-esp32-espidf/release/rust-os-mvp` setelah memastikan file tersebut merupakan ELF hasil build dan board terdeteksi. Gunakan kabel USB data, pilih port yang benar (`--port /dev/ttyUSB0` atau `COMx`). Dashboard: sambung ke AP, lalu buka `http://192.168.4.1`; JSON: `http://192.168.4.1/api/stats`.

## Partisi / file bin

`partitions.csv` menggunakan alamat absolut sesuai layout yang diminta: partition table `0x8000`, bootloader standar ESP-IDF `0x1000`, `ota_data_initial.bin` di `0xe000`, app di `0x20000`. App MVP ini tidak mengaktifkan OTA walaupun tabel menyediakan dua slot. Filesystem `storage` dibuat sebagai partisi SPIFFS; tidak dipasang atau dipakai oleh aplikasi ini. File `.bin` bootloader, tabel partisi, OTA data dan app diciptakan oleh build ESP-IDF, di direktori `target/xtensa-esp32-espidf/release/build/esp-idf-sys-*/out/` (nama subdirektori bergantung versi crate/IDF). Temukan berkas yang dihasilkan:

```sh
find target/xtensa-esp32-espidf/release/build -type f \
  \( -name bootloader.bin -o -name partition-table.bin -o -name ota_data_initial.bin -o -name '*.bin' \)
```

Jangan menamai ulang secara membabi buta: periksa output build dan cocokkan offset/tabel partisi. Bila keempat berkas tersedia, salin dengan nama konsisten lalu gabungkan (contoh nilai port/paths perlu disesuaikan dengan path hasil build):

```sh
cp /path/to/bootloader.bin bootloader.bin
cp /path/to/partition-table.bin partition-table.bin
cp /path/to/ota_data_initial.bin ota_data_initial.bin
cp /path/to/rustos.bin firmware.bin
python -m esptool --chip esp32 merge_bin -o esp32_rustos_full.bin \
  --flash_mode dio --flash_freq 40m --flash_size 4MB \
  0x1000 bootloader.bin 0x8000 partition-table.bin \
  0xe000 ota_data_initial.bin 0x20000 firmware.bin
```

Tidak ada `littlefs.bin` untuk MVP ini: partisi disetel `spiffs` dan belum dipakai. Flash gabungan dari nol (PERHATIAN: menghapus seluruh flash dan data NVS):

```sh
python -m esptool --chip esp32 --port /dev/ttyUSB0 erase_flash
python -m esptool --chip esp32 --port /dev/ttyUSB0 write_flash 0x0 esp32_rustos_full.bin
```

Sebaiknya gunakan `cargo espflash flash --release --monitor` untuk flashing awal; itu menghindari penggunaan nama/lokasi artifak yang salah. Build kustom ESP-IDF mungkin mengeluarkan tabel partisi dengan nama/path berbeda.
