"""Check the ELF format used by the Linux host packages."""
import os
from pathlib import Path
import re
import subprocess


def check_host_elf(path):
    path = Path(path)
    size = path.stat().st_size
    error = "Expected a Linux x86-64 ELF executable with a file-backed entry point"
    result = subprocess.run(["readelf", "-Whl", "--", path], capture_output=True,
                            encoding="ascii", errors="replace", env=dict(os.environ, LC_ALL="C"))
    if result.returncode or result.stderr:
        raise ValueError(error)

    header, _, programs = result.stdout.partition("\nProgram Headers:\n")
    fields = dict(re.findall(r"^  ([^:\n]+): +(.+)$", header, re.MULTILINE))
    if (fields.get("Class") != "ELF64" or
            fields.get("Data") != "2's complement, little endian" or
            fields.get("Machine") != "Advanced Micro Devices X86-64" or
            fields.get("Type") not in ("EXEC (Executable file)", "DYN (Position-Independent Executable file)")):
        raise ValueError(error)

    entry = int(fields["Entry point address"], 16)
    executable = False
    for line in programs.split("\n\n", 1)[0].splitlines():
        columns = line.split()
        if not columns or columns[0] != "LOAD":
            continue
        offset, address, _, file_size, memory_size = (int(value, 16) for value in columns[1:6])
        if file_size > memory_size or offset + file_size > size:
            raise ValueError(error)
        if "E" in "".join(columns[6:-1]) and address <= entry < address + file_size:
            executable = True
    if not executable:
        raise ValueError(error)
