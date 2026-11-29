#!/usr/bin/env python3
"""Writes made-up param.sfo fixtures for the head.bin tests."""

import os
import struct
import sys

UTF8, UTF8S, U32 = 0x0204, 0x0004, 0x0404


def sfo(entries):
    keys, data, index = b"", b"", b""
    for key, fmt, value in entries:
        if fmt == U32:
            raw, size = struct.pack("<I", value), 4
            used = 4
        else:
            raw = value.encode() + (b"\0" if fmt == UTF8 else b"")
            used = len(raw)
            size = (len(raw) + 3) // 4 * 4
            raw = raw.ljust(size, b"\0")
        index += struct.pack("<HHIII", len(keys), fmt, used, size, len(data))
        keys += key.encode() + b"\0"
        data += raw
    keys = keys.ljust((len(keys) + 3) // 4 * 4, b"\0")
    key_table = 20 + len(index)
    data_table = key_table + len(keys)
    return b"\0PSF" + struct.pack("<IIII", 0x0101, key_table, data_table, len(entries)) + index + keys + data


CASES = {
    "content_id": [("APP_VER", UTF8, "01.00"), ("CATEGORY", UTF8, "gd"),
                   ("CONTENT_ID", UTF8, "UP0000-ABCD00001_00-MADEUPFIXTURE001"),
                   ("TITLE", UTF8, "Made Up"), ("TITLE_ID", UTF8, "ABCD00001")],
    "no_content_id": [("TITLE", UTF8, "Made Up"), ("TITLE_ID", UTF8, "WXYZ12345")],
    "empty_content_id": [("CONTENT_ID", UTF8, ""), ("TITLE_ID", UTF8, "QRST00042")],
    "long_content_id": [("CONTENT_ID", UTF8, "UP0000-LONG00001_00-" + "X" * 40), ("TITLE_ID", UTF8, "LONG00001")],
    "lowercase_title": [("TITLE_ID", UTF8, "abcd00001")],
    "short_title": [("TITLE_ID", UTF8, "ABCD0001")],
    "title_not_utf8": [("ATTRIBUTE", U32, 0x8000), ("TITLE_ID", UTF8S, "ABCD00001")],
}

out = sys.argv[1]
for name, entries in CASES.items():
    with open(os.path.join(out, f"{name}.sfo"), "wb") as f:
        f.write(sfo(entries))
