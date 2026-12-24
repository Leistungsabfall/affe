//! The git minimap (`GitMinimapMargin` of `149165e:src/margins/git_info.py`): one column right of the
//! scrollbar that shows where the marks are, as an overview of the whole document.
//!
//! - If the document fits the window (`content_height <= window_height`, counted in lines), row
//!   `i` is lit when line `i` has a mark.
//! - Otherwise each marked line `i` lights row `int(i / content_height * window_height)`: the
//!   column is a scaled picture of the document, whatever is scrolled into view.
//!
//! Lit rows are drawn in `git-info-margin-active` (`bg:#2ae`), the others in `git-info-margin`
//! (`bg:#444`).

use igel::{Buffer, Rect, RenderCtx};

use super::{Margin, MarginInfo};
use crate::git::Mark;

/// Which of the `window_height` rows are lit.
pub fn active_rows(
    marks: &[(usize, Mark)],
    content_height: usize,
    window_height: usize,
) -> Vec<bool> {
    let mut rows = vec![false; window_height];
    if content_height <= window_height {
        for &(line, _) in marks {
            // Marks are sorted: nothing below the window follows.
            match rows.get_mut(line) {
                Some(row) => *row = true,
                None => break,
            }
        }
    } else {
        for &(line, _) in marks {
            // Python's float arithmetic (`int((i / content_height) * window_height)`).
            let row = ((line as f64 / content_height as f64) * window_height as f64) as usize;
            if let Some(lit) = rows.get_mut(row) {
                *lit = true;
            }
        }
    }
    rows
}

/// The minimap margin: 1 column wide.
pub struct GitMinimapMargin;

impl Margin for GitMinimapMargin {
    fn width(&self, _line_count: usize, _blame_width: u16) -> u16 {
        1
    }

    fn render(&self, info: &MarginInfo<'_>, area: Rect, buf: &mut Buffer, ctx: &RenderCtx<'_>) {
        let inactive = ctx.style("class:git-info-margin");
        let active = ctx.style("class:git-info-margin-active");
        let rows = active_rows(
            info.git_marks,
            info.line_count,
            usize::from(info.window_height),
        );
        for (y, lit) in rows.into_iter().enumerate().take(usize::from(area.height)) {
            buf.fill(
                Rect::new(area.x, area.y + y as u16, area.width, 1),
                if lit { active } else { inactive },
            );
        }
    }
}
