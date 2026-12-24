#!/usr/bin/env python3
"""Reference driver for whole paint sessions (Task 24, part B): runs the REAL Python module3.py.

Usage:
    paint_session_ref.py serve      answer one session per line on stdin

It builds on `paint_ref.py` (same stubs for prompt_toolkit, same real `Board` and key handlers).
One line is one scripted session:

    <W H colors glyphs>|<colour index>|<op>;<op>;...

The canvas encoding is that of `paint_ref.py`. The ops (the toolbar is not driven: the tools and
colours are set directly, the toolbar is tested on the Rust side):

    mode N                       N = index in module3.Mode (0 block ... 5 text)
    color N                      N = index in module3.Color
    mouse down|drag|up|wheel X Y the canvas cell under the pointer (Board.mouse_handler)
    type HEX                     one character, UTF-8 as hex (the Keys.Any binding)
    paste HEX                    bracketed paste of UTF-8 text
    bs | del | left | right | up | down

The answer is the canvas (`W H colors glyphs`), a space, and the cursor `x,y` or `-`.
"""
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import paint_ref  # noqa: E402  (installs the prompt_toolkit stubs)
from paint_ref import COLORS, Event, Keys, decode_board, encode_board, module3, real_session  # noqa: E402

MODES = list(module3.Mode)
POINTER = {
    'down': module3.MouseEventType.MOUSE_DOWN,
    'drag': module3.MouseEventType.MOUSE_DOWN_MOVE,
    'up': module3.MouseEventType.MOUSE_UP,
    'wheel': module3.MouseEventType.SCROLL_UP,
}


def run(line, tmp):
    wire, color_index, ops = line.split('|')
    w, h, colors, glyphs = wire.split(' ')
    rows = decode_board(w, h, colors, glyphs)
    board, handlers = real_session(rows, int(color_index), os.path.join(tmp, 'session.paint'))
    arrows = {'left': Keys.Left, 'right': Keys.Right, 'up': Keys.Up, 'down': Keys.Down}
    for op in filter(None, ops.split(';')):
        parts = op.split(' ')
        name = parts[0]
        if name == 'mode':
            board.current_mode = MODES[int(parts[1])]
        elif name == 'color':
            board.current_color = COLORS[int(parts[1])].value
        elif name == 'mouse':
            board.mouse_handler(Event(event_type=POINTER[parts[1]]), int(parts[3]), int(parts[2]))
        elif name == 'type':
            handlers[(Keys.Any,)](Event(bytes.fromhex(parts[1]).decode('utf-8')))
        elif name == 'paste':
            handlers[(Keys.BracketedPaste,)](Event(bytes.fromhex(parts[1]).decode('utf-8')))
        elif name == 'bs':
            handlers[('backspace',)](Event())
        elif name == 'del':
            handlers[(Keys.Delete,)](Event())
        elif name in arrows:
            handlers[(arrows[name],)](Event())
        else:
            raise SystemExit(f'unknown op {op}')
    cursor = '-' if board.cursor_pos is None else f'{board.cursor_pos[0]},{board.cursor_pos[1]}'
    return encode_board(board.board) + ' ' + cursor


def serve():
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stdin.reconfigure(encoding='utf-8')
    with tempfile.TemporaryDirectory() as tmp:
        for line in sys.stdin:
            line = line.rstrip('\n')
            if line:
                print(run(line, tmp))
    sys.stdout.flush()


if __name__ == '__main__':
    if len(sys.argv) == 2 and sys.argv[1] == 'serve':
        serve()
    else:
        raise SystemExit(__doc__)
