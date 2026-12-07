use std::{env, path::PathBuf, process::Command};

#[cfg(feature = "ffi")]
mod bindings;
#[path = "../../tools/bluetooth_config.rs"]
mod bluetooth_config;

const REVISION: &str = "51e11ce3692abfe31b4ee3d66cffdeb1ae1626f2";

fn main() {
    println!("cargo:rerun-if-env-changed=CORDIAL_BTSTACK_SOURCE");
    println!("cargo:rerun-if-changed=c");
    if env::var_os("CARGO_FEATURE_FFI").is_none() {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = env::var_os("CORDIAL_BTSTACK_SOURCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("../.cache/dependencies/btstack"));
    println!("cargo:rerun-if-changed={}", source.display());
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&source)
            .args(args)
            .output()
            .expect("inspect BTstack checkout");
        assert!(
            out.status.success(),
            "Fetch the pinned BTstack dependency before building"
        );
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(
        git(&["rev-parse", "HEAD"]).trim(),
        REVISION,
        "BTstack revision differs from the selected pin"
    );
    assert!(
        git(&["status", "--porcelain", "--untracked-files=all"]).is_empty(),
        "BTstack must be unmodified"
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let config = env::var_os("CORDIAL_CONFIG").map(PathBuf::from);
    bluetooth_config::generate(&output, config.as_deref()).expect("generate Bluetooth capacities");
    let generated = Command::new("python3")
        .arg("-B")
        .arg(source.join("tool/compile_gatt.py"))
        .arg("c/host.gatt")
        .arg(output.join("host.h"))
        .output()
        .expect("generate the local ATT database");
    assert!(
        generated.status.success(),
        "ATT generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    // The ATT compiler emits a private C array. Use the same bytes for the Rust owner.
    let header = std::fs::read_to_string(output.join("host.h")).expect("read local ATT database");
    let initializer = header
        .split_once("profile_data[] =")
        .expect("ATT array")
        .1
        .split_once('{')
        .expect("ATT initializer")
        .1
        .split_once('}')
        .expect("ATT end")
        .0;
    let bytes: Vec<u8> = initializer
        .lines()
        .flat_map(|line| line.split("//").next().unwrap().split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            if let Some(hex) = value.strip_prefix("0x") {
                u8::from_str_radix(hex, 16)
            } else {
                value.parse()
            }
            .expect("ATT byte")
        })
        .collect();
    std::fs::write(output.join("host.bin"), bytes).expect("write local ATT database");
    let mut build = cc::Build::new();
    let includes = [PathBuf::from("c"), output.clone(), source.join("src")];
    let classic = env::var_os("CARGO_FEATURE_CLASSIC").is_some();
    build
        .std("c11")
        .opt_level_str("s")
        .warnings(true)
        .flag("-ffunction-sections")
        .flag("-fdata-sections")
        .includes(&includes)
        .include(source.join("3rd-party/micro-ecc"))
        .include(source.join("3rd-party/rijndael"))
        .define("ENABLE_BLE", None);
    for path in [
        "3rd-party/micro-ecc/uECC.c",
        "3rd-party/rijndael/rijndael.c",
        "src/ad_parser.c",
        "src/btstack_crypto.c",
        "src/btstack_hid.c",
        "src/btstack_hid_parser.c",
        "src/btstack_linked_list.c",
        "src/btstack_memory.c",
        "src/btstack_memory_pool.c",
        "src/btstack_run_loop.c",
        "src/btstack_run_loop_base.c",
        "src/btstack_tlv.c",
        "src/btstack_util.c",
        "src/hci.c",
        "src/hci_cmd.c",
        "src/hci_dump.c",
        "src/hci_event.c",
        "src/hci_event_builder.c",
        "src/l2cap.c",
        "src/l2cap_signaling.c",
        "src/ble/att_db.c",
        "src/ble/att_dispatch.c",
        "src/ble/att_server.c",
        "src/ble/sm.c",
    ] {
        println!("cargo:rerun-if-changed={}", source.join(path).display());
        build.file(source.join(path));
    }
    let gatt = source.join("src/ble/gatt_client.c");
    let client = std::fs::read_to_string(&gatt).expect("read BTstack GATT client");
    let run_point = "static bool gatt_client_run_for_gatt_client(gatt_client_t * gatt_client){\n";
    let send_point = "    // check MTU for writes\n";
    let error_point = "            att_status = packet[4];\n            switch (att_status) {";
    assert_eq!(client.matches(run_point).count(), 1);
    assert_eq!(client.matches(send_point).count(), 1);
    assert_eq!(client.matches(error_point).count(), 1);
    let gatt_copy = output.join("gatt_client.c");
    std::fs::write(
        &gatt_copy,
        client
            .replace(run_point, concat!(include_str!("c/gatt_cache_guard.inc"), "\n",
                "static bool gatt_client_run_for_gatt_client(gatt_client_t * gatt_client){\n"))
            .replace(
                send_point,
                "    if (cordial_cancel_stale_request(gatt_client)) return false;\n\n    // check MTU for writes\n",
            )
            .replace(
                error_point,
                r#"            att_status = packet[4];
            // An unsupported Exchange MTU request leaves the fixed bearer at the default MTU.
            if (gatt_client->bearer_type == ATT_BEARER_UNENHANCED_LE &&
                gatt_client->mtu_state == SENT_MTU_EXCHANGE && size == 5u &&
                packet[1] == ATT_EXCHANGE_MTU_REQUEST && little_endian_read_16(packet, 2) == 0u &&
                att_status == ATT_ERROR_REQUEST_NOT_SUPPORTED){
                gatt_client->mtu = ATT_DEFAULT_MTU;
                gatt_client->mtu_state = MTU_EXCHANGED;
                emit_gatt_mtu_exchanged_result_event(gatt_client, gatt_client->mtu);
                gatt_client_notify_can_send_query(gatt_client);
                break;
            }
            switch (att_status) {"#,
            ),
    )
    .expect("write generated BTstack GATT client");
    println!("cargo:rerun-if-changed={}", gatt.display());
    build.include(source.join("src/ble")).file(gatt_copy);
    if classic {
        build.define("ENABLE_CLASSIC", None);
        println!(
            "cargo:rerun-if-changed={}",
            source.join("src/classic/hid_host.c").display()
        );
        for path in ["src/classic/sdp_client.c", "src/classic/sdp_util.c"] {
            println!("cargo:rerun-if-changed={}", source.join(path).display());
            build.file(source.join(path));
        }
    }
    #[cfg(feature = "ffi")]
    bindings::generate(&mut build, &output, &includes, classic);
    build.compile("cordial_btstack");
    if env::var("TARGET").unwrap().starts_with("thumb") {
        let output = build
            .get_compiler()
            .to_command()
            .arg("-print-libgcc-file-name")
            .output()
            .expect("compiler runtime path");
        assert!(output.status.success(), "locate ARM compiler runtime");
        let library = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        assert!(library.is_file(), "ARM compiler runtime missing");
        println!(
            "cargo:rustc-link-search=native={}",
            library.parent().unwrap().display()
        );
        println!("cargo:rustc-link-lib=static=gcc");
    }
}
