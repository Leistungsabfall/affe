import sys
sys.path.insert(0, 'lib')
sys.path.append('src')

import unittest
from types import SimpleNamespace

from prompt_toolkit.layout.margins import ScrollbarMargin

WINDOW_HEIGHT = 40
ROWS_PER_LINE = 5  # every input line is wrapped onto 5 screen rows


def render_info(vertical_scroll, content_height, visible_lines, rows_per_line=1):
    # One `displayed_lines` entry per screen row, like the real WindowRenderInfo.
    displayed_lines = [line for line in visible_lines for _ in range(rows_per_line)]
    return SimpleNamespace(
        content_height=content_height,
        window_height=WINDOW_HEIGHT,
        displayed_lines=displayed_lines[:WINDOW_HEIGHT],
        vertical_scroll=vertical_scroll,
    )


def button_rows(info):
    fragments = ScrollbarMargin().create_margin(info, 1, WINDOW_HEIGHT)
    rows = [style for style, text in fragments if text == ' ']
    return [row for row, style in enumerate(rows) if 'scrollbar.button' in style], len(rows)


class TestScrollbarMargin(unittest.TestCase):
    def test_wrapped_lines_at_bottom_stay_inside_window(self):
        visible = range(192, 200)
        info = render_info(192, 200, visible, ROWS_PER_LINE)
        rows, total = button_rows(info)
        self.assertEqual(total, WINDOW_HEIGHT)
        # Last line is visible, so the button must touch the last row.
        self.assertEqual(rows, [38, 39])

    def test_wrapped_lines_size_counts_each_input_line_once(self):
        info = render_info(0, 200, range(0, 8), ROWS_PER_LINE)
        rows, _ = button_rows(info)
        # 8 of 200 lines visible -> int(40 * 8 / 200) = 1 row, not 8 rows.
        self.assertEqual(rows, [0])

    def test_unwrapped_lines_at_bottom(self):
        info = render_info(160, 200, range(160, 200))
        rows, _ = button_rows(info)
        self.assertEqual(rows, list(range(32, 40)))

    def test_last_line_visible_touches_bottom(self):
        # 200 lines + trailing empty line, as for a file ending with a newline.
        info = render_info(161, 201, range(161, 201))
        rows, _ = button_rows(info)
        self.assertEqual(rows, list(range(32, 40)))

    def test_last_line_not_visible_leaves_gap(self):
        # One line is still below the window, so the button must not reach the end.
        info = render_info(160, 201, range(160, 200))
        rows, _ = button_rows(info)
        self.assertEqual(rows, list(range(31, 39)))

    def test_fully_visible_content_fills_window(self):
        info = render_info(0, 10, range(0, 10))
        rows, _ = button_rows(info)
        self.assertEqual(rows, list(range(WINDOW_HEIGHT)))

    def test_scroll_past_end_does_not_leave_window(self):
        # Inconsistent input (scrolled beyond the content) must still be clamped.
        info = render_info(250, 200, range(195, 200), ROWS_PER_LINE)
        rows, _ = button_rows(info)
        self.assertTrue(rows)
        self.assertLessEqual(rows[-1], WINDOW_HEIGHT - 1)

    def test_empty_content_renders_no_scrollbar(self):
        info = render_info(0, 0, [])
        self.assertEqual(ScrollbarMargin().create_margin(info, 1, WINDOW_HEIGHT), [])


if __name__ == '__main__':
    unittest.main()
