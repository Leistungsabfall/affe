//! Tests of the headless paint code. The "differential" tests compare cell for cell with golden
//! answers of the real `149165e:src/util/super_important_modules/module3.py` of the Python implementation (`tests/fixtures/paint_golden_*.txt`).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use proptest::prelude::*;

use super::draw::*;
use super::format::{self, PaintError};
use super::model::*;
use super::{export_path, is_paint_path, load_with_size, save_path};
use crate::file::testutil::TempDir;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A document from rows of characters: `.` white, `#` black, `r` red, `b` blue (no glyphs).
fn doc_from(rows: &[&str]) -> PaintDocument {
    let height = rows.len() as u16;
    let width = rows[0].chars().count() as u16;
    let mut doc = PaintDocument::new(width, height);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let color = match ch {
                '.' => Color::White,
                '#' => Color::Black,
                'r' => Color::Red,
                'b' => Color::Blue,
                other => panic!("unknown cell {other}"),
            };
            doc.set(x as i32, y as i32, Cell::new(color));
        }
    }
    doc
}

/// The colours of a document as rows of characters (the inverse of [`doc_from`]).
fn show(doc: &PaintDocument) -> Vec<String> {
    doc.rows()
        .map(|row| {
            row.iter()
                .map(|cell| match cell.color {
                    Color::White => '.',
                    Color::Black => '#',
                    Color::Red => 'r',
                    Color::Blue => 'b',
                    other => other.name().chars().next().unwrap(),
                })
                .collect()
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// model
// ---------------------------------------------------------------------------------------------

#[test]
fn palette_matches_the_python_enum() {
    let expected = [
        "#333", "#888", "#fff", "#840", "#c00", "#f80", "#fc0", "#0c0", "#08c", "#00c", "#c0c",
        "#808",
    ];
    for (color, hex) in Color::ALL.into_iter().zip(expected) {
        assert_eq!(color.hex(), hex);
        assert_eq!(Color::from_hex(hex), Some(color));
        assert_eq!(Color::from_index(color.index()), Some(color));
    }
    assert_eq!(Color::from_hex("#123"), None);
    assert_eq!(Color::from_index(12), None);
    assert_eq!(Color::Orange.rgb(), (0xff, 0x88, 0x00));
    assert_eq!(Color::Black.rgb(), (0x33, 0x33, 0x33));
    assert_eq!(Color::LightBlue.name(), "light_blue");
}

#[test]
fn blank_canvas_for_a_terminal_follows_python() {
    // width: columns rounded up to even; rows: lines - 5 - 2.
    let doc = PaintDocument::blank_for_terminal(81, 30);
    assert_eq!((doc.width, doc.height), (82, 23));
    let doc = PaintDocument::blank_for_terminal(80, 24);
    assert_eq!((doc.width, doc.height), (80, 17));
    assert!(doc.cells.iter().all(|cell| *cell == Cell::default()));
    // A tiny terminal still gives a usable canvas.
    let doc = PaintDocument::blank_for_terminal(0, 3);
    assert_eq!((doc.width, doc.height), (2, 1));
}

#[test]
fn paint_path_is_a_case_sensitive_suffix_test() {
    for yes in [
        "a.paint",
        "a.paint.txt",
        "dir/x.paint",
        ".paint",
        "./x.paint.txt",
    ] {
        assert!(is_paint_path(Path::new(yes)), "{yes}");
    }
    for no in [
        "a.paint.bak",
        "a.PAINT",
        "a.txt",
        "paint",
        "a.paint.TXT",
        "chess.py",
        "a.paint.txt.bak",
    ] {
        assert!(!is_paint_path(Path::new(no)), "{no}");
    }
}

#[test]
fn save_and_export_paths() {
    assert_eq!(
        save_path(Path::new("d/a.paint.txt")),
        Path::new("d/a.paint")
    );
    assert_eq!(save_path(Path::new("d/a.paint")), Path::new("d/a.paint"));
    assert_eq!(
        export_path(Path::new("d/a.paint")),
        Path::new("d/a.paint.txt")
    );
}

// ---------------------------------------------------------------------------------------------
// bresenham
// ---------------------------------------------------------------------------------------------

#[test]
fn bresenham_basic_lines() {
    assert_eq!(bresenham(3, 4, 3, 4), vec![(3, 4)]);
    assert_eq!(
        bresenham(0, 0, 4, 0),
        vec![(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)]
    );
    assert_eq!(bresenham(2, 1, 2, 4), vec![(2, 1), (2, 2), (2, 3), (2, 4)]);
    assert_eq!(bresenham(0, 0, 3, 3), vec![(0, 0), (1, 1), (2, 2), (3, 3)]);
    // Shallow and steep slopes.
    assert_eq!(
        bresenham(0, 0, 4, 1),
        vec![(0, 0), (1, 0), (2, 1), (3, 1), (4, 1)]
    );
    assert_eq!(
        bresenham(0, 0, 1, 4),
        vec![(0, 0), (0, 1), (1, 2), (1, 3), (1, 4)]
    );
}

#[test]
fn bresenham_reversed_endpoints_and_negative_directions() {
    assert_eq!(
        bresenham(4, 0, 0, 0),
        vec![(4, 0), (3, 0), (2, 0), (1, 0), (0, 0)]
    );
    assert_eq!(bresenham(0, 3, 0, 0), vec![(0, 3), (0, 2), (0, 1), (0, 0)]);
    assert_eq!(bresenham(3, 3, 0, 0), vec![(3, 3), (2, 2), (1, 1), (0, 0)]);
    // The line back is not always the reverse of the line there (ties go the same way).
    assert_eq!(
        bresenham(4, 1, 0, 0),
        vec![(4, 1), (3, 1), (2, 0), (1, 0), (0, 0)]
    );
    assert_eq!(
        bresenham(0, 0, 4, 1),
        vec![(0, 0), (1, 0), (2, 1), (3, 1), (4, 1)]
    );
}

proptest! {
    #[test]
    fn bresenham_is_a_connected_path_between_the_endpoints(
        x0 in -50i32..50, y0 in -50i32..50, x1 in -50i32..50, y1 in -50i32..50,
    ) {
        let points = bresenham(x0, y0, x1, y1);
        prop_assert_eq!(points.first(), Some(&(x0, y0)));
        prop_assert_eq!(points.last(), Some(&(x1, y1)));
        prop_assert_eq!(points.len() as i32, (x1 - x0).abs().max((y1 - y0).abs()) + 1);
        for pair in points.windows(2) {
            prop_assert!((pair[1].0 - pair[0].0).abs() <= 1 && (pair[1].1 - pair[0].1).abs() <= 1);
            prop_assert!(pair[1] != pair[0]);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// flood fill
// ---------------------------------------------------------------------------------------------

#[test]
fn fill_empty_canvas_fills_everything() {
    let mut doc = PaintDocument::new(5, 3);
    flood_fill(&mut doc, 2, 1, Color::Red);
    assert!(doc.cells.iter().all(|cell| cell.color == Color::Red));
}

#[test]
fn fill_stops_at_walls_and_only_fills_the_region() {
    let mut doc = doc_from(&["..#..", "..#..", "..#.."]);
    flood_fill(&mut doc, 0, 0, Color::Red);
    assert_eq!(show(&doc), ["rr#..", "rr#..", "rr#.."]);
    // Diagonal neighbours are not connected.
    let mut doc = doc_from(&["#.", ".#"]);
    flood_fill(&mut doc, 1, 0, Color::Red);
    assert_eq!(show(&doc), ["#r", ".#"]);
}

#[test]
fn fill_enclosed_region() {
    let mut doc = doc_from(&[".....", ".###.", ".#.#.", ".###.", "....."]);
    flood_fill(&mut doc, 2, 2, Color::Blue);
    assert_eq!(show(&doc), [".....", ".###.", ".#b#.", ".###.", "....."]);
}

#[test]
fn fill_only_replaces_white_cells() {
    // Python: a start cell that is not white is never filled (nothing can be re-coloured).
    let mut doc = doc_from(&["##", "##"]);
    flood_fill(&mut doc, 0, 0, Color::Red);
    assert_eq!(show(&doc), ["##", "##"]);
    // The same colour, and white as the fill colour, do nothing.
    let mut doc = doc_from(&["rr", ".."]);
    flood_fill(&mut doc, 0, 0, Color::Red);
    flood_fill(&mut doc, 0, 1, Color::White);
    assert_eq!(show(&doc), ["rr", ".."]);
}

#[test]
fn fill_keeps_glyphs_and_goes_through_white_cells_with_glyphs() {
    let mut doc = PaintDocument::new(3, 1);
    doc.set(1, 0, Cell::with_glyph(Color::White, 'x'));
    doc.set(2, 0, Cell::with_glyph(Color::Black, 'y'));
    flood_fill(&mut doc, 0, 0, Color::Green);
    assert_eq!(doc.cell(0, 0), Some(&Cell::new(Color::Green)));
    assert_eq!(doc.cell(1, 0), Some(&Cell::with_glyph(Color::Green, 'x')));
    assert_eq!(doc.cell(2, 0), Some(&Cell::with_glyph(Color::Black, 'y')));
}

#[test]
fn fill_outside_the_canvas_does_nothing() {
    let mut doc = PaintDocument::new(3, 3);
    let before = doc.clone();
    for (x, y) in [(-1, 0), (0, -1), (3, 0), (0, 3), (99, 99)] {
        flood_fill(&mut doc, x, y, Color::Red);
    }
    assert_eq!(doc, before);
}

#[test]
fn fill_edges_and_one_by_one_canvas() {
    let mut doc = PaintDocument::new(1, 1);
    flood_fill(&mut doc, 0, 0, Color::Pink);
    assert_eq!(doc.cells, [Cell::new(Color::Pink)]);
    let mut doc = doc_from(&["...", "...", "..."]);
    flood_fill(&mut doc, 2, 2, Color::Red);
    assert!(show(&doc).iter().all(|row| row == "rrr"));
}

#[test]
fn fill_large_canvas_does_not_overflow_the_stack() {
    let mut doc = PaintDocument::new(1500, 1000);
    flood_fill(&mut doc, 0, 0, Color::Orange);
    assert!(doc.cells.iter().all(|cell| cell.color == Color::Orange));
    // A snake: the region is one long, thin path.
    let mut doc = PaintDocument::new(400, 400);
    for y in (1..400).step_by(2) {
        for x in 0..399 {
            doc.set(x + (y / 2 % 2), y, Cell::new(Color::Black));
        }
    }
    flood_fill(&mut doc, 0, 0, Color::Blue);
    assert_eq!(doc.cell(0, 0).unwrap().color, Color::Blue);
}

// ---------------------------------------------------------------------------------------------
// block brush
// ---------------------------------------------------------------------------------------------

#[test]
fn brush_paints_pairs_of_columns() {
    let mut doc = PaintDocument::new(6, 2);
    assert!(brush_stroke(&mut doc, None, (2, 0), Color::Red));
    assert_eq!(show(&doc), ["..rr..", "......"]);
    // An odd x paints its partner on the left.
    let mut doc = PaintDocument::new(6, 2);
    assert!(brush_stroke(&mut doc, None, (3, 1), Color::Red));
    assert_eq!(show(&doc), ["......", "..rr.."]);
}

#[test]
fn brush_stroke_interpolates_with_bresenham_and_clears_glyphs() {
    let mut doc = PaintDocument::new(8, 3);
    doc.set(2, 1, Cell::with_glyph(Color::Black, 'x'));
    assert!(brush_stroke(&mut doc, Some((0, 0)), (4, 2), Color::Blue));
    assert_eq!(show(&doc), ["bb......", "bbbb....", "..bbbb.."]);
    assert_eq!(doc.cell(2, 1), Some(&Cell::new(Color::Blue)));
}

#[test]
fn brush_at_the_odd_width_edge_stops_like_the_python_index_error() {
    // Width 5: column 4 is even, its partner column 5 does not exist.
    let mut doc = PaintDocument::new(5, 1);
    assert!(!brush_stroke(&mut doc, None, (4, 0), Color::Red));
    // The cell itself was painted before the partner failed (as in Python).
    assert_eq!(show(&doc), ["....r"]);
    // Outside the canvas: nothing is painted.
    let mut doc = PaintDocument::new(4, 2);
    assert!(!brush_stroke(&mut doc, None, (9, 9), Color::Red));
    assert!(!brush_stroke(&mut doc, Some((0, 0)), (4, 0), Color::Red));
    // The stroke from (0, 0) painted four columns, then failed at column 4 (partner missing).
    assert_eq!(show(&doc), ["rrrr", "...."]);
}

// ---------------------------------------------------------------------------------------------
// shapes
// ---------------------------------------------------------------------------------------------

fn cells_of(map: &ShapeCells) -> Vec<((i32, i32), char)> {
    map.iter().map(|(&k, &v)| (k, v)).collect()
}

#[test]
fn line_is_horizontal_unless_it_is_steeper_than_half_the_columns() {
    let doc = PaintDocument::new(20, 10);
    // 6 columns apart = 3 pairs, 3 rows: horizontal (diff_x >= diff_y).
    let line = shape_cells(&doc, Shape::Line, (0, 0), (6, 3), Color::Black);
    assert_eq!(line.len(), 7);
    assert!(
        line.iter()
            .all(|(&(_, y), &c)| y == 0 && c == HORIZONTAL_LINE)
    );
    // 4 columns apart = 2 pairs, 3 rows: vertical, at the start column, to the end row.
    let line = shape_cells(&doc, Shape::Line, (1, 0), (5, 3), Color::Black);
    assert_eq!(
        cells_of(&line),
        [((1, 0), '│'), ((1, 1), '│'), ((1, 2), '│'), ((1, 3), '│')]
    );
    // Right to left.
    let line = shape_cells(&doc, Shape::Line, (4, 2), (1, 2), Color::Black);
    assert_eq!(line.len(), 4);
}

#[test]
fn shapes_need_two_different_points_and_a_colour_that_is_not_white() {
    let doc = PaintDocument::new(10, 10);
    for shape in [Shape::Line, Shape::Arrow, Shape::Rectangle] {
        assert!(shape_cells(&doc, shape, (2, 2), (2, 2), Color::Black).is_empty());
        assert!(shape_cells(&doc, shape, (2, 2), (5, 5), Color::White).is_empty());
        assert!(!shape_cells(&doc, shape, (2, 2), (5, 5), Color::Black).is_empty());
    }
}

#[test]
fn arrow_has_a_head_at_the_end_and_none_at_the_start() {
    let doc = PaintDocument::new(20, 10);
    let right = shape_cells(&doc, Shape::Arrow, (1, 4), (5, 4), Color::Red);
    assert_eq!(
        cells_of(&right),
        [
            ((1, 4), '─'),
            ((2, 4), '─'),
            ((3, 4), '─'),
            ((4, 4), '─'),
            ((5, 4), '▸')
        ]
    );
    let left = shape_cells(&doc, Shape::Arrow, (5, 4), (3, 4), Color::Red);
    assert_eq!(
        cells_of(&left),
        [((3, 4), '◂'), ((4, 4), '─'), ((5, 4), '─')]
    );
    let down = shape_cells(&doc, Shape::Arrow, (2, 1), (2, 3), Color::Red);
    assert_eq!(
        cells_of(&down),
        [((2, 1), '│'), ((2, 2), '│'), ((2, 3), '▾')]
    );
    let up = shape_cells(&doc, Shape::Arrow, (2, 3), (2, 1), Color::Red);
    assert_eq!(cells_of(&up), [((2, 1), '▴'), ((2, 2), '│'), ((2, 3), '│')]);
}

#[test]
fn rectangle_has_crossings_at_the_corners() {
    let doc = PaintDocument::new(10, 10);
    let rect = shape_cells(&doc, Shape::Rectangle, (1, 1), (4, 3), Color::Black);
    let mut expected = ShapeCells::new();
    for c in [(1, 1), (4, 1), (1, 3), (4, 3)] {
        expected.insert(c, '┼');
    }
    for x in [2, 3] {
        expected.insert((x, 1), '─');
        expected.insert((x, 3), '─');
    }
    expected.insert((1, 2), '│');
    expected.insert((4, 2), '│');
    assert_eq!(rect, expected);
    // Dragged from the lower right to the upper left gives the same rectangle.
    assert_eq!(
        shape_cells(&doc, Shape::Rectangle, (4, 3), (1, 1), Color::Black),
        expected
    );
}

#[test]
fn crossing_an_existing_different_line_makes_a_crossing() {
    let mut doc = PaintDocument::new(10, 10);
    doc.set(3, 2, Cell::with_glyph(Color::Black, '│'));
    doc.set(4, 2, Cell::with_glyph(Color::Black, '─'));
    doc.set(5, 2, Cell::with_glyph(Color::Black, 'x'));
    let line = shape_cells(&doc, Shape::Line, (1, 2), (8, 2), Color::Red);
    assert_eq!(line[&(3, 2)], '┼'); // existing │ under a ─
    assert_eq!(line[&(4, 2)], '─'); // the same character stays
    assert_eq!(line[&(5, 2)], '─'); // other characters are overwritten
    apply_shape(&mut doc, &line, Color::Red);
    assert_eq!(doc.cell(3, 2), Some(&Cell::with_glyph(Color::Red, '┼')));
    assert_eq!(doc.cell(0, 2), Some(&Cell::default()));
}

#[test]
fn horizontal_degenerate_rectangle_matches_python() {
    // A rectangle of height 0: both horizontal sides are the same row.
    let doc = PaintDocument::new(10, 3);
    let rect = shape_cells(&doc, Shape::Rectangle, (1, 1), (4, 1), Color::Black);
    assert_eq!(
        cells_of(&rect),
        [((1, 1), '┼'), ((2, 1), '─'), ((3, 1), '─'), ((4, 1), '┼')]
    );
}

// ---------------------------------------------------------------------------------------------
// text tool
// ---------------------------------------------------------------------------------------------

#[test]
fn typing_places_glyphs_and_advances() {
    let mut doc = PaintDocument::new(4, 2);
    let mut cursor = (0, 0);
    for ch in "ab€ö".chars() {
        if let Some(next) = type_char(&mut doc, cursor, ch, Color::Red) {
            cursor = next;
        }
    }
    // `€` is not typable; at the last column the cursor stays.
    assert_eq!(cursor, (3, 0));
    assert_eq!(doc.cell(0, 0), Some(&Cell::with_glyph(Color::Red, 'a')));
    assert_eq!(doc.cell(1, 0), Some(&Cell::with_glyph(Color::Red, 'b')));
    assert_eq!(doc.cell(2, 0), Some(&Cell::with_glyph(Color::Red, 'ö')));
    assert_eq!(doc.cell(3, 0), Some(&Cell::default()));
    // A space makes the cell white; a no-break space is stored as a space.
    assert_eq!(type_char(&mut doc, (0, 1), ' ', Color::Red), Some((1, 1)));
    assert_eq!(doc.cell(0, 1), Some(&Cell::with_glyph(Color::White, ' ')));
    assert_eq!(
        type_char(&mut doc, (1, 1), '\u{a0}', Color::Red),
        Some((2, 1))
    );
    assert_eq!(doc.cell(1, 1), Some(&Cell::with_glyph(Color::White, ' ')));
}

#[test]
fn typable_characters() {
    for ch in [
        'a', 'Z', '0', '~', ' ', 'ö', 'Ä', 'ß', '│', '├', '─', '└', '\u{a0}',
    ] {
        assert!(is_typable(ch), "{ch:?}");
    }
    for ch in ['\t', '\n', '\r', '\x0b', '\x0c', '€', '🐒', '█', '◂', '\0'] {
        assert!(!is_typable(ch), "{ch:?}");
    }
}

#[test]
fn backspace_and_delete_clear_to_white() {
    let mut doc = PaintDocument::new(3, 1);
    doc.set(0, 0, Cell::with_glyph(Color::Red, 'a'));
    doc.set(1, 0, Cell::with_glyph(Color::Red, 'b'));
    assert_eq!(backspace(&mut doc, (0, 0)), None);
    assert_eq!(backspace(&mut doc, (2, 0)), Some((1, 0)));
    assert_eq!(doc.cell(1, 0), Some(&Cell::default()));
    delete_at(&mut doc, (0, 0));
    assert_eq!(doc.cell(0, 0), Some(&Cell::default()));
}

#[test]
fn paste_starts_each_line_in_the_column_where_it_started_and_crlf_skips_a_row() {
    let mut doc = PaintDocument::new(6, 5);
    let end = paste_text(&mut doc, (2, 0), "ab\ncd", Color::Black);
    assert_eq!(end, (4, 1));
    assert_eq!(doc.cell(2, 0).unwrap().glyph, 'a');
    assert_eq!(doc.cell(2, 1).unwrap().glyph, 'c');
    // `\r\n` moves down twice, as in Python.
    let mut doc = PaintDocument::new(6, 5);
    paste_text(&mut doc, (0, 0), "a\r\nb", Color::Black);
    assert_eq!(doc.cell(0, 2).unwrap().glyph, 'b');
    // The paste stops at the last row.
    let mut doc = PaintDocument::new(6, 2);
    paste_text(&mut doc, (0, 1), "a\nb", Color::Black);
    assert_eq!(doc.cell(0, 1).unwrap().glyph, 'a');
    assert_eq!(doc.cells.iter().filter(|c| c.glyph == 'b').count(), 0);
}

#[test]
fn cursor_movement_stops_at_the_edges() {
    let doc = PaintDocument::new(3, 2);
    assert_eq!(cursor_left((0, 0)), (0, 0));
    assert_eq!(cursor_left((2, 1)), (1, 1));
    assert_eq!(cursor_right(&doc, (2, 0)), (2, 0));
    assert_eq!(cursor_right(&doc, (1, 0)), (2, 0));
    assert_eq!(cursor_up((1, 0)), (1, 0));
    assert_eq!(cursor_down(&doc, (1, 1)), (1, 1));
    assert_eq!(cursor_down(&doc, (1, 0)), (1, 1));
}

// ---------------------------------------------------------------------------------------------
// the new format
// ---------------------------------------------------------------------------------------------

fn sample_doc() -> PaintDocument {
    let mut doc = PaintDocument::new(6, 3);
    doc.set(0, 0, Cell::new(Color::Black));
    doc.set(1, 1, Cell::with_glyph(Color::Red, 'x'));
    doc.set(2, 2, Cell::with_glyph(Color::White, ' '));
    doc.set(5, 2, Cell::with_glyph(Color::Purple, '🐒'));
    doc.set(4, 0, Cell::with_glyph(Color::LightBlue, 'ö'));
    doc
}

#[test]
fn new_format_round_trips_and_is_bzip2() {
    let doc = sample_doc();
    let bytes = format::encode(&doc);
    assert!(bytes.starts_with(b"BZh"));
    assert_eq!(format::decode(&bytes).unwrap(), doc);
    let raw = format::encode_raw(&doc);
    assert!(raw.starts_with(b"AFFEPAINT\x01"));
    assert_eq!(format::decode_raw(&raw).unwrap(), doc);
}

#[test]
fn new_format_round_trips_small_and_large_canvases() {
    let one = PaintDocument::new(1, 1);
    assert_eq!(format::decode(&format::encode(&one)).unwrap(), one);
    let mut big = PaintDocument::new(1000, 600);
    flood_fill(&mut big, 0, 0, Color::Yellow);
    big.set(999, 599, Cell::with_glyph(Color::Pink, '█'));
    assert_eq!(format::decode(&format::encode(&big)).unwrap(), big);
}

#[test]
fn new_format_file_round_trip_through_load_with_size() {
    let dir = TempDir::new();
    let path = dir.join("art.paint");
    let doc = sample_doc();
    format::save_paint(&path, &doc).unwrap();
    assert_eq!(load_with_size(&path, 80, 24).unwrap(), doc);
    assert_eq!(format::load_paint(&path).unwrap(), doc);
}

fn damaged_raw(edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut raw = format::encode_raw(&PaintDocument::new(2, 2));
    edit(&mut raw);
    bz2(&raw)
}

fn bz2(data: &[u8]) -> Vec<u8> {
    let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::new(1));
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn damaged_new_format_is_an_error() {
    // A newer version.
    let error = format::decode(&damaged_raw(|raw| raw[9] = 2)).unwrap_err();
    assert!(
        matches!(error, PaintError::UnsupportedVersion(2)),
        "{error}"
    );
    // Wrong length, colour out of range, invalid code point, zero size, header cut off.
    assert!(matches!(
        format::decode(&damaged_raw(|raw| raw.truncate(raw.len() - 1))),
        Err(PaintError::Format(_))
    ));
    assert!(matches!(
        format::decode(&damaged_raw(|raw| raw.push(0))),
        Err(PaintError::Format(_))
    ));
    assert!(matches!(
        format::decode(&damaged_raw(|raw| raw[14] = 12)),
        Err(PaintError::Format(_))
    ));
    assert!(matches!(
        format::decode(&damaged_raw(
            |raw| raw[18..22].copy_from_slice(&0xd800u32.to_le_bytes())
        )),
        Err(PaintError::Format(_))
    ));
    assert!(matches!(
        format::decode(&damaged_raw(
            |raw| raw[10..12].copy_from_slice(&0u16.to_le_bytes())
        )),
        Err(PaintError::Format(_))
    ));
    assert!(matches!(
        format::decode(&damaged_raw(|raw| raw.truncate(12))),
        Err(PaintError::Format(_))
    ));
    // The size field claims more cells than the limit.
    let mut raw = format::encode_raw(&PaintDocument::new(2, 2));
    raw[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
    raw[12..14].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(matches!(
        format::decode(&bz2(&raw)),
        Err(PaintError::Format(_))
    ));
}

fn arb_document() -> impl Strategy<Value = PaintDocument> {
    (1u16..12, 1u16..8).prop_flat_map(|(width, height)| {
        let count = usize::from(width) * usize::from(height);
        proptest::collection::vec((0u8..12, any::<char>(), any::<bool>()), count).prop_map(
            move |cells| {
                let cells = cells
                    .into_iter()
                    .map(|(color, glyph, has_glyph)| Cell {
                        color: Color::from_index(color).unwrap(),
                        glyph: if has_glyph { glyph } else { EMPTY_GLYPH },
                    })
                    .collect();
                PaintDocument::from_cells(width, height, cells).unwrap()
            },
        )
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn new_format_round_trips_random_canvases(doc in arb_document()) {
        prop_assert_eq!(format::decode(&format::encode(&doc)).unwrap(), doc);
    }

    #[test]
    fn fill_changes_only_white_cells_to_the_fill_colour(
        doc in arb_document(), color in 0u8..12, x in 0i32..12, y in 0i32..8,
    ) {
        let color = Color::from_index(color).unwrap();
        let mut filled = doc.clone();
        flood_fill(&mut filled, x, y, color);
        for (before, after) in doc.cells.iter().zip(&filled.cells) {
            prop_assert_eq!(before.glyph, after.glyph);
            if before != after {
                prop_assert_eq!(before.color, Color::White);
                prop_assert_eq!(after.color, color);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// .paint.txt
// ---------------------------------------------------------------------------------------------

#[test]
fn text_is_read_with_the_python_rules() {
    let doc = format::parse_text("█ a\n██\n").unwrap();
    // The width is the first line plus one (the newline Python counted).
    assert_eq!((doc.width, doc.height), (4, 2));
    assert_eq!(doc.cell(0, 0), Some(&Cell::new(Color::Black)));
    assert_eq!(doc.cell(1, 0), Some(&Cell::new(Color::White)));
    assert_eq!(doc.cell(2, 0), Some(&Cell::with_glyph(Color::Black, 'a')));
    assert_eq!(doc.cell(3, 0), Some(&Cell::default()));
    // Shorter lines: the rest stays white (Python crashed).
    assert_eq!(doc.cell(2, 1), Some(&Cell::default()));
}

#[test]
fn text_edge_cases() {
    // CRLF, CR and LF all end lines; a missing final newline is fine.
    let doc = format::parse_text("ab\r\ncd\ref").unwrap();
    assert_eq!((doc.width, doc.height), (3, 3));
    assert_eq!(doc.cell(1, 2).unwrap().glyph, 'f');
    // Longer lines are cut to the width of the first line.
    let doc = format::parse_text("a\nbcd\n").unwrap();
    assert_eq!((doc.width, doc.height), (2, 2));
    assert_eq!(doc.cell(0, 1).unwrap().glyph, 'b');
    // A first line without newline keeps its last character.
    let doc = format::parse_text("xyz").unwrap();
    assert_eq!((doc.width, doc.height), (4, 1));
    assert_eq!(doc.cell(2, 0).unwrap().glyph, 'z');
    // An empty first line.
    assert_eq!(format::parse_text("\nab").unwrap().width, 1);
    // No lines at all: an error (the caller treats a 0-byte file as new).
    assert!(matches!(format::parse_text(""), Err(PaintError::Text(_))));
}

#[test]
fn text_export_is_the_bounding_box_of_the_content() {
    let mut doc = PaintDocument::new(10, 6);
    assert_eq!(format::export_text(&doc), "");
    doc.set(2, 1, Cell::new(Color::Red));
    doc.set(3, 1, Cell::new(Color::Red));
    doc.set(3, 3, Cell::with_glyph(Color::White, 'x'));
    doc.set(2, 2, Cell::with_glyph(Color::White, ' '));
    assert_eq!(format::export_text(&doc), "██\n  \n x\n");
}

#[test]
fn text_export_starts_at_the_middle_column_if_all_content_is_right_of_it() {
    // Python initialises min_x with width // 2; kept for identical output.
    let mut doc = PaintDocument::new(10, 2);
    doc.set(8, 0, Cell::new(Color::Black));
    assert_eq!(format::export_text(&doc), "   █\n");
}

#[test]
fn text_round_trips_through_the_export() {
    let doc = format::parse_text("█ █ a\n ██ b\n").unwrap();
    let exported = format::export_text(&doc);
    assert_eq!(exported, "█ █ a\n ██ b\n");
    assert_eq!(
        format::export_text(&format::parse_text(&exported).unwrap()),
        exported
    );
}

#[test]
fn text_files_and_startup_defaults() {
    let dir = TempDir::new();
    // A missing file, and an empty file, give a blank canvas of the terminal size.
    let blank = PaintDocument::blank_for_terminal(81, 30);
    assert_eq!(
        load_with_size(&dir.join("new.paint"), 81, 30).unwrap(),
        blank
    );
    assert_eq!(
        load_with_size(&dir.join("new.paint.txt"), 81, 30).unwrap(),
        blank
    );
    std::fs::write(dir.join("empty.paint"), b"").unwrap();
    assert_eq!(
        load_with_size(&dir.join("empty.paint"), 81, 30).unwrap(),
        blank
    );
    // A text canvas.
    std::fs::write(dir.join("a.paint.txt"), "█a\n").unwrap();
    let doc = load_with_size(&dir.join("a.paint.txt"), 81, 30).unwrap();
    assert_eq!(doc.cell(1, 0).unwrap().glyph, 'a');
    // Invalid UTF-8 is an error.
    std::fs::write(dir.join("bad.paint.txt"), [0xff, 0xfe, b'\n']).unwrap();
    assert!(matches!(
        load_with_size(&dir.join("bad.paint.txt"), 81, 30),
        Err(PaintError::Text(_))
    ));
}

// ---------------------------------------------------------------------------------------------
// legacy import
// ---------------------------------------------------------------------------------------------

/// `W H colors glyphs` as in the golden files (`.` = no glyph).
fn parse_wire(line: &str) -> (PaintDocument, String) {
    let mut fields = line.splitn(4, ' ');
    let width: u16 = fields.next().unwrap().parse().unwrap();
    let height: u16 = fields.next().unwrap().parse().unwrap();
    let colors = fields.next().unwrap();
    let rest = fields.next().unwrap_or("");
    let count = usize::from(width) * usize::from(height);
    let glyphs: Vec<char> = rest.chars().take(count).collect();
    let tail: String = rest.chars().skip(count).collect();
    let cells = colors
        .chars()
        .zip(glyphs)
        .map(|(color, glyph)| Cell {
            color: Color::from_index(color.to_digit(16).unwrap() as u8).unwrap(),
            glyph: if glyph == '.' { EMPTY_GLYPH } else { glyph },
        })
        .collect();
    (
        PaintDocument::from_cells(width, height, cells).unwrap(),
        tail,
    )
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

#[test]
fn legacy_files_written_by_the_python_editor_import_cell_for_cell() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "bz2") {
            continue;
        }
        let expected = std::fs::read_to_string(path.with_extension("expected")).unwrap();
        let (expected, _) = parse_wire(expected.trim_end_matches('\n'));
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let doc = format::decode(&std::fs::read(&path).unwrap())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(doc, expected, "{name}");
        // Through the startup path as a `.paint` file, too.
        let dir = TempDir::new();
        std::fs::copy(&path, dir.join("old.paint")).unwrap();
        assert_eq!(
            load_with_size(&dir.join("old.paint"), 80, 24).unwrap(),
            expected
        );
        checked += 1;
    }
    // tiny and all_colors, in the default protocol of the generating Python and 2, 3, 4, 5.
    assert_eq!(checked, 10);
}

#[test]
fn legacy_fixture_spot_checks() {
    let tiny =
        format::decode(&std::fs::read(fixtures_dir().join("legacy_tiny_p4.bz2")).unwrap()).unwrap();
    assert_eq!((tiny.width, tiny.height), (6, 3));
    assert_eq!(tiny.cell(0, 0), Some(&Cell::new(Color::Black)));
    assert_eq!(tiny.cell(2, 1), Some(&Cell::with_glyph(Color::Red, 'x')));
    assert_eq!(tiny.cell(3, 1), Some(&Cell::with_glyph(Color::White, ' ')));
    assert_eq!(tiny.cell(5, 2), Some(&Cell::with_glyph(Color::Blue, '┼')));
    let all =
        format::decode(&std::fs::read(fixtures_dir().join("legacy_all_colors_p3.bz2")).unwrap())
            .unwrap();
    for (i, color) in Color::ALL.into_iter().enumerate() {
        assert_eq!(all.cell(2 * i as i32, 0), Some(&Cell::new(color)));
        assert_eq!(all.cell(2 * i as i32 + 1, 0), Some(&Cell::new(color)));
        assert_eq!(
            all.cell(2 * i as i32, 1),
            Some(&Cell::with_glyph(color, '█'))
        );
    }
    assert_eq!(all.cell(0, 3), Some(&Cell::with_glyph(Color::Green, '🐒')));
    assert_eq!(
        all.cell(8, 2),
        Some(&Cell::with_glyph(Color::Purple, '\u{a0}'))
    );
}

fn fixture_pickle() -> Vec<u8> {
    use std::io::Read;
    let bytes = std::fs::read(fixtures_dir().join("legacy_tiny_p4.bz2")).unwrap();
    let mut raw = Vec::new();
    bzip2::read::BzDecoder::new(&bytes[..])
        .read_to_end(&mut raw)
        .unwrap();
    raw
}

fn legacy_error(bytes: &[u8]) -> String {
    match format::decode(bytes) {
        Err(error) => error.to_string(),
        Ok(doc) => panic!("accepted a corrupt file: {doc:?}"),
    }
}

#[test]
fn corrupt_legacy_files_are_errors() {
    let good = std::fs::read(fixtures_dir().join("legacy_tiny_p4.bz2")).unwrap();
    // Truncated bzip2 stream.
    assert!(matches!(
        format::decode(&good[..good.len() / 2]),
        Err(PaintError::Compression(_))
    ));
    assert!(matches!(
        format::decode(&good[..3]),
        Err(PaintError::Compression(_))
    ));
    // Bytes that are no bzip2 at all.
    let noise: Vec<u8> = (0..200u32).map(|i| (i * 73 + 41) as u8).collect();
    assert!(matches!(
        format::decode(&noise),
        Err(PaintError::Compression(_))
    ));
    assert!(matches!(
        format::decode(b""),
        Err(PaintError::Compression(_))
    ));
    // Valid bzip2 around garbage, or around a cut-off pickle.
    assert!(matches!(
        format::decode(&bz2(b"this is not a pickle")),
        Err(PaintError::Legacy(_))
    ));
    assert!(matches!(
        format::decode(&bz2(&[])),
        Err(PaintError::Legacy(_))
    ));
    let pickle = fixture_pickle();
    for cut in [1, 2, 10, pickle.len() / 2, pickle.len() - 1] {
        assert!(
            matches!(
                format::decode(&bz2(&pickle[..cut])),
                Err(PaintError::Legacy(_))
            ),
            "cut at {cut}"
        );
    }
}

#[test]
fn pickles_of_other_classes_are_rejected_and_nothing_runs() {
    let dir = TempDir::new();
    let marker = dir.join("pwned");
    let command = format!("touch {}", marker.display());
    // `os.system(command)` through protocol 2 (GLOBAL) and 4 (STACK_GLOBAL).
    let mut exploit = b"\x80\x02cos\nsystem\nX".to_vec();
    exploit.extend((command.len() as u32).to_le_bytes());
    exploit.extend(command.as_bytes());
    exploit.extend(b"\x85R.");
    let message = legacy_error(&bz2(&exploit));
    assert!(message.contains("os.system"), "{message}");
    let mut exploit4 = b"\x80\x04\x8c\x08builtins\x8c\x04eval\x93".to_vec();
    exploit4.extend(b"\x8c\x01x\x85R.");
    let message = legacy_error(&bz2(&exploit4));
    assert!(message.contains("builtins.eval"), "{message}");
    assert!(!marker.exists());
    // A `Cell` of some other module, and unknown names in module3.
    assert!(legacy_error(&bz2(b"\x80\x04\x8c\x05other\x8c\x04Cell\x93.")).contains("other.Cell"));
    assert!(
        legacy_error(&bz2(b"\x80\x04\x8c\x07module3\x8c\x05Style\x93.")).contains("module3.Style")
    );
}

#[test]
fn pickles_of_the_wrong_structure_are_rejected() {
    // Every pickle below is well formed, but is not a rectangular list of rows of Cells.
    let board = |rows: &[&[Vec<u8>]]| {
        let mut out = b"\x80\x04]".to_vec();
        out.push(b'(');
        for row in rows {
            out.push(b']');
            out.push(b'(');
            for c in *row {
                out.extend(c);
            }
            out.extend(b"e");
        }
        out.extend(b"e.");
        out
    };
    let good_cell = |color: &str| -> Vec<u8> {
        let mut out = b"\x8c\x07module3\x8c\x04Cell\x93)\x81}(\x8c\x05color\x8c".to_vec();
        out.push(color.len() as u8);
        out.extend(color.as_bytes());
        out.extend(b"\x8c\x04char\x8c\x00u\x62");
        out
    };
    let ok = board(&[&[good_cell("#fff"), good_cell("#333")]]);
    let doc = format::decode(&bz2(&ok)).expect("the hand-made pickle is valid");
    assert_eq!((doc.width, doc.height), (2, 1));
    assert_eq!(doc.cell(1, 0), Some(&Cell::new(Color::Black)));

    // An unknown colour value.
    assert!(legacy_error(&bz2(&board(&[&[good_cell("#123")]]))).contains("#123"));
    // Ragged rows.
    let ragged = board(&[
        &[good_cell("#fff"), good_cell("#fff")],
        &[good_cell("#fff")],
    ]);
    assert!(legacy_error(&bz2(&ragged)).contains("row 2"));
    // No rows, or empty rows.
    assert!(matches!(
        format::decode(&bz2(b"\x80\x04].")),
        Err(PaintError::Legacy(_))
    ));
    assert!(matches!(
        format::decode(&bz2(&board(&[&[]]))),
        Err(PaintError::Legacy(_))
    ));
    // Top-level values of another type; a row that is not a list; cells that are not Cells.
    for pickle in [
        &b"\x80\x04}."[..],
        b"\x80\x04N.",
        b"\x80\x04\x8c\x01a.",
        b"\x80\x04](K\x01e.",
        b"\x80\x04]()e.", // a list holding a tuple
        b"\x80\x04](](K\x01ee.",
    ] {
        assert!(
            matches!(format::decode(&bz2(pickle)), Err(PaintError::Legacy(_))),
            "{pickle:?}"
        );
    }
    // A Cell that was never built, or has no `char`.
    let unbuilt = b"\x80\x04](](\x8c\x07module3\x8c\x04Cell\x93)\x81ee.";
    assert!(legacy_error(&bz2(unbuilt)).contains("complete Cell"));
    let no_char =
        b"\x80\x04](](\x8c\x07module3\x8c\x04Cell\x93)\x81}(\x8c\x05color\x8c\x04#fffubee.";
    assert!(legacy_error(&bz2(no_char)).contains("lacks"));
}

#[test]
fn malformed_pickle_streams_are_errors() {
    for pickle in [
        &b"\x80\x09N."[..],                                // unknown protocol
        b"\x80\x04.",                                      // STOP on an empty stack
        b"\x80\x04N",                                      // no STOP
        b"\x80\x04h\x05.",                                 // a memo slot that was never written
        b"\x80\x04X\xff\xff\xff\xffab.",                   // a string longer than the data
        b"\x80\x04\x8c\x02\xff\xfe.",                      // a string that is not UTF-8
        b"\x80\x04e.",                                     // APPENDS without MARK
        b"\x80\x04(a.",                                    // APPEND from a mark
        b"\x80\x04\x8d\xff\xff\xff\xff\xff\xff\xff\xffx.", // a huge 8-byte length
        b"(lp0\n.",                                        // protocol 0 text opcodes
        b"\x80\x04N\x81.",                                 // NEWOBJ without operands
        b"\x80\x04NN\x81.",                                // NEWOBJ of None
        b"\x80\x04N}b.",                                   // BUILD on None
        b"\x80\x04N)R.",                                   // REDUCE of None
    ] {
        assert!(
            matches!(format::decode(&bz2(pickle)), Err(PaintError::Legacy(_))),
            "{pickle:?}"
        );
    }
}

#[test]
fn very_deep_pickles_do_not_overflow_the_stack() {
    let mut pickle = b"\x80\x04N".to_vec();
    pickle.extend(std::iter::repeat_n(0x85u8, 1_000_000)); // 1M nested one-tuples
    pickle.push(b'.');
    assert!(matches!(
        format::decode(&bz2(&pickle)),
        Err(PaintError::Legacy(_))
    ));
    // 300k nested lists: N marks, an empty list, then N LIST opcodes.
    let mut nested = b"\x80\x04".to_vec();
    nested.extend(std::iter::repeat_n(b'(', 300_000));
    nested.push(b']');
    nested.extend(std::iter::repeat_n(b'l', 300_000));
    nested.push(b'.');
    assert!(format::decode(&bz2(&nested)).is_err());
}

#[test]
fn a_board_larger_than_the_limit_is_rejected_before_it_is_built() {
    // A list of 3000 rows, each the same shared 3000-cell row: 9M cells in a few KB of pickle.
    let mut pickle = b"\x80\x04]\x94(".to_vec(); // list, memoised as 0 (the outer list) ...
    pickle.extend(b"]\x94(".iter()); // the shared row: memo 1
    for _ in 0..3000 {
        pickle.extend(b"N"); // None is no Cell, but the size check comes first
    }
    pickle.extend(b"e");
    for _ in 0..2999 {
        pickle.extend(b"h\x01");
    }
    pickle.extend(b"e.");
    let message = legacy_error(&bz2(&pickle));
    assert!(message.contains("too large"), "{message}");
}

// ---------------------------------------------------------------------------------------------
// differential tests against the real 149165e:src/util/super_important_modules/module3.py
// ---------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo) as u64) as i32
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }
}

/// A random document; `glyphs` are drawn from `alphabet` (empty glyph most of the time).
fn random_document(rng: &mut Rng, alphabet: &[char], mostly_white: bool) -> PaintDocument {
    let width = rng.range(1, 10) as u16;
    let height = rng.range(1, 8) as u16;
    let mut doc = PaintDocument::new(width, height);
    for cell in &mut doc.cells {
        let colored = !mostly_white || rng.below(5) == 0;
        if colored {
            cell.color = Color::from_index(rng.below(12) as u8).unwrap();
        } else if rng.below(3) != 0 {
            cell.color = Color::White;
        }
        if !alphabet.is_empty() && rng.below(3) == 0 {
            cell.glyph = rng.pick(alphabet);
        }
    }
    doc
}

/// The answers of the Python implementation (`149165e:src/util/super_important_modules/module3.py`) to `lines`, one per
/// line, from a golden file of `tests/fixtures/` (see its README). The first line of the golden file
/// is the FNV-1a hash of the request lines, so a change of the generated cases is reported instead of
/// compared against answers to other questions.
pub(super) fn golden_answers(golden: &str, lines: &[String]) -> Vec<String> {
    let hash = lines
        .join("\n")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    let mut golden_lines = golden.lines();
    assert_eq!(
        golden_lines.next(),
        Some(format!("inputs-fnv1a: {hash:016x}").as_str()),
        "the generated cases changed: regenerate the golden file (tests/fixtures/README.md)"
    );
    let answers: Vec<String> = golden_lines.map(str::to_owned).collect();
    assert_eq!(answers.len(), lines.len(), "one answer per case");
    answers
}

const LINE_CHARS: [char; 8] = ['│', '─', '┼', '◂', '▸', '▴', '▾', 'a'];

#[test]
fn drawing_matches_the_python_implementation() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut cases: Vec<String> = Vec::new();
    // What to do with the Python answer, per case.
    enum Check {
        Bresenham(Vec<(i32, i32)>),
        Document(PaintDocument),
        Shape(ShapeCells),
    }
    let mut checks: Vec<(String, Check)> = Vec::new();

    for _ in 0..300 {
        let (x0, y0, x1, y1) = (
            rng.range(-20, 60),
            rng.range(-20, 60),
            rng.range(-20, 60),
            rng.range(-20, 60),
        );
        let (x1, y1) = if rng.below(10) == 0 {
            (x0, y0)
        } else {
            (x1, y1)
        };
        cases.push(format!("bres {x0} {y0} {x1} {y1}"));
        checks.push((
            "bresenham".into(),
            Check::Bresenham(bresenham(x0, y0, x1, y1)),
        ));
    }
    for _ in 0..200 {
        let doc = random_document(&mut rng, &['a', 'x'], true);
        let color = Color::from_index(rng.below(12) as u8).unwrap();
        let (x, y) = (
            rng.range(0, i32::from(doc.width)),
            rng.range(0, i32::from(doc.height)),
        );
        cases.push(format!("fill {} {} {x} {y}", wire(&doc), color.index()));
        let mut expected = doc.clone();
        flood_fill(&mut expected, x, y, color);
        checks.push((
            format!("fill {x},{y} {color:?} on {}", wire(&doc)),
            Check::Document(expected),
        ));
    }
    for _ in 0..300 {
        let doc = random_document(&mut rng, &['a', '│'], false);
        let color = Color::from_index(rng.below(12) as u8).unwrap();
        let (x1, y1) = (
            rng.range(0, i32::from(doc.width)),
            rng.range(0, i32::from(doc.height)),
        );
        let from = (rng.below(4) != 0).then(|| {
            (
                rng.range(0, i32::from(doc.width)),
                rng.range(0, i32::from(doc.height)),
            )
        });
        let (fx, fy) = from.unwrap_or((-1, -1));
        cases.push(format!(
            "brush {} {} {fx} {fy} {x1} {y1}",
            wire(&doc),
            color.index()
        ));
        let mut expected = doc.clone();
        brush_stroke(&mut expected, from, (x1, y1), color);
        checks.push((
            format!("brush {from:?}->{x1},{y1} on {}", wire(&doc)),
            Check::Document(expected),
        ));
    }
    for (name, shape) in [
        ("rect", Shape::Rectangle),
        ("arrow", Shape::Arrow),
        ("line", Shape::Line),
    ] {
        for round in 0..150 {
            let doc = random_document(&mut rng, &LINE_CHARS, false);
            let color = Color::from_index(rng.below(12) as u8).unwrap();
            let start = (
                rng.range(0, i32::from(doc.width)),
                rng.range(0, i32::from(doc.height)),
            );
            let end = if rng.below(12) == 0 {
                start
            } else {
                (
                    rng.range(0, i32::from(doc.width)),
                    rng.range(0, i32::from(doc.height)),
                )
            };
            let line = format!(
                "{} {} {} {} {}",
                color.index(),
                start.0,
                start.1,
                end.0,
                end.1
            );
            if round % 2 == 0 {
                cases.push(format!("{name} {} {line}", wire(&doc)));
                checks.push((
                    format!("{name} {line} on {}", wire(&doc)),
                    Check::Shape(shape_cells(&doc, shape, start, end, color)),
                ));
            } else {
                // The whole mouse path: press at the start, release at the end.
                cases.push(format!("shape_apply {} {line} {name}", wire(&doc)));
                let mut expected = doc.clone();
                let cells = shape_cells(&doc, shape, start, end, color);
                apply_shape(&mut expected, &cells, color);
                checks.push((
                    format!("apply {name} {line} on {}", wire(&doc)),
                    Check::Document(expected),
                ));
            }
        }
    }

    let answers = golden_answers(
        include_str!("../../../tests/fixtures/paint_golden_drawing.txt"),
        &cases,
    );
    for ((what, check), answer) in checks.into_iter().zip(answers) {
        match check {
            Check::Bresenham(points) => {
                let expected: Vec<String> =
                    points.iter().map(|(x, y)| format!("{x},{y}")).collect();
                assert_eq!(answer, expected.join(" "), "{what}");
            }
            Check::Document(expected) => assert_eq!(parse_wire(&answer).0, expected, "{what}"),
            Check::Shape(cells) => {
                let expected: Vec<String> = cells
                    .iter()
                    .map(|(&(x, y), &c)| format!("{x},{y},{c}"))
                    .collect();
                assert_eq!(answer, expected.join(" "), "{what}");
            }
        }
    }
}

#[test]
fn text_tool_and_export_match_the_python_implementation() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let typed_alphabet = [
        'a', 'Z', ' ', 'ö', 'Ä', '€', '\u{a0}', '│', '█', '\t', '1', '~', '🐒', 'ß',
    ];
    let paste_alphabet = ['a', 'b', '\n', '\r', ' ', 'ö', '€', '│', 'c', '\n'];
    let mut cases = Vec::new();
    let mut expected = Vec::new();
    for _ in 0..120 {
        let doc = random_document(&mut rng, &['a', 'ö', '│'], true);
        let color = Color::from_index(rng.below(12) as u8).unwrap();
        let cursor = (
            rng.range(0, i32::from(doc.width)),
            rng.range(0, i32::from(doc.height)),
        );
        let kind = rng.below(4);
        let (name, text) = match kind {
            0 => (
                "type",
                (0..rng.below(8))
                    .map(|_| rng.pick(&typed_alphabet))
                    .collect::<String>(),
            ),
            1 => (
                "paste",
                (0..rng.below(14))
                    .map(|_| rng.pick(&paste_alphabet))
                    .collect::<String>(),
            ),
            2 => ("backspace", String::new()),
            _ => ("delete", String::new()),
        };
        let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
        cases.push(format!(
            "{name} {} {} {} {} {}",
            wire(&doc),
            color.index(),
            cursor.0,
            cursor.1,
            if hex.is_empty() { "00" } else { &hex }
        ));
        // `backspace`/`delete` ignore the text; "00" is a NUL that is never used by them.
        let mut result = doc.clone();
        let mut at = cursor;
        match kind {
            0 => {
                for ch in text.chars() {
                    if let Some(next) = type_char(&mut result, at, ch, color) {
                        at = next;
                    }
                }
            }
            1 => at = paste_text(&mut result, at, &text, color),
            2 => {
                if let Some(next) = backspace(&mut result, at) {
                    at = next;
                }
            }
            _ => delete_at(&mut result, at),
        }
        expected.push((
            format!("{name} {text:?} at {cursor:?} on {}", wire(&doc)),
            result,
            at,
        ));
    }
    let export_start = cases.len();
    for round in 0..80 {
        let doc = if round % 8 == 0 {
            PaintDocument::new(rng.range(1, 9) as u16, rng.range(1, 6) as u16)
        } else {
            random_document(&mut rng, &['a', 'ö', 'x'], true)
        };
        cases.push(format!("export {}", wire(&doc)));
        expected.push((wire(&doc), doc, (0, 0)));
    }
    let answers = golden_answers(
        include_str!("../../../tests/fixtures/paint_golden_text_tool.txt"),
        &cases,
    );
    for (i, ((what, result, at), answer)) in expected.into_iter().zip(answers).enumerate() {
        if i < export_start {
            let (doc, tail) = parse_wire(&answer);
            assert_eq!(doc, result, "{what}");
            assert_eq!(
                tail.trim(),
                format!("{},{}", at.0, at.1),
                "cursor of {what}"
            );
        } else {
            let python_text = if answer == "-" {
                String::new()
            } else {
                let bytes: Vec<u8> = (0..answer.len() / 2)
                    .map(|k| u8::from_str_radix(&answer[2 * k..2 * k + 2], 16).unwrap())
                    .collect();
                String::from_utf8(bytes).unwrap()
            };
            assert_eq!(
                format::export_text(&result),
                python_text,
                "export of {what}"
            );
        }
    }
}

#[test]
fn text_loading_matches_the_python_implementation() {
    let mut rng = Rng(0xfeed_beef_cafe_f00d);
    let alphabet = ['█', ' ', 'a', 'ö', '─', '\t', 'Z', '\u{a0}', ' '];
    let mut cases = Vec::new();
    let mut texts = Vec::new();
    for _ in 0..150 {
        let width = rng.range(1, 8);
        let height = rng.range(1, 6);
        let mut text = String::new();
        for y in 0..height {
            for _ in 0..width {
                text.push(rng.pick(&alphabet));
            }
            if y + 1 < height || rng.below(2) == 0 {
                text.push_str(rng.pick(&["\n", "\r\n", "\r"]));
            }
        }
        // Python reads the first line with its newline, so a one-line file without a final
        // newline loses a character there (a known quirk that is not ported).
        if height == 1 && !text.ends_with(['\n', '\r']) {
            text.push('\n');
        }
        let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
        cases.push(format!("txtload {hex}"));
        texts.push(text);
    }
    let answers = golden_answers(
        include_str!("../../../tests/fixtures/paint_golden_text_load.txt"),
        &cases,
    );
    for (text, answer) in texts.iter().zip(answers) {
        let (python_doc, tail) = parse_wire(&answer);
        assert_eq!(
            tail.trim(),
            "in.paint",
            "Python rebinds the path to the .paint file"
        );
        let doc = format::parse_text(text).unwrap();
        // Python's glyph for an unusual character is the character itself.
        assert_eq!(doc, python_doc, "{text:?}");
    }
}
