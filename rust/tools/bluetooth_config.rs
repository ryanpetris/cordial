use std::{collections::BTreeMap, error::Error, fs, path::Path};

pub fn generate(output: &Path, config: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
    println!("cargo:rerun-if-env-changed=CORDIAL_CONFIG");
    for name in ["bluetooth_config.rs", "bluetooth_limits.json"] {
        println!("cargo:rerun-if-changed={}", tools.join(name).display());
    }
    let limits: BTreeMap<String, [usize; 3]> =
        serde_json::from_str(include_str!("bluetooth_limits.json"))?;
    let [classic, ble_devices, ble_connections] = match config {
        Some(path) => {
            println!("cargo:rerun-if-changed={}", path.display());
            let config: serde_json::Map<String, serde_json::Value> =
                serde_json::from_slice(&fs::read(path)?)?;
            let chip = config
                .get("chip")
                .and_then(serde_json::Value::as_str)
                .ok_or("Bluetooth configuration requires a chip string")?;
            *limits
                .get(chip)
                .ok_or_else(|| format!("Unsupported Bluetooth chip: {chip:?}"))?
        }
        None => limits["rp2350"],
    };
    let mut rust = String::new();
    let mut header = String::from("#pragma once\n");
    for (name, value) in [
        ("CLASSIC_CONNECTIONS", classic),
        ("BLE_DEVICES", ble_devices),
        ("BLE_CONNECTIONS", ble_connections),
        (
            "ACTIVE_CONNECTIONS",
            classic + ble_connections + usize::from(classic != 0),
        ),
    ] {
        rust.push_str(&format!("pub const {name}: usize = {value};\n"));
        header.push_str(&format!("#define CORDIAL_{name} {value}\n"));
    }
    fs::write(output.join("bluetooth.rs"), rust)?;
    fs::write(output.join("cordial_bluetooth.h"), header)?;
    Ok(())
}
