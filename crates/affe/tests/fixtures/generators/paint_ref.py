#!/usr/bin/env python3
"""Reference driver for the Rust paint port (Task 24): runs the REAL Python module3.py.

Usage:
    paint_ref.py fixtures <outdir>   write the legacy fixtures (see ../README.md)
    paint_ref.py serve               answer line-based differential test cases on stdin

`prompt_toolkit` is not needed: it is replaced by MagicMock stubs (module3 only uses it to build
the UI). Everything that matters for the port (`bresenham`, `Board.fill_area`,
`Board.mouse_handler`, the shape functions, the key handlers for text/paste/save/export, and
`Board()` loading a `.paint.txt`) is the unmodified code of module3.py (src/util/super_important_modules/ of commit 149165e).

Canvas encoding on the wire (one line, space separated): `W H <colors> <glyphs>`
  colors: W*H chars (row-major), a hex digit 0-9,a,b = index in module3.Color
  glyphs: W*H chars, '.' = the empty string, otherwise the char itself (never ' ' or '.')
"""
import bz2
import os
import pickle
import sys
import tempfile
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
# The `src/` directory of a checkout of git commit 149165e (the last Python commit).
SRC = os.environ.get('AFFE_PYTHON_SRC') or os.path.normpath(os.path.join(HERE, '..', '..', '..', '..', '..', 'src'))
sys.path.insert(0, SRC)

for name in ('prompt_toolkit', 'prompt_toolkit.application', 'prompt_toolkit.key_binding',
             'prompt_toolkit.keys', 'prompt_toolkit.layout', 'prompt_toolkit.mouse_events',
             'prompt_toolkit.styles'):
    sys.modules[name] = mock.MagicMock()


class RecordingKeyBindings:
    """Stands in for prompt_toolkit's KeyBindings and records the handlers by key."""
    registry = {}

    def add(self, *keys):
        def decorator(func):
            self.registry[keys] = func
            return func
        return decorator


sys.modules['prompt_toolkit.key_binding'].KeyBindings = RecordingKeyBindings

from globals import Globals  # noqa: E402
from util.super_important_modules import module3  # noqa: E402
from util.super_important_modules.module3 import Cell, Color  # noqa: E402

COLORS = list(Color)
COLOR_INDEX = {c.value: i for i, c in enumerate(COLORS)}
Keys = sys.modules['prompt_toolkit.keys'].Keys


def digit(i):
    return '0123456789ab'[i]


def encode_board(rows):
    h = len(rows)
    w = len(rows[0])
    colors = ''.join(digit(COLOR_INDEX[c.color]) for row in rows for c in row)
    glyphs = ''.join((c.char or '.') for row in rows for c in row)
    return f'{w} {h} {colors} {glyphs}'


def decode_board(w, h, colors, glyphs):
    w, h = int(w), int(h)
    glyphs = list(glyphs)
    rows = []
    for y in range(h):
        row = []
        for x in range(w):
            i = y * w + x
            ch = glyphs[i]
            row.append(Cell(COLORS[int(colors[i], 16)].value, '' if ch == '.' else ch))
        rows.append(row)
    return rows


def make_board(rows, color_index=0):
    board = module3.Board.__new__(module3.Board)  # skips the UI and the blink thread
    board.board = rows
    board.old_board = rows
    board.old_xy = (None, None)
    board.current_color = COLORS[color_index].value
    board.current_mode = module3.Mode.BLOCK
    board.cursor_pos = None
    board.shape_start = None
    board.shape_end = None
    board.quit_request = True
    return board


def fmt_coords(coords):
    return ' '.join(f'{x},{y},{c}' for (x, y), c in sorted(coords.items()))


class Event:
    def __init__(self, data=None, event_type=None):
        self.data = data
        self.event_type = event_type


def real_session(rows, color_index, path):
    """Builds the real UI state through do_super_important_things(); returns (board, handlers)."""
    Globals.file_path = path
    with open(path, 'wb') as f:
        f.write(bz2.compress(pickle.dumps(rows)))
    holder = []
    original = module3.Board

    class Recording(original):
        def __init__(self):
            super().__init__()
            holder.append(self)

    module3.Board = Recording
    try:
        RecordingKeyBindings.registry = {}
        module3.do_super_important_things()
    finally:
        module3.Board = original
    board = holder[0]
    board.quit_request = True
    board.current_color = COLORS[color_index].value
    return board, RecordingKeyBindings.registry


def handle(line, tmp):
    parts = line.split(' ')
    cmd = parts[0]
    if cmd == 'bres':
        x0, y0, x1, y1 = map(int, parts[1:5])
        return ' '.join(f'{x},{y}' for x, y in module3.bresenham(x0, y0, x1, y1))
    w, h, colors, glyphs = parts[1:5]
    rows = decode_board(w, h, colors, glyphs)
    rest = parts[5:]
    if cmd == 'fill':
        board = make_board(rows, int(rest[0]))
        board.fill_area(int(rest[1]), int(rest[2]))
        return encode_board(board.board)
    if cmd == 'brush':
        ci, x0, y0, x1, y1 = map(int, rest)
        board = make_board(rows, ci)
        if x0 >= 0:
            board.old_xy = (x0, y0)
        event = Event(event_type=module3.MouseEventType.MOUSE_DOWN_MOVE)
        board.mouse_handler(event, y1, x1)
        return encode_board(board.board)
    if cmd in ('rect', 'arrow', 'line'):
        ci, sx, sy, ex, ey = map(int, rest)
        board = make_board(rows, ci)
        board.shape_start = (sx, sy)
        board.shape_end = (ex, ey)
        fn = {'rect': board._Board__get_rectangle_coords, 'arrow': board._Board__get_arrow_coords,
              'line': board._Board__get_line_coords}[cmd]
        return fmt_coords(fn())
    if cmd == 'shape_apply':
        # The full mouse path: MOUSE_DOWN at start, MOUSE_UP at end (rectangle/arrow/line).
        ci, sx, sy, ex, ey, mode = rest[0], rest[1], rest[2], rest[3], rest[4], rest[5]
        board = make_board(rows, int(ci))
        board.current_mode = {'rect': module3.Mode.RECTANGLE, 'arrow': module3.Mode.ARROW,
                              'line': module3.Mode.LINE}[mode]
        M = module3.MouseEventType
        board.mouse_handler(Event(event_type=M.MOUSE_DOWN), int(sy), int(sx))
        board.mouse_handler(Event(event_type=M.MOUSE_UP), int(ey), int(ex))
        return encode_board(board.board)
    if cmd in ('paste', 'type', 'backspace', 'delete'):
        ci, x, y, text_hex = int(rest[0]), int(rest[1]), int(rest[2]), rest[3]
        text = bytes.fromhex(text_hex).decode('utf-8')
        path = os.path.join(tmp, 'session.paint')
        board, handlers = real_session(rows, ci, path)
        board.current_mode = module3.Mode.TEXT
        board.cursor_pos = (x, y)
        if cmd == 'paste':
            handlers[(Keys.BracketedPaste,)](Event(text))
        elif cmd == 'type':
            for ch in text:
                handlers[(Keys.Any,)](Event(ch))
        elif cmd == 'backspace':
            handlers[('backspace',)](Event())
        else:
            handlers[(Keys.Delete,)](Event())
        return encode_board(board.board) + f' {board.cursor_pos[0]},{board.cursor_pos[1]}'
    if cmd == 'export':
        path = os.path.join(tmp, 'export.paint')
        board, handlers = real_session(rows, 0, path)
        handlers[(Keys.ControlA,)](Event())
        with open(path + '.txt', 'rb') as f:
            exported = f.read()
        return exported.hex() or '-'
    raise SystemExit(f'unknown command {cmd}')


def handle_txtload(line, tmp):
    """`txtload <hex>`: loads a .paint.txt through the real Board()."""
    content = bytes.fromhex(line.split(' ')[1]) if len(line.split(' ')) > 1 else b''
    path = os.path.join(tmp, 'in.paint.txt')
    with open(path, 'wb') as f:
        f.write(content)
    Globals.file_path = path
    try:
        board = module3.Board()
    except Exception as error:  # the Python editor crashes here (IndexError)
        return 'ERR ' + type(error).__name__
    board.quit_request = True
    return encode_board(board.board) + ' ' + os.path.basename(Globals.file_path)


def serve():
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stdin.reconfigure(encoding='utf-8')
    with tempfile.TemporaryDirectory() as tmp:
        for line in sys.stdin:
            line = line.rstrip('\n')
            if not line:
                continue
            if line.startswith('txtload'):
                print(handle_txtload(line, tmp))
            else:
                print(handle(line, tmp))
    sys.stdout.flush()


def make_fixtures(outdir):
    os.makedirs(outdir, exist_ok=True)
    py = f'{sys.version_info.major}.{sys.version_info.minor}'

    def tiny():
        rows = [[Cell(Color.WHITE.value) for _ in range(6)] for _ in range(3)]
        rows[0][0] = Cell(Color.BLACK.value)
        rows[0][1] = Cell(Color.BLACK.value)
        rows[1][2] = Cell(Color.RED.value, 'x')
        rows[1][3] = Cell(Color.WHITE.value, ' ')
        rows[2][5] = Cell(Color.BLUE.value, '┼')
        return rows

    def all_colors():
        rows = [[Cell(Color.WHITE.value) for _ in range(24)] for _ in range(4)]
        for i, color in enumerate(Color):
            rows[0][2 * i] = Cell(color.value)
            rows[0][2 * i + 1] = Cell(color.value)
            rows[1][2 * i] = Cell(color.value, '█')
        for x, ch in enumerate('öäüß│├─└\xa0◂▸▴▾┼'):
            rows[2][x] = Cell(Color.PURPLE.value, ch)
        rows[3][0] = Cell(Color.GREEN.value, '\U0001F412')  # a non-BMP glyph: pickle stores UTF-8
        rows[3][1] = Cell(Color.LIGHT_BLUE.value, 'Ä')
        return rows

    cases = [('tiny', tiny(), None), ('all_colors', all_colors(), None)]
    for protocol in (2, 3, 4, 5):
        cases.append((f'tiny_p{protocol}', tiny(), protocol))
        cases.append((f'all_colors_p{protocol}', all_colors(), protocol))
    tmp = tempfile.mkdtemp()
    for name, rows, protocol in cases:
        if protocol is None:
            # The real Ctrl+S handler of module3 (default protocol of this Python).
            board, handlers = real_session(rows, 0, os.path.join(tmp, name + '.paint'))
            board.board = rows
            handlers[(Keys.ControlS,)](Event())
            data = open(os.path.join(tmp, name + '.paint'), 'rb').read()
            name += '_default'
        else:
            # The same two lines as `save`, with an explicit pickle protocol.
            path = os.path.join(tmp, name + '.paint')
            with bz2.open(path, 'wb') as file:
                pickle.dump(rows, file, protocol=protocol)
            data = open(path, 'rb').read()
        with open(os.path.join(outdir, f'legacy_{name}.bz2'), 'wb') as f:
            f.write(data)
        with open(os.path.join(outdir, f'legacy_{name}.expected'), 'w', encoding='utf-8') as f:
            f.write(encode_board(rows) + '\n')
    print(f'fixtures written with Python {py}', file=sys.stderr)


if __name__ == '__main__':
    if len(sys.argv) >= 3 and sys.argv[1] == 'fixtures':
        make_fixtures(sys.argv[2])
    elif len(sys.argv) == 2 and sys.argv[1] == 'serve':
        serve()
    else:
        raise SystemExit(__doc__)
