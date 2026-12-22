"""Stops a release whose .exe would load DLLs from the folder it is in. Usage: check_exe.py FILE

A linker that doesn't know the table in main.rs drops it without a word, so only the file itself can tell.
"""
import struct
import sys

SYSTEM32 = 0x800
LOAD_CONFIG = 10


def dependent_load_flags(exe: bytes) -> int | None:
    header = struct.unpack_from("<I", exe, 0x3C)[0]
    sections, optional_size = struct.unpack_from("<H", exe, header + 6)[0], struct.unpack_from("<H", exe, header + 20)[0]
    optional = header + 24
    table = struct.unpack_from("<I", exe, optional + 112 + LOAD_CONFIG * 8)[0]
    for i in range(sections):
        _, start, size, at = struct.unpack_from("<IIII", exe, optional + optional_size + i * 40 + 8)
        if table and start <= table < start + size:
            return struct.unpack_from("<H", exe, at + table - start + 78)[0]
    return None


if __name__ == "__main__":
    with open(sys.argv[1], "rb") as file:
        flags = dependent_load_flags(file.read())
    if flags != SYSTEM32:
        sys.exit(f"{sys.argv[1]} would load DLLs from its own folder (flags: {flags}). Not released.")
    print("Loads DLLs from Windows' own folder only.")
