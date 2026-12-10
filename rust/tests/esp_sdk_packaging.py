"""Exercise ESP artifact checks with the image and partition tools in the ESP-IDF build environment."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

from esptool.bin_image import ELFSection, ESP32S2FirmwareImage, ESP32S3FirmwareImage
from esptool.cmds import FLASH_MODES

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import esp_images
from gen_esp32part import InputError, PartitionTable


class EspPackaging(unittest.TestCase):
    settings = {"flash_size": "4MB", "flash_mode": "dio", "flash_freq": "80m"}
    config = {"chip": "esp32s3", "bluetooth_backend": "esp-nimble",
              "minimum_flash_bytes": 4 * 1048576, "storage_offset": 0x200000}

    def image(self, chip=ESP32S3FirmwareImage):
        image = chip()
        image.flash_mode = FLASH_MODES["dio"]
        image.flash_size_freq = image.ROM_LOADER.parse_flash_size_arg("4MB") | image.ROM_LOADER.parse_flash_freq_arg("80m")
        image.min_rev_full, image.max_rev_full = 0, 99
        image.segments = [ELFSection(b".data", 0x3fc90000, b"firmware", 0)]
        return image.save(None)

    def test_images(self):
        data = self.image()
        revisions = (0, 99)
        esp_images.check_image(data, "esp32s3", self.settings, revisions)
        for field, other in (("flash_size", "8MB"), ("flash_mode", "qio"), ("flash_freq", "40m")):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "flash/chip configuration"):
                esp_images.check_image(data, "esp32s3", self.settings | {field: other}, revisions)
        for minimum, maximum in ((1, 99), (0, 100)):
            with self.assertRaisesRegex(ValueError, "flash/chip configuration"):
                esp_images.check_image(data, "esp32s3", self.settings, (minimum, maximum))
        with self.assertRaisesRegex(ValueError, "flash/chip configuration"):
            esp_images.check_image(self.image(ESP32S2FirmwareImage), "esp32s3", self.settings, revisions)
        for corrupt in (data.replace(b"firmware", b"FirmwarE"), data[:-1]):
            with self.assertRaisesRegex(ValueError, "checksum or digest"):
                esp_images.check_image(corrupt, "esp32s3", self.settings, revisions)

    def test_factory_partition_and_storage_boundary(self):
        rows = "phy_init,data,phy,0xf000,0x1000\nfactory,app,factory,0x10000,0x1f0000\n"
        table = PartitionTable.from_csv(rows).to_binary()
        esp_images.check_partitions(table, self.config, 0x1f0000)
        with self.assertRaisesRegex(ValueError, "overlaps storage"):
            esp_images.check_partitions(table, self.config, 0x1f0001)
        for layout in (rows.splitlines()[1],
                       rows.replace("0x1f0000", "0x200000"), rows.replace("0x1000\n", "0x1000,readonly\n")):
            with self.subTest(layout=layout), self.assertRaisesRegex(ValueError, "storage layout"):
                esp_images.check_partitions(PartitionTable.from_csv(layout).to_binary(), self.config, 100)
        reversed_table = PartitionTable.from_csv(rows)
        reversed_table.reverse()
        with self.assertRaisesRegex(ValueError, "storage layout"):
            esp_images.check_partitions(reversed_table.to_binary(), self.config, 100)
        with self.assertRaises(InputError):
            esp_images.check_partitions(table.replace(b"phy_init", b"phy_data"), self.config, 100)
        for trailing in (table[:-1], table + b"\xff", table[:-1] + b"\0"):
            with self.assertRaisesRegex(ValueError, "storage layout"):
                esp_images.check_partitions(trailing, self.config, 100)

    def test_selected_sdk_settings(self):
        sdkconfig = {"IDF_TARGET": "esp32s3", "ESP_REV_MIN_FULL": 0, "ESP_REV_MAX_FULL": 99,
                     "BT_CTRL_BLE_MAX_ACT": 10, "BT_NIMBLE_MAX_CONNECTIONS": 4, "BT_NIMBLE_MAX_BONDS": 9}
        with tempfile.TemporaryDirectory() as temp:
            sdk = Path(temp)
            (sdk / "config").mkdir()
            source = sdk / "config/sdkconfig.json"
            args = {"flash_settings": self.settings, "extra_esptool_args": {"chip": "esp32s3"}}
            (sdk / "flasher_args.json").write_text(json.dumps(args))
            source.write_text(json.dumps(sdkconfig))
            self.assertEqual(esp_images.sdk_settings(sdk, self.config), (self.settings, (0, 99)))
            with self.assertRaisesRegex(ValueError, "flash size"):
                esp_images.sdk_settings(sdk, self.config | {"minimum_flash_bytes": 8 * 1048576})
            for key in ("BT_CTRL_BLE_MAX_ACT", "BT_NIMBLE_MAX_CONNECTIONS", "BT_NIMBLE_MAX_BONDS"):
                source.write_text(json.dumps(sdkconfig | {key: sdkconfig[key] + 1}))
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, key):
                    esp_images.sdk_settings(sdk, self.config)
            source.write_text(json.dumps(sdkconfig | {"IDF_TARGET": "esp32s2"}))
            with self.assertRaisesRegex(ValueError, "target"):
                esp_images.sdk_settings(sdk, self.config)


if __name__ == "__main__":
    unittest.main()
