#!/usr/bin/env python3
"""Reference driver for the Rust Sunfish port: runs the REAL Python sunfish.py.

Usage:
    sunfish_ref.py <path to sunfish.py> < ../sunfish_golden_input.txt > ../sunfish_golden.txt

`sunfish.py` is src/util/super_important_modules/sunfish.py of git commit 149165e.
One input line is one position: `<depth> game <moves>` (long-algebraic moves from the initial
position) or `<depth> fen <board as hex> <score> <wc0> <wc1> <bc0> <bc1> <ep> <kp>`. The output is one
line per iterative-deepening step: `<line index> <depth> <move or -> <score> <nodes>`.
"""
import sys, importlib.util
spec = importlib.util.spec_from_file_location('sunfish', sys.argv[1])
sunfish = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sunfish)
S = sunfish
for index, line in enumerate(sys.stdin):
    fields = line.split()
    if not fields:
        continue
    depth = int(fields[0])
    kind = fields[1]
    def mover(ply, text):
        i, j = S.parse(text[:2]), S.parse(text[2:])
        return (i, j) if ply % 2 == 0 else (119 - i, 119 - j)
    if kind == 'game':
        hist = [S.Position(S.initial, 0, (True, True), (True, True), 0, 0)]
        for ply, text in enumerate(fields[2:]):
            hist.append(hist[-1].move(mover(ply, text)))
    else:
        board = bytes.fromhex(fields[2]).decode('latin-1')
        score, wc0, wc1, bc0, bc1, ep, kp = (int(x) for x in fields[3:10])
        hist = [S.Position(board, score, (bool(wc0), bool(wc1)), (bool(bc0), bool(bc1)), ep, kp)]
    searcher = S.Searcher()
    for d, move, score in searcher.search(hist[-1], hist):
        text = '-' if move is None else S.render(move[0]) + S.render(move[1])
        print(index, d, text, score, searcher.nodes)
        if d >= depth:
            break
