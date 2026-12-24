//! Prints the grapheme clusters and cell widths of a set of sample strings.
//!
//! Run with `cargo run -p igel --example widths`.

use igel::{grapheme_cells, str_width};

const SAMPLES: [(&str, &str); 12] = [
    ("ASCII", "hello"),
    ("CRLF", "a\r\nb"),
    ("CJK", "日本語"),
    ("combining mark", "e\u{301}x"),
    ("wide emoji", "A😀B"),
    ("text-presentation emoji", "A\u{2600}B"),
    ("emoji-presentation heart", "A\u{2764}\u{FE0F}B"),
    ("flag", "A\u{1F1E9}\u{1F1EA}B"),
    ("ZWJ family", "A👨\u{200D}👩\u{200D}👧\u{200D}👦B"),
    ("skin tone + ZWJ", "A👩🏽\u{200D}💻B"),
    ("keycap", "A1\u{FE0F}\u{20E3}B"),
    ("mixed lines", "ab\n👩🏽\u{200D}💻ä\nx"),
];

fn main() {
    for (label, text) in SAMPLES {
        println!("{label}: {text:?} (total width {})", str_width(text));
        for cell in grapheme_cells(text) {
            let codepoints: Vec<String> = cell
                .text
                .chars()
                .map(|c| format!("U+{:04X}", c as u32))
                .collect();
            println!(
                "  {:?} width {} [{}]",
                cell.text,
                cell.width,
                codepoints.join(" ")
            );
        }
    }
}
