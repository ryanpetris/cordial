#!/usr/bin/env python3
"""Build the selected firmware and inspect its artifacts. Never accesses hardware."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

import esp_config
import firmware_artifact as artifact
import firmware_config
import firmware_dependencies
import dependency_notices

ROOT = Path(__file__).resolve().parents[1]


def command(argv, env):
    subprocess.run(list(map(str, argv)), cwd=ROOT, env=env, check=True)


def esp_build(argv, env):
    """Build ESP firmware and locate the SDK output reported by this Cargo invocation."""
    argv = list(map(str, argv)) + ["--message-format=json-render-diagnostics"]
    messages = []
    with subprocess.Popen(argv, cwd=ROOT, env=env, stdout=subprocess.PIPE, encoding="utf-8") as process:
        for line in process.stdout:
            if line.startswith("{"):
                messages.append(line)
            else:
                print(line, end="", flush=True)
        if process.wait():
            raise subprocess.CalledProcessError(process.returncode, argv)
    outputs = []
    for line in messages:
        try:
            message = json.loads(line)
        except json.JSONDecodeError as error:
            raise ValueError("Invalid Cargo JSON message during ESP build") from error
        if (message.get("reason") == "build-script-executed"
                and "#esp-idf-sys@" in message.get("package_id", "")):
            out_dir = message.get("out_dir")
            if not isinstance(out_dir, str) or not Path(out_dir).is_absolute():
                raise ValueError("Cargo reported an invalid esp-idf-sys OUT_DIR")
            outputs.append(Path(out_dir) / "build")
    if len(outputs) != 1:
        raise ValueError("Expected one esp-idf-sys build-script-executed message from Cargo")
    return outputs[0]


def tool(name):
    found = shutil.which(name)
    if found:
        return Path(found).resolve()
    raise ValueError(f"Missing {name}; install the firmware toolchain described in docs/building.md")


def release_docs(staged):
    """Include the license, documentation, and protocol definitions with firmware releases."""
    shutil.copy2(ROOT.parent / "LICENSE", staged / "LICENSE")
    shutil.copytree(ROOT.parent / "docs", staged / "docs")
    shutil.copytree(ROOT.parent / "proto", staged / "proto")


def publish(output, populate):
    """Keep the prior complete package until its replacement passes every check."""
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f".{output.name}-", dir=output.parent) as temp:
        staged, backup = Path(temp, "package"), Path(temp, "previous")
        staged.mkdir()
        populate(staged)
        (staged / "SHA256SUMS").write_text("".join(
            f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.relative_to(staged)}\n"
            for path in sorted(staged.rglob("*")) if path.is_file()))
        if output.exists():
            output.rename(backup)
        try:
            staged.rename(output)
        except OSError:
            if backup.exists():
                backup.rename(output)
            raise


def esp_startup_frames(disassembly):
    """Bound the known Rust construction frames, including constructors not inlined into start.

    This is a regression check for large by-value startup temporaries, not a bound on the whole
    call tree. SDK calls and executor workloads also need stack measurements on hardware.
    """
    frames = {}
    selected = None
    for line in disassembly.splitlines():
        symbol = re.fullmatch(r"[0-9a-f]+ <(.+)>:", line)
        if symbol:
            name = symbol[1]
            selected = name if (name in ("cordial_esp32s3::main", "cordial_esp32s3::start")
                               or name.startswith("cordial_esp32s3::runtime::run")
                               or any(kind in name for kind in (
                                   "cordial_core::application::Application>",
                                   "cordial_core::manager::Manager as core::default::Default>",
                                   "cordial_core::forward::Forwarder as core::default::Default>",
                                   "cordial_usb::owner::Owner<"))
                               and name.endswith(("::new", "::default"))) else None
            if selected:
                frames[selected] = None
        elif selected:
            instruction = re.match(r"\s*[0-9a-f]+:\s+[0-9a-f]+\s+(\S+)\s*(.*)", line)
            if not instruction:
                continue
            opcode, operands = instruction.groups()
            if frames[selected] is None:
                entry = re.fullmatch(r"a1,\s*(0x[0-9a-f]+|[0-9]+)", operands)
                if opcode != "entry" or entry is None:
                    raise ValueError(f"Unrecognized ESP startup prologue: {selected}")
                frames[selected] = int(entry[1], 0)
            elif opcode == "movsp":
                # Xtensa extends frames beyond entry's immediate range through movsp.
                raise ValueError(f"Extended ESP startup stack frame: {selected}")
    for name in ("cordial_esp32s3::main", "cordial_esp32s3::start"):
        if name not in frames:
            raise ValueError(f"Missing ESP startup function: {name}")
    if any(size is None for size in frames.values()):
        raise ValueError("Missing ESP startup prologue")
    if frames["cordial_esp32s3::main"] > 1024 or sum(frames.values()) > 16384:
        raise ValueError(f"ESP startup stack frames exceed their budget: {frames}")
    return frames


def package(config, sdk, elf, output, name, gcc, env):
    destination = output / f"cordial-{name}"
    shutil.copy2(elf, destination.with_suffix(".elf"))
    if config["chip"] != "esp32s3":
        command([str(gcc).removesuffix("gcc") + "objcopy", "-O", "binary", elf,
                 destination.with_suffix(".bin")], env)
        binary = destination.with_suffix(".bin").read_bytes()
        uf2 = artifact.uf2(binary)
        from flash_dev import inspect_uf2
        if inspect_uf2(uf2) != artifact.manifest(config):
            raise ValueError("Linked Pico metadata differs from selected build")
        destination.with_suffix(".uf2").write_bytes(uf2)
    else:
        disassembly = subprocess.check_output(
            [str(gcc).removesuffix("gcc") + "objdump", "-dC", str(elf)], env=env, text=True)
        frames = esp_startup_frames(disassembly)
        print(f"ESP startup stack frames: {frames}", flush=True)
        python = Path(env["IDF_PYTHON_ENV_PATH"]) / "bin/python"
        command([python, ROOT / "tools/esp_images.py", env["CORDIAL_CONFIG"], config["profile"],
                 sdk, elf, destination.with_suffix(".bin")], env)
        binary = destination.with_suffix(".bin").read_bytes()
    actual = artifact.inspect(binary)
    if actual != artifact.manifest(config):
        raise ValueError("Linked artifact metadata differs from selected build")
    destination.with_suffix(".json").write_text(json.dumps(actual, indent=2) + "\n")


def build(config_path, profile, output, clippy=False):
    version = artifact.version(profile)
    config = firmware_config.load(config_path, profile)
    # All board values and the profile affect this directory, including settings
    # that don't affect physical wiring identity (backend and storage layout).
    raw = json.loads(Path(config_path).read_text(), object_pairs_hook=artifact.unique_object)
    digest = hashlib.sha256(json.dumps([raw, profile], sort_keys=True).encode()).hexdigest()[:12]
    name = f"{config['name']}-{config['bluetooth_backend']}-{config['radio_backend']}"
    directory = ROOT.parent / "target/firmware" / f"{name}-{digest}"
    generated = directory / "config"
    generated.mkdir(parents=True, exist_ok=True)
    artifact.write_text_if_changed(generated / "board.json", json.dumps(raw, sort_keys=True))
    env = dict(os.environ, CORDIAL_PYTHON=sys.executable,
               EMBASSY_USB_MAX_INTERFACE_COUNT="12", EMBASSY_USB_MAX_HANDLER_COUNT="10")
    env["CORDIAL_VERSION"] = artifact.resolve()
    temporary = ROOT.parent / "target/tmp"
    temporary.mkdir(parents=True, exist_ok=True)
    env.update(TMPDIR=str(temporary), CORDIAL_CONFIG=str(generated / "board.json"),
               CARGO_TARGET_DIR=str(directory / "cargo"))
    triple = config["target"]
    if config["bluetooth_backend"] == "btstack":
        firmware_dependencies.prepare_btstack()
    if config["chip"] == "esp32s3":
        platform = "esp32s3"
        if not all(env.get(name) for name in ("IDF_PATH", "IDF_PYTHON_ENV_PATH", "LIBCLANG_PATH")):
            raise ValueError("Activate the espup and ESP-IDF environments described in docs/building.md")
        gcc = tool("xtensa-esp32s3-elf-gcc")
        linker = tool("ldproxy")
        # esp-idf-sys reads these inputs before the platform build script runs.
        esp_config.generate_sdk(config, generated)
        env.update(MCU="esp32s3",
                   CARGO_WORKSPACE_DIR=str(ROOT / "platforms/esp32s3"),
                   ESP_IDF_SDKCONFIG=str(generated / "sdkconfig"),
                   ESP_IDF_SDKCONFIG_DEFAULTS=str(generated / "sdkconfig.defaults"),
                   CARGO_TARGET_XTENSA_ESP32S3_ESPIDF_LINKER=str(linker),
                   CARGO_TARGET_XTENSA_ESP32S3_ESPIDF_RUSTFLAGS="--cfg espidf_time64")
        features = [config["bluetooth_backend"], profile, "firmware"]
        cargo = ["cargo", "+esp"]
        extra = ["-Z", "build-std=std,panic_abort"]
    else:
        platform = "pico"
        gcc = tool("arm-none-eabi-gcc")
        # Both Pico radio backends need size optimization in the 1 MiB firmware partition.
        if config["firmware_bytes"] == 1024 * 1024:
            env["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = "z"
        features = [config["feature"], config["radio_backend"], profile, "firmware"]
        cargo, extra = ["cargo"], []
    env[f"CC_{triple.replace('-', '_').replace('.', '_')}"] = str(gcc)
    env[f"AR_{triple.replace('-', '_').replace('.', '_')}"] = str(gcc).removesuffix("gcc") + "ar"
    argv = cargo + ["clippy" if clippy else "build", "--locked", "--manifest-path",
                    ROOT / f"platforms/{platform}/Cargo.toml", "--target", triple,
                    "--release", "--no-default-features", "--features", ",".join(features)] \
            + extra + (["--", "-D", "warnings"] if clippy else [])
    sdk_build = None
    if platform == "esp32s3" and not clippy:
        sdk_build = esp_build(argv, env)
    else:
        command(argv, env)
    if clippy:
        return
    built = directory / "cargo" / triple / "release"
    elf = built / f"cordial-{platform}"
    output = Path(output).resolve() / version / name
    def populate(staging):
        package(config, sdk_build, elf, staging, name, gcc, env)
        release_docs(staging)
        sdk = Path(env["IDF_PATH"]) if platform == "esp32s3" else None
        dependency_notices.record(cargo, platform, features, triple, env, staging, sdk)
    publish(output, populate)
    print(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config", type=Path)
    parser.add_argument("--profile", choices=artifact.PROFILES, default="development")
    parser.add_argument("--output", type=Path, default=ROOT.parent / "build/firmware")
    parser.add_argument("--clippy", action="store_true")
    args = parser.parse_args()
    build(args.config.resolve(), args.profile, args.output, args.clippy)


if __name__ == "__main__":
    main()
