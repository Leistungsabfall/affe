//! Tests of the paint screen: the state machine of the tools, the mouse and keys through the
//! application, the geometry, the drawing (snapshots) and a differential test of whole sessions
//! against golden answers of the real `149165e:src/util/super_important_modules/module3.py`.

use std::path::Path;
use std::time::Instant;

use igel::widgets::MemoryClipboard;
use igel::{App, Event, Key, KeyCode, Modifiers, MouseButton, MouseEvent, MouseKind};
use igel::{EventLoop, TestBackend, WheelDirection};

use super::app::{BLINK_ID, Mode, PaintApp, PaintState, Pointer};
use super::draw::{BLOCK, CROSSING_LINES, HORIZONTAL_LINE, VERTICAL_LINE};
use super::model::{Cell, Color, EMPTY_GLYPH, PaintDocument};
use super::tests::golden_answers;
use super::ui::{self, Geometry, Hit, TOP_HEIGHT};
use super::{export_path, format, load_for_startup, load_with_size};
use crate::app::AppEvent;
use crate::clipboard::SharedClipboard;
use crate::file::testutil::TempDir;
use crate::testutil::Harness;

// ---- helpers ------------------------------------------------------------------------------------

/// The screen of the snapshot tests: the toolbar needs 105 columns plus the 12 of `Close`.
const W: u16 = 120;
const H: u16 = 16;

fn state(width: u16, height: u16) -> PaintState {
    PaintState::new(PaintDocument::new(width, height), Path::new("art.paint"))
}

/// A stroke or a click: down, optional drags, up.
fn gesture(state: &mut PaintState, points: &[(i32, i32)]) {
    let (first, rest) = points.split_first().unwrap();
    state.canvas_pointer(Pointer::Down, first.0, first.1);
    let (last, middle) = rest.split_last().unwrap_or((first, &[]));
    for &(x, y) in middle {
        state.canvas_pointer(Pointer::Drag, x, y);
    }
    state.canvas_pointer(Pointer::Up, last.0, last.1);
}

fn colors_row(state: &PaintState, y: i32) -> String {
    (0..i32::from(state.document().width))
        .map(|x| match state.document().cell(x, y).unwrap().color {
            Color::White => '.',
            Color::Black => '#',
            Color::Red => 'r',
            Color::Blue => 'b',
            _ => '?',
        })
        .collect()
}

fn glyphs_row(state: &PaintState, y: i32) -> String {
    (0..i32::from(state.document().width))
        .map(|x| match state.document().cell(x, y).unwrap().glyph {
            EMPTY_GLYPH => '.',
            glyph => glyph,
        })
        .collect()
}

fn glyph_at(state: &PaintState, x: i32, y: i32) -> char {
    state.document().cell(x, y).unwrap().glyph
}

fn pointer(kind: MouseKind, x: u16, y: u16) -> Event<AppEvent> {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        mods: Modifiers::NONE,
        time: Instant::now(),
    })
}

/// The application on a test terminal; mouse positions of the helpers are canvas cells unless the
/// name says `screen`.
struct Fixture {
    h: Harness<PaintApp>,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::with(PaintDocument::blank_for_terminal(W, H), "art.paint", W, H)
    }

    fn with(doc: PaintDocument, path: &str, width: u16, height: u16) -> Fixture {
        let mut app = PaintApp::new(doc, Path::new(path));
        app.set_clipboard(SharedClipboard::new(MemoryClipboard::new()));
        Fixture {
            h: Harness::new(app, width, height),
        }
    }

    fn state(&self) -> &PaintState {
        self.h.app.state()
    }

    fn screen_event(&mut self, kind: MouseKind, x: u16, y: u16) {
        self.h.send(pointer(kind, x, y));
    }

    fn down(&mut self, x: u16, y: u16) {
        self.screen_event(MouseKind::Down(MouseButton::Left), x, y + TOP_HEIGHT);
    }

    fn drag(&mut self, x: u16, y: u16) {
        self.screen_event(MouseKind::Drag(MouseButton::Left), x, y + TOP_HEIGHT);
    }

    fn up(&mut self, x: u16, y: u16) {
        self.screen_event(MouseKind::Up(MouseButton::Left), x, y + TOP_HEIGHT);
    }

    fn wheel(&mut self, x: u16, y: u16) {
        let kind = MouseKind::Wheel {
            direction: WheelDirection::Down,
            count: 1,
        };
        self.screen_event(kind, x, y + TOP_HEIGHT);
    }

    fn click(&mut self, x: u16, y: u16) {
        self.down(x, y);
        self.up(x, y);
    }

    fn click_mode(&mut self, mode: Mode) {
        let index = Mode::ALL.iter().position(|&m| m == mode).unwrap();
        let x = ui::mode_button_columns()[index] + 2;
        self.screen_event(MouseKind::Down(MouseButton::Left), x, 2);
        self.screen_event(MouseKind::Up(MouseButton::Left), x, 2);
    }

    fn click_color(&mut self, color: Color) {
        let x = u16::from(color.index()) * ui::SWATCH_WIDTH + 1;
        self.screen_event(MouseKind::Down(MouseButton::Left), x, 4);
        self.screen_event(MouseKind::Up(MouseButton::Left), x, 4);
    }
}

// ---- geometry -----------------------------------------------------------------------------------

#[test]
fn the_right_window_gets_twelve_columns_or_half_of_a_narrow_screen() {
    let wide = Geometry::new(120, 30);
    assert_eq!((wide.left_width, wide.right_width), (108, 12));
    let narrow = Geometry::new(21, 30);
    assert_eq!((narrow.left_width, narrow.right_width), (11, 10));
    let tiny = Geometry::new(5, 30);
    assert_eq!((tiny.left_width, tiny.right_width), (3, 2));
    assert_eq!(wide.canvas().y, 6);
    assert_eq!(wide.canvas().height, 23);
}

#[test]
fn the_mode_buttons_follow_each_other_with_two_blank_columns() {
    // ` [x] Draw Block ` is 16 columns, ` [ ] Fill Area ` 15, ...
    assert_eq!(ui::mode_button_columns(), [0, 18, 35, 52, 70, 92]);
    assert_eq!(
        ui::mode_button_text(Mode::Block, Mode::Block),
        " [x] Draw Block "
    );
    assert_eq!(ui::mode_button_text(Mode::Text, Mode::Block), " [ ] Text ");
}

#[test]
fn hit_testing_maps_screen_cells_to_the_parts_of_the_screen() {
    let g = Geometry::new(W, H);
    let hit = |x, y| g.hit(W, 9, x, y);
    assert_eq!(hit(0, 2), Hit::Mode(Mode::Block));
    assert_eq!(hit(15, 2), Hit::Mode(Mode::Block));
    assert_eq!(hit(16, 2), Hit::None, "the gap between two buttons");
    assert_eq!(hit(18, 2), Hit::Mode(Mode::Fill));
    assert_eq!(hit(92, 2), Hit::Mode(Mode::Text));
    assert_eq!(hit(101, 2), Hit::Mode(Mode::Text));
    assert_eq!(hit(102, 2), Hit::None);
    assert_eq!(hit(0, 3), Hit::Color(Color::Black));
    assert_eq!(hit(3, 5), Hit::Color(Color::Black));
    assert_eq!(hit(4, 4), Hit::Color(Color::Gray));
    assert_eq!(hit(47, 4), Hit::Color(Color::Purple));
    assert_eq!(hit(48, 4), Hit::None);
    assert_eq!(hit(5, 1), Hit::None);
    assert_eq!(hit(108, 0), Hit::Close { first_cell: true });
    assert_eq!(hit(109, 0), Hit::Close { first_cell: false });
    assert_eq!(hit(119, 0), Hit::Close { first_cell: false });
    assert_eq!(hit(110, 1), Hit::None);
    assert_eq!(hit(0, 6), Hit::Canvas(0, 0));
    assert_eq!(hit(119, 14), Hit::Canvas(119, 8));
    assert_eq!(hit(5, 15), Hit::None, "the bottom bar");
    assert_eq!(hit(5, 16), Hit::None, "below the screen");
    // A canvas smaller than the window: the cells beside and below it are not canvas.
    assert_eq!(g.hit(10, 3, 10, 6), Hit::None);
    assert_eq!(g.hit(10, 3, 9, 8), Hit::Canvas(9, 2));
    assert_eq!(g.hit(10, 3, 9, 9), Hit::None);
}

// ---- the brush ----------------------------------------------------------------------------------

#[test]
fn a_click_paints_the_two_wide_block_of_the_cell() {
    let mut s = state(10, 3);
    gesture(&mut s, &[(2, 1)]);
    assert_eq!(colors_row(&s, 1), "..##......");
    let mut s = state(10, 3);
    gesture(&mut s, &[(3, 1)]);
    assert_eq!(
        colors_row(&s, 1),
        "..##......",
        "an odd x pairs with the cell before it"
    );
}

#[test]
fn a_drag_is_interpolated_with_bresenham_from_the_previous_point() {
    let mut s = state(12, 5);
    s.canvas_pointer(Pointer::Down, 0, 0);
    assert_eq!(s.old_xy(), Some((0, 0)));
    s.canvas_pointer(Pointer::Drag, 6, 0);
    assert_eq!(
        colors_row(&s, 0),
        "########....",
        "x = 0..=6 and the partner of 6"
    );
    s.canvas_pointer(Pointer::Drag, 6, 4);
    for y in 0..=4 {
        assert_eq!(&colors_row(&s, y)[6..8], "##", "row {y}");
    }
    s.canvas_pointer(Pointer::Up, 6, 4);
    assert_eq!(s.old_xy(), None, "the release ends the stroke");
    // A new stroke does not connect to the old one.
    s.canvas_pointer(Pointer::Down, 10, 2);
    assert_eq!(colors_row(&s, 2), "......##..##");
}

#[test]
fn the_brush_uses_the_current_colour_and_white_erases() {
    let mut s = state(6, 1);
    s.set_color(Color::Red);
    gesture(&mut s, &[(0, 0)]);
    assert_eq!(colors_row(&s, 0), "rr....");
    s.set_color(Color::White);
    gesture(&mut s, &[(1, 0)]);
    assert_eq!(colors_row(&s, 0), "......");
}

#[test]
fn the_brush_keeps_the_old_point_when_a_step_leaves_the_canvas() {
    // 7 columns: the last, even column 6 has no partner (Python: IndexError).
    let mut s = state(7, 2);
    s.canvas_pointer(Pointer::Down, 2, 0);
    s.canvas_pointer(Pointer::Drag, 6, 0);
    assert_eq!(
        colors_row(&s, 0),
        "..#####",
        "the cells up to the failing one stay painted"
    );
    assert_eq!(s.old_xy(), Some((2, 0)), "the old point is kept");
    // The release returns early too (Python `return` in the except branch): nothing is reset.
    s.canvas_pointer(Pointer::Up, 6, 0);
    assert_eq!(s.old_xy(), Some((2, 0)));
    // The next stroke starts from the stale point: that is how Python behaves.
    s.canvas_pointer(Pointer::Down, 2, 1);
    assert_eq!(
        colors_row(&s, 1),
        "..##...",
        "the line from (2, 0) to (2, 1) is drawn"
    );
    assert_eq!(colors_row(&s, 0), "..#####");
    assert_eq!(s.old_xy(), Some((2, 1)));
}

#[test]
fn a_press_on_the_last_cell_of_an_odd_canvas_paints_only_that_cell() {
    let mut s = state(5, 1);
    s.canvas_pointer(Pointer::Down, 4, 0);
    assert_eq!(colors_row(&s, 0), "....#");
    assert_eq!(s.old_xy(), None);
}

#[test]
fn the_brush_paints_on_every_event_including_the_release() {
    let mut s = state(8, 1);
    s.canvas_pointer(Pointer::Up, 4, 0);
    assert_eq!(colors_row(&s, 0), "....##..");
    assert_eq!(s.old_xy(), None);
    let mut s = state(8, 1);
    s.canvas_pointer(Pointer::Drag, 0, 0);
    assert_eq!(
        colors_row(&s, 0),
        "##......",
        "a drag without a press paints too"
    );
    assert_eq!(s.old_xy(), Some((0, 0)));
}

// ---- fill ---------------------------------------------------------------------------------------

#[test]
fn fill_floods_the_white_region_and_stops_at_other_colours() {
    let mut s = state(6, 3);
    s.set_color(Color::Black);
    // A black wall in column 3.
    for y in 0..3 {
        s.canvas_pointer(Pointer::Down, 3, y);
        s.canvas_pointer(Pointer::Up, 3, y);
    }
    // 3 and 2 are black: the wall is two cells wide (columns 2 and 3).
    s.set_mode(Mode::Fill);
    s.set_color(Color::Red);
    gesture(&mut s, &[(0, 0)]);
    assert_eq!(colors_row(&s, 0), "rr##..");
    assert_eq!(colors_row(&s, 2), "rr##..");
    // Filling a non-white cell or filling with the colour already there does nothing.
    s.set_color(Color::Blue);
    gesture(&mut s, &[(0, 0)]);
    gesture(&mut s, &[(2, 1)]);
    assert_eq!(colors_row(&s, 0), "rr##..");
    // The other side is a separate region.
    gesture(&mut s, &[(5, 2)]);
    assert_eq!(colors_row(&s, 1), "rr##bb");
}

#[test]
fn fill_acts_on_drag_and_release_too_and_keeps_glyphs() {
    let mut s = state(6, 1);
    s.set_mode(Mode::Fill);
    s.set_color(Color::Red);
    s.canvas_pointer(Pointer::Drag, 0, 0);
    assert_eq!(colors_row(&s, 0), "rrrrrr");
    let mut s = state(3, 1);
    s.set_mode(Mode::Text);
    s.set_color(Color::White);
    s.canvas_pointer(Pointer::Down, 1, 0);
    s.type_char('x');
    s.set_mode(Mode::Fill);
    s.set_color(Color::Blue);
    s.canvas_pointer(Pointer::Down, 0, 0);
    assert_eq!(colors_row(&s, 0), "bbb");
    assert_eq!(
        glyphs_row(&s, 0),
        ".x.",
        "a white cell with a glyph is filled and keeps it"
    );
}

#[test]
fn fill_with_white_does_nothing_and_a_fill_can_be_undone() {
    let mut s = state(4, 2);
    s.set_mode(Mode::Fill);
    s.set_color(Color::White);
    gesture(&mut s, &[(0, 0)]);
    assert_eq!(colors_row(&s, 0), "....");
    s.set_color(Color::Red);
    gesture(&mut s, &[(0, 0)]);
    assert_eq!(colors_row(&s, 1), "rrrr");
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(colors_row(&s, 1), "....");
}

// ---- the shapes ---------------------------------------------------------------------------------

#[test]
fn a_rectangle_is_previewed_while_dragging_and_placed_on_release() {
    let mut s = state(12, 6);
    s.set_mode(Mode::Rectangle);
    s.canvas_pointer(Pointer::Down, 1, 1);
    assert_eq!(s.preview().len(), 0, "start == end: nothing to show yet");
    s.canvas_pointer(Pointer::Drag, 6, 4);
    let preview = s.preview();
    assert_eq!(preview.get(&(1, 1)), Some(&CROSSING_LINES));
    assert_eq!(preview.get(&(6, 4)), Some(&CROSSING_LINES));
    assert_eq!(preview.get(&(3, 1)), Some(&HORIZONTAL_LINE));
    assert_eq!(preview.get(&(1, 3)), Some(&VERTICAL_LINE));
    assert_eq!(
        glyphs_row(&s, 1),
        "............",
        "the canvas is untouched during the drag"
    );
    s.canvas_pointer(Pointer::Up, 6, 4);
    assert_eq!(glyphs_row(&s, 1), ".┼────┼.....");
    assert_eq!(glyphs_row(&s, 2), ".│....│.....");
    assert_eq!(glyphs_row(&s, 4), ".┼────┼.....");
    assert_eq!(s.shape_points(), (None, None));
    assert!(s.preview().is_empty());
    let cell = s.document().cell(1, 2).unwrap();
    assert_eq!((cell.color, cell.glyph), (Color::Black, VERTICAL_LINE));
}

#[test]
fn a_line_is_horizontal_if_the_width_in_pairs_of_columns_is_not_less_than_the_height() {
    let mut s = state(20, 8);
    s.set_mode(Mode::Line);
    s.set_color(Color::Red);
    gesture(&mut s, &[(2, 1), (9, 2)]);
    assert_eq!(glyphs_row(&s, 1), "..────────..........");
    let mut s = state(20, 8);
    s.set_mode(Mode::Line);
    gesture(&mut s, &[(2, 1), (5, 6)]);
    for y in 1..=6 {
        assert_eq!(glyph_at(&s, 2, y), '│', "row {y}");
    }
}

#[test]
fn an_arrow_ends_with_a_head_and_crossings_become_plus_signs() {
    let mut s = state(20, 8);
    s.set_mode(Mode::Arrow);
    gesture(&mut s, &[(2, 3), (10, 3)]);
    assert_eq!(glyphs_row(&s, 3), "..────────▸........."); // the head is at the end, excluded line
    s.set_mode(Mode::Line);
    gesture(&mut s, &[(5, 1), (5, 6)]);
    assert_eq!(
        glyph_at(&s, 5, 3),
        '┼',
        "a vertical line across the horizontal one"
    );
    s.set_mode(Mode::Arrow);
    gesture(&mut s, &[(15, 6), (15, 1)]);
    assert_eq!(glyph_at(&s, 15, 1), '▴');
}

#[test]
fn white_cannot_draw_shapes_and_a_click_without_drag_draws_nothing() {
    let mut s = state(10, 4);
    s.set_mode(Mode::Line);
    s.set_color(Color::White);
    gesture(&mut s, &[(1, 1), (8, 1)]);
    assert_eq!(glyphs_row(&s, 1), "..........");
    s.set_color(Color::Black);
    gesture(&mut s, &[(1, 1)]);
    assert_eq!(glyphs_row(&s, 1), "..........");
}

#[test]
fn a_release_without_a_press_places_nothing() {
    let mut s = state(10, 4);
    s.set_mode(Mode::Rectangle);
    s.canvas_pointer(Pointer::Up, 5, 2);
    assert_eq!(s.shape_points(), (None, None));
    assert!(s.document().cells.iter().all(|c| c.glyph == EMPTY_GLYPH));
}

#[test]
fn a_drag_released_off_the_canvas_leaves_the_preview_for_the_next_gesture() {
    let mut f = Fixture::new();
    f.click_color(Color::Red);
    f.click_mode(Mode::Line);
    f.down(2, 2);
    f.drag(12, 2);
    // The release is on the toolbar: the canvas never sees it.
    f.screen_event(MouseKind::Up(MouseButton::Left), 60, 1);
    assert_eq!(f.state().shape_points(), (Some((2, 2)), Some((12, 2))));
    assert!(!f.state().preview().is_empty(), "the preview stays");
    assert!(
        f.state()
            .document()
            .cells
            .iter()
            .all(|c| c.glyph == EMPTY_GLYPH)
    );
    // Another press starts a new shape.
    f.down(4, 4);
    assert_eq!(f.state().shape_points(), (Some((4, 4)), Some((4, 4))));
}

// ---- text ---------------------------------------------------------------------------------------

fn text_state(width: u16, height: u16) -> PaintState {
    let mut s = state(width, height);
    s.set_mode(Mode::Text);
    s
}

#[test]
fn clicking_in_text_mode_sets_the_cursor_on_any_pointer_event_but_not_the_wheel() {
    let mut s = text_state(10, 3);
    assert_eq!(s.cursor(), None);
    s.canvas_pointer(Pointer::Down, 3, 1);
    assert_eq!(s.cursor(), Some((3, 1)));
    s.canvas_pointer(Pointer::Drag, 5, 2);
    assert_eq!(s.cursor(), Some((5, 2)));
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(s.cursor(), Some((5, 2)));
    assert!(
        s.document().cells.iter().all(|c| c.color == Color::White),
        "no painting"
    );
}

#[test]
fn typing_writes_the_characters_in_the_current_colour_and_moves_right() {
    let mut s = text_state(6, 2);
    s.set_color(Color::Red);
    s.canvas_pointer(Pointer::Down, 1, 0);
    for ch in "ab c".chars() {
        s.type_char(ch);
    }
    assert_eq!(glyphs_row(&s, 0), ".ab c.");
    assert_eq!(s.cursor(), Some((5, 0)));
    assert_eq!(
        colors_row(&s, 0).replace('?', "r"),
        ".rr.r.",
        "a space is white"
    );
    // At the last column the cursor stays and the next character overwrites.
    s.type_char('x');
    s.type_char('y');
    assert_eq!(glyphs_row(&s, 0), ".ab cy");
    assert_eq!(s.cursor(), Some((5, 0)));
}

#[test]
fn keys_that_are_not_printable_or_not_in_text_mode_do_nothing() {
    let mut s = text_state(6, 2);
    s.canvas_pointer(Pointer::Down, 0, 0);
    for ch in ['\t', '\n', '\r', '€', '\u{7f}', '\u{1b}'] {
        s.type_char(ch);
    }
    assert_eq!(glyphs_row(&s, 0), "......");
    s.type_char('Ö');
    s.type_char('ß');
    assert_eq!(glyphs_row(&s, 0), "Öß....");
    let mut s = state(6, 2);
    s.key(Key::char('a'));
    assert_eq!(
        glyphs_row(&s, 0),
        "......",
        "Draw Block mode ignores the keyboard"
    );
    let mut s = text_state(6, 2);
    s.key(Key::char('a'));
    assert_eq!(glyphs_row(&s, 0), "......", "no cursor yet");
}

#[test]
fn backspace_and_delete_clear_to_white_without_a_glyph() {
    let mut s = text_state(6, 2);
    s.set_color(Color::Blue);
    s.canvas_pointer(Pointer::Down, 0, 0);
    for ch in "abc".chars() {
        s.type_char(ch);
    }
    s.key(Key::plain(KeyCode::Backspace));
    assert_eq!(glyphs_row(&s, 0), "ab....");
    assert_eq!(s.cursor(), Some((2, 0)));
    assert_eq!(colors_row(&s, 0), "bb....");
    s.canvas_pointer(Pointer::Down, 0, 0);
    s.key(Key::plain(KeyCode::Backspace));
    assert_eq!(
        s.cursor(),
        Some((0, 0)),
        "backspace at the first column does nothing"
    );
    s.key(Key::plain(KeyCode::Delete));
    assert_eq!(glyphs_row(&s, 0), ".b....");
    assert_eq!(s.cursor(), Some((0, 0)), "delete does not move");
}

#[test]
fn the_arrow_keys_move_the_cursor_inside_the_canvas() {
    let mut s = text_state(3, 2);
    s.canvas_pointer(Pointer::Down, 0, 0);
    let press = |s: &mut PaintState, code| s.key(Key::plain(code));
    press(&mut s, KeyCode::Left);
    press(&mut s, KeyCode::Up);
    assert_eq!(s.cursor(), Some((0, 0)));
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Right);
    assert_eq!(s.cursor(), Some((2, 0)));
    press(&mut s, KeyCode::Down);
    press(&mut s, KeyCode::Down);
    assert_eq!(s.cursor(), Some((2, 1)));
    press(&mut s, KeyCode::Left);
    press(&mut s, KeyCode::Up);
    assert_eq!(s.cursor(), Some((1, 0)));
    // Shift+arrow is another key in Python and bound to nothing.
    s.key(Key::shift(KeyCode::Right));
    assert_eq!(s.cursor(), Some((1, 0)));
    // Enter and Tab are bound to nothing.
    press(&mut s, KeyCode::Enter);
    press(&mut s, KeyCode::Tab);
    assert_eq!(s.cursor(), Some((1, 0)));
}

#[test]
fn paste_types_from_the_cursor_and_newlines_return_to_the_start_column() {
    let mut s = text_state(8, 3);
    s.canvas_pointer(Pointer::Down, 2, 0);
    s.paste("ab\ncd");
    assert_eq!(glyphs_row(&s, 0), "..ab....");
    assert_eq!(glyphs_row(&s, 1), "..cd....");
    assert_eq!(s.cursor(), Some((4, 1)));
    // `\r\n` is two line breaks (Python), and a paste stops after the last row.
    let mut s = text_state(8, 2);
    s.canvas_pointer(Pointer::Down, 1, 0);
    s.paste("a\nb\nc");
    assert_eq!(glyphs_row(&s, 0), ".a......");
    assert_eq!(
        glyphs_row(&s, 1),
        ".b......",
        "the second break is past the last row: stop"
    );
    let mut s = text_state(8, 3);
    s.canvas_pointer(Pointer::Down, 1, 0);
    s.paste("a\r\nb");
    assert_eq!(glyphs_row(&s, 1), "........");
    assert_eq!(glyphs_row(&s, 2), ".b......");
    // Nothing happens outside Text mode or without a cursor.
    let mut s = state(8, 2);
    s.paste("abc");
    assert!(s.document().cells.iter().all(|c| c.glyph == EMPTY_GLYPH));
    let mut s = text_state(8, 2);
    s.paste("abc");
    assert!(s.document().cells.iter().all(|c| c.glyph == EMPTY_GLYPH));
}

#[test]
fn ctrl_v_and_the_paste_event_paste_in_text_mode() {
    let mut f = Fixture::new();
    f.click_mode(Mode::Text);
    f.click(3, 1);
    f.h.paste("hi");
    assert_eq!(&glyphs_row(f.state(), 1)[3..5], "hi");
    // Ctrl+V reads the clipboard.
    let mut clipboard = MemoryClipboard::new();
    igel::widgets::ClipboardProvider::set_text(&mut clipboard, "yo");
    let mut app = PaintApp::new(PaintDocument::new(10, 3), Path::new("a.paint"));
    app.set_clipboard(SharedClipboard::new(clipboard));
    let mut h = Harness::new(app, W, H);
    h.send(pointer(MouseKind::Down(MouseButton::Left), 20, 2));
    h.send(pointer(MouseKind::Up(MouseButton::Left), 20, 2));
    h.app.state_mut().set_mode(Mode::Text);
    h.send(pointer(MouseKind::Down(MouseButton::Left), 2, 6));
    h.ctrl('v');
    assert_eq!(&glyphs_row(h.app.state(), 0)[2..4], "yo");
}

// ---- undo ---------------------------------------------------------------------------------------

#[test]
fn undo_restores_the_canvas_before_the_last_gesture_and_has_one_level() {
    let mut s = state(10, 4);
    gesture(&mut s, &[(0, 0)]);
    gesture(&mut s, &[(4, 2)]);
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(colors_row(&s, 0), "##........", "the first stroke stays");
    assert_eq!(colors_row(&s, 2), "..........", "the second one is gone");
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(
        colors_row(&s, 0),
        "##........",
        "undo again changes nothing: one level"
    );
    // The next gesture backs up again.
    gesture(&mut s, &[(6, 3)]);
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(colors_row(&s, 3), "..........");
    assert_eq!(colors_row(&s, 0), "##........");
}

#[test]
fn a_whole_stroke_is_one_undo_step_and_text_edits_back_up_before_each_character() {
    let mut s = state(10, 2);
    s.canvas_pointer(Pointer::Down, 0, 0);
    s.canvas_pointer(Pointer::Drag, 4, 0);
    s.canvas_pointer(Pointer::Up, 4, 0);
    s.canvas_pointer(Pointer::Wheel, 1, 1);
    assert!(s.document().cells.iter().all(|c| c.color == Color::White));

    let mut s = text_state(10, 2);
    s.canvas_pointer(Pointer::Down, 0, 0);
    s.type_char('a');
    s.type_char('b');
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(
        glyphs_row(&s, 0),
        "a.........",
        "only the last character is undone"
    );
    // Pasting is one step.
    let mut s = text_state(10, 2);
    s.canvas_pointer(Pointer::Down, 0, 0);
    s.paste("abc");
    s.canvas_pointer(Pointer::Wheel, 0, 0);
    assert_eq!(glyphs_row(&s, 0), "..........");
}

#[test]
fn undo_through_the_application_works_with_the_wheel_over_the_canvas_only() {
    let mut f = Fixture::new();
    f.down(10, 3);
    f.up(10, 3);
    assert_ne!(f.state().document(), f.state().backup_document());
    // The wheel over the toolbar does not undo.
    f.screen_event(
        MouseKind::Wheel {
            direction: WheelDirection::Up,
            count: 3,
        },
        110,
        3,
    );
    assert_ne!(f.state().document(), f.state().backup_document());
    f.wheel(50, 5);
    assert_eq!(f.state().document(), f.state().backup_document());
}

// ---- toolbar ------------------------------------------------------------------------------------

#[test]
fn clicking_a_mode_button_selects_the_mode_on_any_event_and_a_swatch_on_release() {
    let mut f = Fixture::new();
    assert_eq!(
        (f.state().mode(), f.state().color()),
        (Mode::Block, Color::Black)
    );
    // A press on the button is enough for the mode.
    let x = ui::mode_button_columns()[4] + 3;
    f.screen_event(MouseKind::Down(MouseButton::Left), x, 2);
    assert_eq!(f.state().mode(), Mode::Rectangle);
    // So is the wheel.
    let x = ui::mode_button_columns()[1] + 3;
    f.screen_event(
        MouseKind::Wheel {
            direction: WheelDirection::Up,
            count: 1,
        },
        x,
        2,
    );
    assert_eq!(f.state().mode(), Mode::Fill);
    // The colour changes on the release only.
    f.screen_event(MouseKind::Down(MouseButton::Left), 4 * 4 + 1, 4);
    assert_eq!(f.state().color(), Color::Black);
    f.screen_event(MouseKind::Drag(MouseButton::Left), 4 * 4 + 1, 4);
    assert_eq!(f.state().color(), Color::Black);
    f.screen_event(MouseKind::Up(MouseButton::Left), 4 * 4 + 1, 4);
    assert_eq!(f.state().color(), Color::Red);
    // All of them, in all three rows of a swatch.
    for color in Color::ALL {
        f.click_color(color);
        assert_eq!(f.state().color(), color);
    }
    for mode in Mode::ALL {
        f.click_mode(mode);
        assert_eq!(f.state().mode(), mode);
    }
    // Clicks on the gaps and the blank row change nothing.
    f.screen_event(MouseKind::Up(MouseButton::Left), 17, 2);
    f.screen_event(MouseKind::Down(MouseButton::Left), 30, 1);
    assert_eq!(f.state().mode(), Mode::Text);
}

#[test]
fn a_drag_that_ends_on_a_swatch_or_button_acts_on_it_without_mouse_capture() {
    let mut f = Fixture::new();
    f.down(5, 3);
    // Python had no mouse capture: the events go to whatever is under the pointer.
    f.screen_event(MouseKind::Drag(MouseButton::Left), 17, 2);
    assert_eq!(f.state().mode(), Mode::Block, "a gap");
    f.screen_event(MouseKind::Drag(MouseButton::Left), 20, 2);
    assert_eq!(f.state().mode(), Mode::Fill);
    f.screen_event(MouseKind::Up(MouseButton::Left), 13, 5);
    assert_eq!(f.state().color(), Color::Brown);
}

#[test]
fn only_the_plain_left_button_and_the_plain_wheel_count() {
    let mut f = Fixture::new();
    for kind in [
        MouseKind::Down(MouseButton::Right),
        MouseKind::Up(MouseButton::Middle),
        MouseKind::Drag(MouseButton::Right),
        MouseKind::Moved,
    ] {
        f.screen_event(kind, 10, 8);
    }
    let mut event = pointer(MouseKind::Down(MouseButton::Left), 10, 8);
    if let Event::Mouse(m) = &mut event {
        m.mods = Modifiers::CTRL;
    }
    f.h.send(event);
    assert!(
        f.state()
            .document()
            .cells
            .iter()
            .all(|c| c.color == Color::White)
    );
}

#[test]
fn clicks_outside_the_canvas_are_ignored() {
    let mut f = Fixture::with(PaintDocument::new(20, 4), "art.paint", W, H);
    let before = f.state().document().clone();
    f.screen_event(MouseKind::Down(MouseButton::Left), 30, 7); // right of the canvas
    f.screen_event(MouseKind::Down(MouseButton::Left), 5, 12); // below the canvas
    f.screen_event(MouseKind::Down(MouseButton::Left), 5, 15); // the bottom bar
    f.screen_event(MouseKind::Down(MouseButton::Left), 5, 1); // the blank row
    assert_eq!(f.state().document(), &before);
    assert_eq!(f.state().old_xy(), None);
}

// ---- leaving ------------------------------------------------------------------------------------

#[test]
fn esc_leaves_without_saving_and_without_asking() {
    let dir = TempDir::new();
    let path = dir.join("art.paint");
    let mut f = Fixture::with(PaintDocument::new(10, 4), path.to_str().unwrap(), W, H);
    f.click(2, 1);
    assert!(f.state().is_modified());
    assert!(!f.h.app.should_quit());
    f.h.press(KeyCode::Esc);
    assert!(f.h.app.should_quit());
    assert!(!path.exists(), "nothing was written");
}

#[test]
fn the_close_item_leaves_on_the_press_except_on_its_first_cell() {
    let mut f = Fixture::new();
    let close_x = Geometry::new(W, H).left_width;
    f.screen_event(MouseKind::Down(MouseButton::Left), close_x, 0);
    assert!(
        !f.h.app.should_quit(),
        "the first cell is the status bar cell"
    );
    f.screen_event(MouseKind::Up(MouseButton::Left), close_x + 3, 0);
    assert!(!f.h.app.should_quit(), "the release does not leave");
    f.screen_event(MouseKind::Down(MouseButton::Left), close_x + 1, 0);
    assert!(f.h.app.should_quit());
}

#[test]
fn modified_keys_and_other_function_keys_do_nothing() {
    let mut f = Fixture::new();
    f.click_mode(Mode::Text);
    f.click(1, 1);
    for key in [
        Key::new(KeyCode::Esc, Modifiers::ALT),
        Key::new(KeyCode::Char('x'), Modifiers::ALT),
        Key::ctrl(KeyCode::Char('q')),
        Key::ctrl(KeyCode::Char('c')),
        Key::plain(KeyCode::F(10)),
        Key::plain(KeyCode::Home),
        Key::plain(KeyCode::Insert),
    ] {
        f.h.key(key);
    }
    assert!(!f.h.app.should_quit());
    assert!(
        f.state()
            .document()
            .cells
            .iter()
            .all(|c| c.glyph == EMPTY_GLYPH)
    );
}

// ---- saving -------------------------------------------------------------------------------------

#[test]
fn ctrl_s_saves_the_canvas_in_place_and_it_loads_again() {
    let dir = TempDir::new();
    let path = dir.join("art.paint");
    let mut f = Fixture::with(PaintDocument::new(12, 5), path.to_str().unwrap(), W, H);
    f.click_color(Color::Red);
    f.down(2, 1);
    f.drag(8, 3);
    f.up(8, 3);
    f.click_mode(Mode::Text);
    f.click(1, 4);
    f.h.type_text("hi");
    assert!(f.state().is_modified());
    f.h.ctrl('s');
    assert!(!f.state().is_modified());
    assert!(f.state().message().is_none());
    let loaded = load_for_startup(&path).unwrap();
    assert_eq!(&loaded, f.state().document());
    assert_eq!(loaded.cell(1, 4).unwrap().glyph, 'h');
    assert!(!export_path(&path).exists(), "Ctrl+S does not export");
    // Saving again overwrites in place.
    f.click(5, 0);
    f.h.type_text("!");
    f.h.ctrl('s');
    assert_eq!(&load_for_startup(&path).unwrap(), f.state().document());
}

#[test]
fn ctrl_a_saves_and_exports_the_text_next_to_the_file() {
    let dir = TempDir::new();
    let path = dir.join("art.paint");
    let mut f = Fixture::with(PaintDocument::new(12, 5), path.to_str().unwrap(), W, H);
    f.down(2, 1);
    f.up(2, 1);
    f.click_mode(Mode::Text);
    f.click(5, 3);
    f.h.type_text("ok");
    f.h.ctrl('a');
    assert_eq!(&load_for_startup(&path).unwrap(), f.state().document());
    let text = std::fs::read_to_string(export_path(&path)).unwrap();
    assert_eq!(text, format::export_text(f.state().document()));
    assert_eq!(text, "██   \n     \n   ok\n");
}

#[test]
fn a_paint_txt_is_saved_as_paint_and_the_text_stays_until_exported() {
    let dir = TempDir::new();
    let text_path = dir.join("pic.paint.txt");
    std::fs::write(&text_path, format!("{BLOCK}{BLOCK}  \n  ab\n")).unwrap();
    let doc = load_for_startup(&text_path).unwrap();
    assert_eq!(
        (doc.width, doc.height),
        (5, 2),
        "Python counts the newline of the first line"
    );
    let mut f = Fixture::with(doc, text_path.to_str().unwrap(), W, H);
    f.h.ctrl('s');
    let paint_path = dir.join("pic.paint");
    assert_eq!(
        load_for_startup(&paint_path).unwrap(),
        *f.state().document()
    );
    assert_eq!(
        std::fs::read_to_string(&text_path).unwrap(),
        format!("{BLOCK}{BLOCK}  \n  ab\n"),
        "the opened text file is not touched by Ctrl+S"
    );
    assert_eq!(f.state().save_target(), paint_path);
    // The top bar names the file that is saved.
    assert!(f.h.lines()[0].starts_with(&format!(" {} ", paint_path.display())));
    f.h.ctrl('a');
    assert_eq!(
        std::fs::read_to_string(export_path(&paint_path)).unwrap(),
        format::export_text(f.state().document())
    );
}

#[test]
fn a_failing_save_is_reported_in_the_bottom_bar_and_does_not_leave() {
    let dir = TempDir::new();
    let path = dir.join("missing-dir").join("art.paint");
    let mut f = Fixture::with(PaintDocument::new(4, 2), path.to_str().unwrap(), W, H);
    f.click(1, 1);
    f.h.ctrl('s');
    let message = f.state().message().expect("an error message").to_owned();
    assert!(message.contains("Could not save"), "{message}");
    assert!(f.state().is_modified());
    assert!(!f.h.app.should_quit());
    assert!(f.h.lines()[H as usize - 1].contains("Could not save"));
    // The next key press clears it.
    f.h.press(KeyCode::Enter);
    assert!(f.h.lines()[H as usize - 1].starts_with(" Esc = Exit"));
}

#[test]
fn a_new_file_gets_a_canvas_the_size_of_the_terminal_and_saves_where_it_was_named() {
    let dir = TempDir::new();
    let path = dir.join("new.paint");
    let doc = load_with_size(&path, 81, 30).unwrap();
    assert_eq!((doc.width, doc.height), (82, 23));
    let mut f = Fixture::with(doc, path.to_str().unwrap(), 82, 30);
    f.h.ctrl('s');
    assert_eq!(load_with_size(&path, 10, 10).unwrap().width, 82);
}

// ---- resize and clipping ------------------------------------------------------------------------

#[test]
fn a_canvas_bigger_than_the_window_is_clipped_and_not_scrolled() {
    let doc = PaintDocument::new(100, 30);
    let mut f = Fixture::with(doc, "big.paint", 60, 20);
    // 14 canvas rows are visible (20 - 6 - 1) and 60 columns.
    f.screen_event(MouseKind::Down(MouseButton::Left), 59, 6 + 12);
    assert_eq!(f.state().old_xy(), Some((59, 12)));
    f.screen_event(MouseKind::Up(MouseButton::Left), 59, 6 + 12);
    assert_eq!(f.state().old_xy(), None);
    // The bottom bar (row 19) is no canvas, and nothing beyond the window can be reached.
    f.screen_event(MouseKind::Down(MouseButton::Left), 10, 19);
    assert_eq!(f.state().old_xy(), None);
    assert!(f.h.lines()[19].starts_with(" Esc = Exit"));
    assert_eq!(
        f.state().document().cell(60, 12).unwrap().color,
        Color::White
    );
    assert_eq!(
        f.state().document().cell(59, 13).unwrap().color,
        Color::White
    );
}

#[test]
fn resizing_changes_the_hit_areas_and_keeps_the_canvas() {
    let mut f = Fixture::new();
    f.h.resize(140, 30);
    let g = Geometry::new(140, 30);
    assert_eq!(g.left_width, 128);
    // The canvas (120 x 9) is smaller than the window now: below row 9 + 6 nothing is a cell.
    f.screen_event(MouseKind::Down(MouseButton::Left), 5, 6 + 9);
    assert_eq!(f.state().old_xy(), None);
    f.screen_event(MouseKind::Down(MouseButton::Left), 5, 6 + 8);
    assert_eq!(f.state().old_xy(), Some((5, 8)));
    // `Close` follows the right edge.
    f.screen_event(MouseKind::Down(MouseButton::Left), 129, 0);
    assert!(f.h.app.should_quit());
    // Shrinking below the toolbar must not panic.
    let mut f = Fixture::new();
    f.h.resize(10, 4);
    f.screen_event(MouseKind::Down(MouseButton::Left), 3, 3);
    f.h.resize(1, 1);
    f.h.resize(200, 3);
}

// ---- the blinking cursor ------------------------------------------------------------------------

#[test]
fn the_cursor_blinks_on_ticks_in_text_mode_only() {
    let mut f = Fixture::new();
    let tick = |f: &mut Fixture| f.h.send(Event::User(AppEvent::Tick(BLINK_ID)));
    tick(&mut f);
    assert_eq!(
        f.state().cursor_phase(),
        None,
        "no blink outside the Text mode"
    );
    f.click_mode(Mode::Text);
    f.click(2, 2);
    assert_eq!(
        f.state().cursor_phase(),
        None,
        "plain until the first blink"
    );
    tick(&mut f);
    assert_eq!(f.state().cursor_phase(), Some(true));
    tick(&mut f);
    assert_eq!(f.state().cursor_phase(), Some(false));
    tick(&mut f);
    assert_eq!(f.state().cursor_phase(), Some(true));
    // A tick of another timer is not ours.
    f.h.send(Event::User(AppEvent::Tick(BLINK_ID + 1)));
    assert_eq!(f.state().cursor_phase(), Some(true));
}

#[test]
fn the_blink_timer_runs_in_text_mode_only_and_stops_with_the_app() {
    let backend = TestBackend::new(W, H);
    let event_loop = EventLoop::<AppEvent, _>::new(backend).unwrap();
    let mut app = PaintApp::new(PaintDocument::new(10, 3), Path::new("a.paint"));
    app.set_handle(event_loop.handle());
    assert!(!app.blink_running());
    app.handle_event(Event::Resize(W, H));
    let click = |app: &mut PaintApp, x, y| {
        app.handle_event(pointer(MouseKind::Down(MouseButton::Left), x, y));
    };
    let text_x = ui::mode_button_columns()[5] + 2;
    click(&mut app, text_x, 2);
    assert!(app.blink_running(), "the timer starts in Text mode");
    click(&mut app, 2, 2);
    assert!(
        !app.blink_running(),
        "and stops when another mode is selected"
    );
    click(&mut app, text_x, 2);
    assert!(app.blink_running());
    drop(app);
    let _ = event_loop.frames_rendered();
}

// ---- the screen ---------------------------------------------------------------------------------

fn lines_of(f: &Fixture) -> Vec<String> {
    f.h.lines()
}

#[test]
fn the_screen_has_the_toolbar_the_canvas_and_the_bottom_bar() {
    let f = Fixture::new();
    let lines = lines_of(&f);
    assert!(lines[0].starts_with(" art.paint "), "{:?}", lines[0]);
    assert!(lines[0].trim_end().ends_with("Close [x]"));
    assert!(lines[1].trim().is_empty());
    assert_eq!(
        lines[2].trim_end(),
        " [x] Draw Block    [ ] Fill Area    [ ] Draw Line    [ ] Draw Arrow    [ ] Draw Rectangle    [ ] Text"
    );
    assert_eq!(lines[3].trim_end(), "▄▄▄▄".repeat(12));
    assert_eq!(lines[4].trim_end(), "█  █".repeat(12));
    assert_eq!(lines[5].trim_end(), "▀▀▀▀".repeat(12));
    assert_eq!(
        lines[H as usize - 1].trim_end(),
        " Esc = Exit | Ctrl+S = Save | Ctrl+A = Export to ASCII | Scroll = Undo"
    );
    // The mode marker follows the click.
    let mut f = f;
    f.click_mode(Mode::Arrow);
    let line = f.h.lines()[2].clone();
    assert!(
        line.contains("[ ] Draw Block") && line.contains("[x] Draw Arrow"),
        "{line:?}"
    );
}

#[test]
fn glyph_cells_are_drawn_in_the_cell_colour_on_white_and_blocks_as_background() {
    let mut doc = PaintDocument::new(4, 1);
    doc.set(0, 0, Cell::new(Color::Red));
    doc.set(1, 0, Cell::with_glyph(Color::Blue, 'x'));
    doc.set(2, 0, Cell::with_glyph(Color::Pink, ' '));
    doc.set(3, 0, Cell::with_glyph(Color::Green, '\u{1F412}'));
    let f = Fixture::with(doc, "a.paint", W, H);
    let at = |x| f.h.tb.style_at(x, 6);
    let rgb = |c: Color| {
        let (r, g, b) = c.rgb();
        igel::style::Color::Rgb(r, g, b)
    };
    assert_eq!(at(0).bg, Some(rgb(Color::Red)));
    assert_eq!(at(1).bg, Some(rgb(Color::White)));
    assert_eq!(at(1).fg, Some(rgb(Color::Blue)));
    assert_eq!(at(2).bg, Some(rgb(Color::Pink)), "a space glyph is a block");
    assert_eq!(f.h.lines()[6].chars().take(4).collect::<String>(), " x ?");
    assert_eq!(
        at(3).bg,
        Some(rgb(Color::White)),
        "a glyph that is not one column wide shows as ?"
    );
    assert_eq!(f.h.tb.cell(3, 6).unwrap().grapheme(), "?");
    // The canvas window is the background colour.
    assert_eq!(
        f.h.tb.style_at(10, 6).bg,
        Some(igel::style::Color::Rgb(0x44, 0x44, 0x44))
    );
}

macro_rules! snapshot_test {
    ($name:ident, |$f:ident| $setup:block) => {
        #[test]
        fn $name() {
            #[allow(unused_mut)]
            let mut $f = Fixture::new();
            $setup
            insta::assert_snapshot!(stringify!($name), $f.h.snapshot());
        }
    };
}

snapshot_test!(snapshot_empty_canvas, |f| {});

snapshot_test!(snapshot_colour_selected, |f| {
    f.click_color(Color::Red);
});

snapshot_test!(snapshot_mode_fill, |f| {
    f.click_mode(Mode::Fill);
});
snapshot_test!(snapshot_mode_line, |f| {
    f.click_mode(Mode::Line);
});
snapshot_test!(snapshot_mode_arrow, |f| {
    f.click_mode(Mode::Arrow);
});
snapshot_test!(snapshot_mode_rectangle, |f| {
    f.click_mode(Mode::Rectangle);
});
snapshot_test!(snapshot_mode_text, |f| {
    f.click_mode(Mode::Text);
});

snapshot_test!(snapshot_drawn_picture, |f| {
    f.click_color(Color::Red);
    f.down(4, 1);
    f.drag(10, 3);
    f.up(14, 3);
    f.click_mode(Mode::Fill);
    f.click_color(Color::LightBlue);
    f.click(40, 6);
    f.click_mode(Mode::Rectangle);
    f.click_color(Color::Green);
    f.down(20, 1);
    f.drag(30, 5);
    f.up(30, 5);
    f.click_mode(Mode::Text);
    f.click_color(Color::Purple);
    f.click(22, 2);
    f.h.type_text("Hello ö");
    f.click_mode(Mode::Block);
});

snapshot_test!(snapshot_shape_preview, |f| {
    f.click_color(Color::Orange);
    f.click_mode(Mode::Rectangle);
    f.down(5, 1);
    f.drag(25, 6);
});

snapshot_test!(snapshot_arrow_preview, |f| {
    f.click_mode(Mode::Arrow);
    f.down(5, 1);
    f.drag(5, 7);
});

snapshot_test!(snapshot_text_cursor, |f| {
    f.click_mode(Mode::Text);
    f.click(10, 2);
    f.h.type_text("ab");
    f.h.send(Event::User(AppEvent::Tick(BLINK_ID)));
});

snapshot_test!(snapshot_text_cursor_other_blink_phase, |f| {
    f.click_mode(Mode::Text);
    f.click(10, 2);
    f.h.send(Event::User(AppEvent::Tick(BLINK_ID)));
    f.h.send(Event::User(AppEvent::Tick(BLINK_ID)));
});

// ---- differential test against 149165e:src/util/super_important_modules/module3.py ------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) % n
    }
}

fn wire(doc: &PaintDocument) -> String {
    let colors: String = doc
        .cells
        .iter()
        .map(|cell| char::from_digit(u32::from(cell.color.index()), 16).unwrap())
        .collect();
    let glyphs: String = doc
        .cells
        .iter()
        .map(|cell| {
            if cell.glyph == EMPTY_GLYPH {
                '.'
            } else {
                cell.glyph
            }
        })
        .collect();
    format!("{} {} {colors} {glyphs}", doc.width, doc.height)
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// One random operation: the line for the Python driver and the same thing done to the state.
fn random_op(rng: &mut Rng, s: &mut PaintState, w: u64, h: u64) -> String {
    const CHARS: [char; 12] = [
        'a', 'Z', ' ', '~', 'ö', 'ß', '│', '├', '\u{a0}', '\t', '€', '\n',
    ];
    const TEXTS: [&str; 5] = ["ab", "x\ny", "q\r\nz", "\n\n\n\n\n\n\n\n", "tree│├─└"];
    match rng.below(14) {
        0 => {
            let i = rng.below(6) as usize;
            s.set_mode(Mode::ALL[i]);
            format!("mode {i}")
        }
        1 => {
            let i = rng.below(12) as usize;
            s.set_color(Color::ALL[i]);
            format!("color {i}")
        }
        2..=7 => {
            let (name, kind) = match rng.below(4) {
                0 => ("down", Pointer::Down),
                1 | 2 => ("drag", Pointer::Drag),
                _ => ("up", Pointer::Up),
            };
            let (x, y) = (rng.below(w) as i32, rng.below(h) as i32);
            s.canvas_pointer(kind, x, y);
            format!("mouse {name} {x} {y}")
        }
        8 => {
            let (x, y) = (rng.below(w) as i32, rng.below(h) as i32);
            s.canvas_pointer(Pointer::Wheel, x, y);
            format!("mouse wheel {x} {y}")
        }
        9 | 10 => {
            let ch = CHARS[rng.below(CHARS.len() as u64) as usize];
            s.type_char(ch);
            format!("type {}", hex(&ch.to_string()))
        }
        11 => {
            let text = TEXTS[rng.below(TEXTS.len() as u64) as usize];
            if s.mode() == Mode::Text && s.cursor().is_none() {
                // Python crashes here (it unpacks `None`); Rust ignores the paste.
                return String::new();
            }
            s.paste(text);
            format!("paste {}", hex(text))
        }
        _ => {
            let (name, code) = [
                ("bs", KeyCode::Backspace),
                ("del", KeyCode::Delete),
                ("left", KeyCode::Left),
                ("right", KeyCode::Right),
                ("up", KeyCode::Up),
                ("down", KeyCode::Down),
            ][rng.below(6) as usize];
            s.key(Key::plain(code));
            name.to_owned()
        }
    }
}

#[test]
fn whole_sessions_end_with_the_same_canvas_as_the_python_editor() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut lines = Vec::new();
    let mut expected = Vec::new();
    for session in 0..60 {
        // Odd widths too: the last column has no partner for the brush.
        let (w, h) = (6 + rng.below(14), 3 + rng.below(7));
        let mut s = PaintState::new(
            PaintDocument::new(w as u16, h as u16),
            Path::new("session.paint"),
        );
        let color = rng.below(12) as usize;
        s.set_color(Color::ALL[color]);
        let first = wire(s.document());
        let mut ops = Vec::new();
        for _ in 0..(20 + session % 30) {
            ops.push(random_op(&mut rng, &mut s, w, h));
        }
        let cursor = s
            .cursor()
            .map_or("-".to_owned(), |(x, y)| format!("{x},{y}"));
        lines.push(format!("{first}|{color}|{}", ops.join(";")));
        expected.push(format!("{} {cursor}", wire(s.document())));
    }
    let answers = golden_answers(
        include_str!("../../../tests/fixtures/paint_golden_sessions.txt"),
        &lines,
    );
    for (i, (answer, expected)) in answers.iter().zip(&expected).enumerate() {
        assert_eq!(answer, expected, "session {i} differs\nops: {}", lines[i]);
    }
}
