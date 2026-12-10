"""Package ESP images with the readers and writers from the active ESP-IDF SDK."""
import json
import os
from pathlib import Path
import shutil
import sys

from esptool import elf2image
from esptool.bin_image import LoadFirmwareImage
from esptool.cmds import FLASH_MODES

from bluetooth_config import limits
from esp_config import partitions_csv
from firmware_config import load

sys.path.insert(0, str(Path(os.environ["IDF_PATH"]) / "components/partition_table"))
from gen_esp32part import PartitionTable


def sdk_settings(sdk, config):
    args = json.loads((sdk / "flasher_args.json").read_text())
    settings = args["flash_settings"]
    sdkconfig = json.loads((sdk / "config/sdkconfig.json").read_text())
    if sdkconfig["IDF_TARGET"] != config["chip"] or args["extra_esptool_args"]["chip"] != config["chip"]:
        raise ValueError("ESP SDK target differs from board configuration")
    if settings["flash_size"] != f"{config['minimum_flash_bytes'] // 1048576}MB":
        raise ValueError("ESP SDK flash size differs from board configuration")
    _, ble_devices, ble_connections = limits(config)
    expected = {"BT_CTRL_BLE_MAX_ACT": ble_devices + 2}
    if config["bluetooth_backend"] == "esp-nimble":
        expected.update(BT_NIMBLE_MAX_CONNECTIONS=ble_connections, BT_NIMBLE_MAX_BONDS=ble_devices + 1)
    for key, value in expected.items():
        if sdkconfig.get(key) != value:
            raise ValueError(f"ESP Bluetooth capacity differs from board configuration: {key}")
    return settings, (sdkconfig["ESP_REV_MIN_FULL"], sdkconfig["ESP_REV_MAX_FULL"])


def check_image(data, chip, settings, revisions):
    image = LoadFirmwareImage(chip, data)
    rom = image.ROM_LOADER
    size_freq = rom.parse_flash_size_arg(settings["flash_size"]) | rom.parse_flash_freq_arg(settings["flash_freq"])
    if (image.chip_id != rom.IMAGE_CHIP_ID or (image.min_rev_full, image.max_rev_full) != revisions
            or image.flash_mode != FLASH_MODES[settings["flash_mode"]] or image.flash_size_freq != size_freq):
        raise ValueError("ESP image differs from SDK flash/chip configuration")
    if image.checksum != image.calculate_checksum() or (image.append_digest and image.stored_digest != image.calc_digest):
        raise ValueError("ESP image checksum or digest is invalid")


def check_partitions(data, config, app_size):
    table = PartitionTable.from_binary(data)
    table.verify()
    expected = PartitionTable.from_csv(partitions_csv(config))
    if data != expected.to_binary():
        raise ValueError("ESP partition table differs from selected storage layout")
    if app_size > table["factory"].size:
        raise ValueError("ESP application image overlaps storage")


def package(config, sdk, elf, output):
    chip = config["chip"]
    settings, revisions = sdk_settings(sdk, config)
    bootloader = sdk / "bootloader/bootloader.bin"
    partitions = sdk / "partition_table/partition-table.bin"
    check_image(bootloader.read_bytes(), chip, settings, revisions)
    binary = elf2image(str(elf), chip, **settings, min_rev_full=revisions[0],
                       max_rev_full=revisions[1], elf_sha256_offset=0xb0)
    check_image(binary, chip, settings, revisions)
    check_partitions(partitions.read_bytes(), config, len(binary))
    output.write_bytes(binary)
    shutil.copy2(bootloader, output.parent / "bootloader.bin")
    shutil.copy2(partitions, output.parent / "partition-table.bin")
    (output.parent / "flash.json").write_text(json.dumps({"chip": chip, "files": {
        "0x0": "bootloader.bin", "0x8000": "partition-table.bin", "0x10000": output.name}}, indent=2) + "\n")


if __name__ == "__main__":
    board, profile, sdk, elf, output = sys.argv[1:]
    package(load(Path(board), profile), Path(sdk), Path(elf), Path(output))
