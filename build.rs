fn main() {
    let manifest_dir =
        std::env::var("CARGO_MANIFEST_DIR").expect("Cargo must provide CARGO_MANIFEST_DIR");
    let partitions = std::path::Path::new(&manifest_dir).join("partitions.csv");
    let sdkconfig = std::path::Path::new(&manifest_dir).join("sdkconfig.defaults");
    let ble_sdkconfig = std::path::Path::new(&manifest_dir).join("sdkconfig.defaults.ble");
    assert!(
        partitions.is_file(),
        "missing partition table: {}",
        partitions.display()
    );
    assert!(
        sdkconfig.is_file(),
        "missing sdkconfig.defaults: {}",
        sdkconfig.display()
    );
    println!("cargo:rerun-if-changed={}", partitions.display());
    println!("cargo:rerun-if-changed={}", sdkconfig.display());
    if ble_sdkconfig.exists() {
        println!("cargo:rerun-if-changed={}", ble_sdkconfig.display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        std::path::Path::new(&manifest_dir)
            .join(".cargo/config.toml")
            .display()
    );
    println!("cargo:warning=Rust-OS ESP-IDF entrypoint uses explicit app_main (binstart disabled)");
    embuild::espidf::sysenv::output();
}
