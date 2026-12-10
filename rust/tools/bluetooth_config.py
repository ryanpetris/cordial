"""Read Classic, BLE device, and BLE connection limits."""
import json
from pathlib import Path


def limits(config=None):
    values = json.loads(Path(__file__).with_name("bluetooth_limits.json").read_text())
    if config is None:
        return tuple(values["rp2350"])
    chip = config.get("chip") if isinstance(config, dict) else None
    if not isinstance(chip, str):
        raise ValueError("Bluetooth configuration requires a chip string")
    if chip not in values:
        raise ValueError(f"Unsupported Bluetooth chip: {chip!r}")
    return tuple(values[chip])
