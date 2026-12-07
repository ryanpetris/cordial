"""Build the selected Pico SDK flash and radio archives."""
import os
from pathlib import Path
import subprocess
import sys

from firmware_config import load


def build(config_path, out, sdk, driver=""):
    config = load(config_path, "development")  # Profile does not affect radio code.
    out = Path(out).resolve()
    root = Path(__file__).resolve().parents[1]
    triple = config["target"].replace("-", "_").replace(".", "_")
    gcc = Path(os.environ[f"CC_{triple}"]).resolve()
    radio = out / "radio"
    rp2350 = config["chip"] == "rp2350"
    sdk_radio = config["radio_backend"] == "pico-sdk-cyw43"
    subprocess.run([
        "cmake", "--fresh", "-S", str(root / "platforms/pico/c"), "-B", str(radio), "-G", "Ninja",
        f"-DPICO_SDK_PATH={sdk}", f"-DPICO_CYW43_DRIVER_PATH={driver}",
        "-DPICO_BOARD=cordial", f"-DPICO_BOARD_HEADER_DIRS={out}",
        f"-DPICO_PLATFORM={'rp2350-arm-s' if rp2350 else 'rp2040'}",
        f"-DPICO_HARD_FLOAT_ABI={int(rp2350)}",
        f"-DPICO_TOOLCHAIN_PATH={gcc.parent}", "-DCMAKE_BUILD_TYPE=Release",
        f"-DCORDIAL_CONFIG_DIR={out}", f"-DCORDIAL_SDK_RADIO={int(sdk_radio)}",
    ], check=True)
    targets = ["cordial_flash"] if rp2350 else []
    if sdk_radio:
        targets.append("cordial_radio")
    subprocess.run(["cmake", "--build", str(radio), "--target", *targets, "-j", "4"], check=True)


if __name__ == "__main__":
    build(*sys.argv[1:])
