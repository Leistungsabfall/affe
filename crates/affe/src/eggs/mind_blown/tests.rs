use super::*;

/// `(byte length, FNV-1a 64 hash)` of every frame, computed from the `r'''...'''` strings of
/// `149165e:src/util/super_important_modules/module1.py` of the Python implementation (removed in the cutover).
const PYTHON_FRAME_FINGERPRINTS: [(usize, u64); 16] = [
    (978, 0xe73cb8fcfca1f668),
    (966, 0xae31d2ea27c4bd37),
    (966, 0x687c672e761a3bc6),
    (966, 0x50afd790c57f5a15),
    (966, 0x16befd082fe997fc),
    (966, 0xb07334982d1d8dbb),
    (983, 0xeeed92a985ceb3f8),
    (966, 0x925099ace53e8519),
    (982, 0x7b3dc4a04c635ec0),
    (709, 0x0550de54f6db5156),
    (1953, 0x7c6adc20375e95d2),
    (1953, 0xa8a3b88d616a6624),
    (1949, 0xf38d2f6e0d4c094f),
    (1285, 0xf7a6cfd2bd1c14f7),
    (132, 0x8929ff0ee9ed4606),
    (33, 0xd6cbca3a56ec033d),
];

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn the_frames_are_byte_for_byte_the_python_strings() {
    assert_eq!(FRAMES.len(), PYTHON_FRAME_FINGERPRINTS.len());
    for (i, (frame, (len, hash))) in FRAMES.iter().zip(PYTHON_FRAME_FINGERPRINTS).enumerate() {
        assert_eq!(frame.len(), len, "frame {i}: length");
        assert_eq!(fnv1a(frame.as_bytes()), hash, "frame {i}: hash");
    }
}

#[test]
fn the_frame_list_is_the_16_frames_and_300_copies_of_the_last() {
    let frames = frames();
    assert_eq!(frames.len(), 316);
    assert_eq!(frames[0], display_text(FRAMES[0]));
    assert_eq!(frames[15], display_text(FRAMES[15]));
    assert!(frames[15..].iter().all(|f| *f == frames[15]));
    // The animation moves: neighbouring frames differ (the explosion).
    assert!(FRAMES.windows(2).all(|w| w[0] != w[1]));
}

#[test]
fn the_frames_have_the_python_shape() {
    for (i, frame) in FRAMES.iter().enumerate() {
        assert!(
            frame.starts_with('\n'),
            "frame {i} starts with a line break"
        );
        assert!(
            frame.ends_with("\n        "),
            "frame {i} ends with the indentation of the closing quotes"
        );
        assert!(frame.lines().count() >= 24, "frame {i}");
        assert!(frame.is_ascii(), "frame {i}");
    }
    assert_eq!(TITLE, "!!! Error: Mind = Blown !!!");
    assert_eq!(FRAME_INTERVAL, Duration::from_millis(200));
}

#[test]
fn every_frame_is_shown_in_a_label_of_the_same_width_so_the_dialog_does_not_jump() {
    for (i, frame) in FRAMES.iter().enumerate() {
        let shown = display_text(frame);
        let widest = shown.lines().map(|l| l.chars().count()).max().unwrap();
        assert_eq!(widest, TEXT_WIDTH, "frame {i}");
        assert_eq!(shown.lines().count(), frame.lines().count(), "frame {i}");
        // Only trailing columns beyond the width are cut (and the first line padded).
        for (a, b) in shown.lines().zip(frame.lines()).skip(1) {
            assert!(b.starts_with(a), "frame {i}: {a:?} vs {b:?}");
        }
    }
    assert_eq!(display_text("a\nbc"), format!("a{}\nbc", " ".repeat(75)));
    assert_eq!(display_text(&"x".repeat(80)), "x".repeat(76));
}
