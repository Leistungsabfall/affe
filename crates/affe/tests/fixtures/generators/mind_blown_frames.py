#!/usr/bin/env python3
"""Prints `(byte length, FNV-1a 64 hash)` of the 16 `r'''...'''` frames of module1.py.

Usage: mind_blown_frames.py <path to module1.py>
`module1.py` is src/util/super_important_modules/module1.py of git commit 149165e. The output
is the table `PYTHON_FRAME_FINGERPRINTS` in crates/affe/src/eggs/mind_blown/tests.rs.
"""
import sys

src = open(sys.argv[1], encoding='utf-8').read()
frames = []
rest = src
while True:
    i = rest.find("r'''")
    if i < 0:
        break
    rest = rest[i + 4:]
    j = rest.find("'''")
    frames.append(rest[:j])
    rest = rest[j + 3:]


def fnv(data):
    h = 0xcbf29ce484222325
    for x in data:
        h ^= x
        h = (h * 0x100000001b3) & 0xffffffffffffffff
    return h


for f in frames:
    print(f'({len(f.encode())}, {fnv(f.encode()):#018x}),')
