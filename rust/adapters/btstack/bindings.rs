use bindgen::callbacks::{EnumVariantCustomBehavior, EnumVariantValue, ParseCallbacks};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};

const COMMON_LAYOUTS: &[&str] = &[
    "ad_context",
    "att_connection",
    "btstack_chipset_t",
    "btstack_control_t",
    "btstack_context_callback_registration_t",
    "btstack_linked_list_iterator_t",
    "btstack_linked_item",
    "btstack_packet_callback_registration_t",
    "btstack_run_loop",
    "btstack_timer_source",
    "btstack_tlv_t",
    "gatt_client_characteristic_descriptor_t",
    "gatt_client_characteristic_t",
    "gatt_client_notification_t",
    "gatt_client_service_t",
    "hci_cmd_t",
    "hci_connection_t",
    "hci_transport_t",
    "sm_connection",
];
const CLASSIC_LAYOUTS: &[&str] = &[
    "btstack_link_key_db_t",
    "btstack_link_key_iterator_t",
    "hid_host_connection_t",
];

#[derive(Debug)]
struct EnumVariants(BTreeSet<&'static str>);

impl ParseCallbacks for EnumVariants {
    fn enum_variant_behavior(
        &self,
        _enum_name: Option<&str>,
        name: &str,
        _value: EnumVariantValue,
    ) -> Option<EnumVariantCustomBehavior> {
        // Shared enums include values for features that are not compiled.
        (!self.0.contains(name)).then_some(EnumVariantCustomBehavior::Hide)
    }
}

pub fn generate(build: &mut cc::Build, out: &Path, includes: &[PathBuf], classic: bool) {
    for file in ["bindings.h", "bindings-common.txt", "bindings-classic.txt"] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=LIBCLANG_PATH");

    let target = env::var("TARGET").expect("Cargo target");
    let (clang_target, target_flags, short_enums) = match target.as_str() {
        "thumbv6m-none-eabi" => (
            "thumbv6m-none-eabi",
            &["-mthumb", "-march=armv6s-m", "-mfloat-abi=soft"][..],
            true,
        ),
        "thumbv8m.main-none-eabihf" => (
            "thumbv8m.main-none-eabihf",
            &[
                "-mthumb",
                "-march=armv8-m.main",
                "-mfpu=fpv5-sp-d16",
                "-mfloat-abi=hard",
            ][..],
            true,
        ),
        "xtensa-esp32s3-espidf" => ("xtensa-none-elf", &["-mcpu=esp32s3"][..], false),
        _ => (target.as_str(), &[][..], false),
    };
    let enum_flag = if short_enums {
        "-fshort-enums"
    } else {
        "-fno-short-enums"
    };
    build.flag(enum_flag);

    let wrappers = out.join("btstack_wrappers.c");
    let mut builder = bindgen::Builder::default()
        .header(concat!(env!("CARGO_MANIFEST_DIR"), "/bindings.h"))
        .clang_args(["-std=c11", "-DENABLE_BLE", enum_flag])
        .clang_arg(format!("--target={clang_target}"))
        .clang_args(target_flags)
        .clang_args(includes.iter().map(|p| format!("-I{}", p.display())))
        .use_core()
        .prepend_enum_name(false)
        .generate_comments(false)
        .formatter(bindgen::Formatter::None)
        .wrap_static_fns(true)
        .wrap_static_fns_path(&wrappers)
        .parse_callbacks(Box::new(
            bindgen::CargoCallbacks::new().rerun_on_header_files(false),
        ));
    if !target_flags.is_empty() {
        build.flag("-funsigned-char");
        let sysroot = build
            .get_compiler()
            .to_command()
            .arg("-print-sysroot")
            .output()
            .expect("query target C compiler sysroot");
        assert!(sysroot.status.success(), "query target C compiler sysroot");
        let sysroot = std::str::from_utf8(&sysroot.stdout)
            .expect("UTF-8 sysroot")
            .trim();
        if !sysroot.is_empty() {
            builder = builder.clang_arg(format!("--sysroot={sysroot}"));
        }
        builder = builder
            .detect_include_paths(false)
            .clang_args(["-funsigned-char", "-nostdlibinc", "-isystem"])
            .clang_arg(
                newlib_include(build)
                    .to_str()
                    .expect("UTF-8 newlib include path"),
            );
    }
    if classic {
        builder = builder.clang_arg("-DENABLE_CLASSIC");
    }
    let items = include_str!("bindings-common.txt");
    let classic_items = if classic {
        include_str!("bindings-classic.txt")
    } else {
        ""
    };
    let items: BTreeSet<_> = items
        .split_whitespace()
        .chain(classic_items.split_whitespace())
        .collect();
    for name in &items {
        builder = builder.allowlist_item(*name);
    }
    let generated = builder
        .parse_callbacks(Box::new(EnumVariants(items)))
        .generate()
        .expect("generate BTstack bindings with libclang")
        .to_string();
    // Bindgen 0.70 emits pre-2024 extern blocks.
    fs::write(
        out.join("btstack_sys.rs"),
        generated.replace("extern \"C\" {", "unsafe extern \"C\" {"),
    )
    .expect("write BTstack bindings");

    let checks = layout_checks(&generated, classic);
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&wrappers)
        .expect("open generated BTstack wrappers");
    writeln!(file, "\n#include <stddef.h>\n{checks}").expect("write BTstack layout checks");
    build.file(wrappers);
}

fn newlib_include(build: &cc::Build) -> PathBuf {
    let output = build
        .get_compiler()
        .to_command()
        .env("LC_ALL", "C")
        .args(["-E", "-v", "-x", "c", "-"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("query target C compiler include paths");
    assert!(
        output.status.success(),
        "query target C compiler include paths"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    stderr
        .lines()
        .skip_while(|line| *line != "#include <...> search starts here:")
        .skip(1)
        .take_while(|line| *line != "End of search list.")
        .map(|line| PathBuf::from(line.trim()))
        .find(|path| path.join("newlib.h").is_file())
        .expect("find newlib headers in the target C compiler include paths")
}

fn layout_checks(generated: &str, classic: bool) -> String {
    use std::fmt::Write;
    let mut needed: BTreeSet<_> = COMMON_LAYOUTS.iter().copied().collect();
    if classic {
        needed.extend(CLASSIC_LAYOUTS);
    }
    let mut checks = String::new();

    // Bindgen checks Rust against Clang in const assertions. Check those same
    // sizes, alignments, and field offsets against the compiler used for BTstack.
    for statement in generated.split(';') {
        let Some((prefix, expression)) = statement.rsplit_once('"') else {
            continue;
        };
        let Some((_, label)) = prefix.rsplit_once('"') else {
            continue;
        };
        let (name, field, kind) = if let Some(name) = label.strip_prefix("Size of ") {
            (name, None, "sizeof")
        } else if let Some(name) = label.strip_prefix("Alignment of ") {
            (name, None, "_Alignof")
        } else if let Some(location) = label.strip_prefix("Offset of field: ") {
            let (name, field) = location.split_once("::").expect("bindgen field name");
            (name, Some(field), "offsetof")
        } else {
            continue;
        };
        if !COMMON_LAYOUTS.contains(&name) && !(classic && CLASSIC_LAYOUTS.contains(&name)) {
            continue;
        }
        let expected: usize = expression
            .rsplit_once('-')
            .expect("bindgen layout expression")
            .1
            .trim()
            .strip_suffix("usize]")
            .expect("bindgen layout assertion")
            .trim()
            .parse()
            .expect("bindgen layout value");
        if kind == "sizeof" {
            needed.remove(name);
        }
        let c_type = match name {
            "ad_context"
            | "att_connection"
            | "btstack_run_loop"
            | "btstack_timer_source"
            | "sm_connection"
            | "btstack_linked_item" => {
                format!("struct {name}")
            }
            _ => name.to_owned(),
        };
        let arguments = if let Some(field) = field {
            format!("{c_type}, {}", field.trim_start_matches("r#"))
        } else {
            c_type
        };
        writeln!(
            checks,
            "_Static_assert({kind}({arguments}) == {expected}, \"{label}\");"
        )
        .unwrap();
    }
    assert!(
        needed.is_empty(),
        "missing bindgen layout assertions for {needed:?}"
    );
    checks
}
