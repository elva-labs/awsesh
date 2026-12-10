#!/usr/bin/env python3
import argparse
import os
import re
import subprocess
from pathlib import Path


MACHINES = {
    "x64": ("Advanced Micro Devices X86-64", "ld-linux-x86-64.so.2"),
    "arm64": ("AArch64", "ld-linux-aarch64.so.1"),
}
SYSTEM_LIBRARIES = {
    "libc.so.6", "libdl.so.2", "libgcc_s.so.1", "libm.so.6",
    "libpthread.so.0", "libresolv.so.2", "librt.so.1", "libutil.so.1",
}


def readelf(file, option):
    return subprocess.check_output(
        [os.environ.get("READELF", "readelf"), "--wide", option, file],
        text=True,
        env={**os.environ, "LC_ALL": "C"},
    )


def fail(file, message):
    raise SystemExit(f"{file}: {message}")


def verify_abi(architecture, files):
    machine, loader = MACHINES[architecture]
    allowed_libraries = SYSTEM_LIBRARIES | {loader} | {file.name for file in files}
    for file in files:
        header = readelf(file, "--file-header")
        for field, value in {
            "Class": "ELF64",
            "Data": "2's complement, little endian",
            "Machine": machine,
        }.items():
            if re.search(rf"^\s*{field}:\s*(.+)$", header, re.MULTILINE).group(1).strip() != value:
                fail(file, f"expected {field}: {value}")

        interpreter = re.search(
            r"Requesting program interpreter:\s*(.*?)\]", readelf(file, "--program-headers")
        )
        if interpreter and Path(interpreter[1]).name != loader:
            fail(file, f"unexpected program interpreter: {interpreter[1]}")
        libraries = set(re.findall(
            r"\(NEEDED\).*?\[(.*?)\]", readelf(file, "--dynamic")
        ))
        if libraries - allowed_libraries:
            fail(file, f"unverified dynamic dependencies: {', '.join(sorted(libraries - allowed_libraries))}")

        versions = readelf(file, "--version-info")
        requirements = versions.partition("Version needs section")[2]
        for version in re.findall(r"\bName:\s+GLIBC_(\S+)", requirements):
            if not re.fullmatch(r"\d+(?:\.\d+)+", version) or tuple(map(int, version.split("."))) > (2, 17):
                fail(file, f"requires GLIBC_{version}; maximum is GLIBC_2.17")
        print(f"{file}: {architecture}, GLIBC <= 2.17; dependencies: {', '.join(sorted(libraries)) or 'none'}")


def verify_cpu_notes(architecture, files):
    for file in files:
        notes = readelf(file, "--notes")
        if architecture == "x64" and re.search(r"ISA needed:.*?\bx86-64-v[234]\b", notes):
            fail(file, "requires an x86-64 ISA level above baseline")
        print(f"{file}: no GNU property declares a higher CPU baseline")


parser = argparse.ArgumentParser(description="Check the Linux GNU release ABI or CPU property notes.")
parser.add_argument("check", choices=["abi", "cpu-notes"])
parser.add_argument("architecture", choices=MACHINES)
parser.add_argument("files", nargs="+", type=Path, help="Artifact and any bundled ELF dependencies")
arguments = parser.parse_args()
check = verify_abi if arguments.check == "abi" else verify_cpu_notes
check(arguments.architecture, arguments.files)
