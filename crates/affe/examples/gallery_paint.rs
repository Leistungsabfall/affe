//! Draws the demo diagram of the website gallery (`update_gallery.sh`) and saves it as a `.paint`
//! file: `cargo run --release -p affe --example gallery_paint -- <file> <columns> <lines>`.
//!
//! The canvas has the size affe gives a new drawing in a terminal of `columns` x `lines`, and the
//! layout scales with it.

use std::path::PathBuf;

use affe::eggs::paint::draw::{Shape, apply_shape, shape_cells, type_char};
use affe::eggs::paint::format::save_paint;
use affe::eggs::paint::{Cell, Color, PaintDocument};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, columns, lines] = args.as_slice() else {
        eprintln!("usage: gallery_paint <file> <columns> <lines>");
        std::process::exit(2);
    };
    let columns: u16 = columns.parse().expect("columns is a number");
    let lines: u16 = lines.parse().expect("lines is a number");
    let mut doc = PaintDocument::blank_for_terminal(columns, lines);
    draw(&mut doc);
    save_paint(&PathBuf::from(path), &doc).expect("the paint file can be written");
}

fn draw(doc: &mut PaintDocument) {
    let (w, h) = (f64::from(doc.width), f64::from(doc.height));
    // The layout is designed for a 120 x 26 canvas.
    let x = |v: i32| (f64::from(v) * w / 120.0).round() as i32;
    let y = |v: i32| (f64::from(v) * h / 26.0).round() as i32;

    // A rainbow title and one bar per colour.
    let title = "Color Test :)";
    let rainbow = [
        Color::Brown,
        Color::Red,
        Color::Orange,
        Color::Yellow,
        Color::Green,
        Color::LightBlue,
        Color::Blue,
        Color::Pink,
        Color::Purple,
    ];
    let mut cursor = (x(6), y(3));
    for (i, ch) in title.chars().enumerate() {
        cursor = type_char(doc, cursor, ch, rainbow[i % rainbow.len()]).unwrap_or(cursor);
    }
    let bars = Color::ALL.iter().filter(|&&c| c != Color::White);
    for (row, &color) in bars.enumerate() {
        for col in 0..x(12) {
            doc.set(x(6) + col, y(5) + row as i32, Cell::new(color));
        }
    }

    let black = Color::Black;
    let shape = |doc: &mut PaintDocument, kind, start, end, color| {
        let cells = shape_cells(doc, kind, start, end, color);
        apply_shape(doc, &cells, color);
    };
    let text = |doc: &mut PaintDocument, at: (i32, i32), s: &str, color| {
        let mut cursor = at;
        for ch in s.chars() {
            cursor = type_char(doc, cursor, ch, color).unwrap_or(cursor);
        }
    };

    // Database, application and user, connected by a line and two arrows.
    let (db, app, user) = (
        ((x(34), y(4)), (x(58), y(11))),
        ((x(34), y(15)), (x(58), y(22))),
        ((x(78), y(15)), (x(100), y(22))),
    );
    for (start, end) in [db, app, user] {
        shape(doc, Shape::Rectangle, start, end, black);
    }
    let mid = |a: i32, b: i32| (a + b) / 2;
    text(doc, (x(39), mid(db.0.1, db.1.1)), "SQLite DB", black);
    text(doc, (x(39), mid(app.0.1, app.1.1)), "Application", black);
    text(doc, (x(85), mid(user.0.1, user.1.1)), "User", black);
    let link_x = x(44);
    shape(doc, Shape::Line, (link_x, db.1.1), (link_x, app.0.1), black);
    shape(
        doc,
        Shape::Arrow,
        (app.1.0, y(17)),
        (user.0.0, y(17)),
        black,
    );
    shape(
        doc,
        Shape::Arrow,
        (user.0.0, y(20)),
        (app.1.0, y(20)),
        black,
    );

    // A red note in the bottom-right corner of the database (it shares the box's edges).
    let red = Color::Red;
    let note = "TODO: Backup";
    let note_start = (db.1.0 - note.len() as i32 - 2, db.1.1 - 2);
    shape(doc, Shape::Rectangle, note_start, db.1, red);
    text(doc, (note_start.0 + 1, note_start.1 + 1), note, red);
}
