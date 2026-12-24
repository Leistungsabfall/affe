//! The widgets around the board: the top bar with its two clickable items, the hints panel, the
//! messages the widgets post, the colours (the `style` of `149165e:src/util/super_important_modules/module2.py`), and the layout.
//!
//! The widgets only draw and translate the mouse into [`ChessMsg`]s; every decision is made by
//! [`Game`](super::game::Game), which the application copies into the widgets before each frame.

use igel::style::Style;
use igel::text::grapheme_cells;
use igel::{
    Buffer, Dimension, EventCtx, EventResult, HSplit, InputEvent, MouseButton, MouseKind, Rect,
    RenderCtx, Stylesheet, Ui, VSplit, Widget, WidgetId,
};

use super::board::{BOARD_WIDTH, BoardWidget};
use super::game::BoardInput;
use crate::theme::affe_stylesheet;
use crate::ui::statusbar::{Fragment, StatusBar};

/// The messages of the chess widgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChessMsg {
    /// The mouse did something on the board.
    Board(BoardInput),
    /// A click on the "Easy mode" item of the top bar.
    ToggleEasy,
    /// A click on the "Show Hints" item of the hints panel.
    ToggleHints,
    /// A click on "Close [x]" or Esc: leave the game.
    Exit,
}

/// The left text of the top bar. Python shows this fixed text, not the path.
pub const TOP_LEFT_TEXT: &str = " chess.py";

/// The text of the bottom bar.
pub const BOTTOM_TEXT: &str = " Esc = Exit | Mouse click/drag = Move piece";

/// The text of the "Close" item of the top bar.
pub const CLOSE_TEXT: &str = " Close [x] ";

/// The moves of the hints panel (hard-coded in `149165e:src/util/super_important_modules/module2.py`), one per line.
pub const HINTS: [&str; 5] = [
    "1. E2 -> E3",
    "2. D1 -> H5",
    "3. G1 -> H3",
    "4. H3 -> G5",
    "5. H5 -> F7",
];

/// The width of the "Show Hints" item.
const HINTS_ITEM_WIDTH: i32 = 16;

/// The row of the hints panel where the "Show Hints" item is (the panel starts with a blank line).
const HINTS_ITEM_ROW: i32 = 1;

/// The row of the hints panel where the first hint is.
const HINTS_FIRST_ROW: u16 = 3;

/// The text of the "Easy mode" item: ` [x] Easy mode ` or ` [ ] Easy mode `.
pub fn easy_item_text(easy: bool) -> String {
    format!(" [{}] Easy mode ", if easy { 'x' } else { ' ' })
}

/// The text of the "Show Hints" item.
pub fn hints_item_text(show: bool) -> String {
    format!(" [{}] Show Hints ", if show { 'x' } else { ' ' })
}

/// The stylesheet of the chess screen: the Affe one plus the `style` of `149165e:src/util/super_important_modules/module2.py`.
pub fn chess_stylesheet() -> Stylesheet {
    let mut sheet = affe_stylesheet();
    for (class, style) in CHESS_RULES {
        sheet
            .add_rule(class, style)
            .expect("the chess stylesheet is valid");
    }
    sheet
}

/// `module2.style`, rule by rule.
pub const CHESS_RULES: [(&str, &str); 10] = [
    ("white", "#fff"),
    ("black", "#000"),
    ("piece-style-click", "bg:#4c4"),
    ("piece-style-drag", "bg:#8c8"),
    ("background", "bg:#333"),
    ("piece-style-opponent-dark", "bg:#49f"),
    ("piece-style-opponent-light", "bg:#4bf"),
    ("piece-style-dark", "bg:#888"),
    ("piece-style-light", "bg:#aaa"),
    ("statusbar-item", "bg:#666 bold"),
];

/// Writes `text` at `(x, y)` without leaving `area`.
pub(super) fn put(buf: &mut Buffer, area: Rect, x: u16, y: u16, text: &str, style: Style) {
    if y < area.y || u32::from(y) >= area.bottom() || x < area.x || u32::from(x) >= area.right() {
        return;
    }
    let room = (area.right() - u32::from(x)) as usize;
    let (mut used, mut end) = (0, 0);
    for g in grapheme_cells(text) {
        if used + g.width > room {
            break;
        }
        used += g.width;
        end += g.text.len();
    }
    buf.set_string(x, y, &text[..end], style);
}

/// Where the items of the top bar are for a bar of `area`: the columns of the "Easy mode" item
/// and of the "Close" item, and the width of the right part. The right part is as wide as its
/// text and sits at the right edge (Python right-aligned it in the right half of the bar).
fn top_items(area: Rect) -> (u16, u16, u16) {
    let easy_width = easy_item_text(false).chars().count() as u16;
    let close_width = CLOSE_TEXT.chars().count() as u16;
    let total = easy_width + 2 + close_width;
    let right_x = if area.width >= total {
        area.x + area.width - total
    } else {
        area.x
    };
    (right_x, right_x + easy_width + 2, total.min(area.width))
}

/// The top bar: ` chess.py` on the left, the "Easy mode" toggle and "Close" on the right.
#[derive(Debug, Default)]
pub struct ChessTopBar {
    easy: bool,
}

impl ChessTopBar {
    /// Shows the state of easy mode.
    pub fn set_easy(&mut self, easy: bool) {
        self.easy = easy;
    }
}

impl Widget<ChessMsg> for ChessTopBar {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        if area.is_empty() {
            return;
        }
        let bar = ctx.style("class:statusbar");
        let item = ctx.style("class:statusbar class:statusbar-item");
        buf.fill(area, bar);
        let (easy_x, close_x, right_width) = top_items(area);
        let left_room = area.width - right_width;
        let left = Rect::new(area.x, area.y, left_room, 1);
        put(buf, left, area.x, area.y, TOP_LEFT_TEXT, bar);
        put(buf, area, easy_x, area.y, &easy_item_text(self.easy), item);
        put(buf, area, close_x, area.y, CLOSE_TEXT, item);
    }

    fn handle_event(
        &mut self,
        event: &InputEvent,
        ctx: &mut EventCtx<'_, ChessMsg>,
    ) -> EventResult {
        let InputEvent::Mouse(mouse) = event else {
            return EventResult::Ignored;
        };
        // Python acts on the press.
        if mouse.kind != MouseKind::Down(MouseButton::Left) || mouse.y != ctx.area().y {
            return EventResult::Ignored;
        }
        let (easy_x, close_x, _) = top_items(ctx.area());
        let easy_width = easy_item_text(false).chars().count() as u16;
        let close_width = CLOSE_TEXT.chars().count() as u16;
        if (easy_x..easy_x + easy_width).contains(&mouse.x) {
            ctx.emit(ChessMsg::ToggleEasy);
            EventResult::Handled
        } else if (close_x..close_x + close_width).contains(&mouse.x) {
            ctx.emit(ChessMsg::Exit);
            EventResult::Handled
        } else {
            EventResult::Ignored
        }
    }
}

/// The panel right of the board: in easy mode the "Show Hints" item and, if checked, the hints.
#[derive(Debug, Default)]
pub struct HintsPanel {
    easy: bool,
    show: bool,
}

impl HintsPanel {
    /// Shows the state of easy mode and of the "Show Hints" item.
    pub fn set_state(&mut self, easy: bool, show: bool) {
        self.easy = easy;
        self.show = show;
    }
}

impl Widget<ChessMsg> for HintsPanel {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        if area.is_empty() {
            return;
        }
        let background = ctx.style("class:background");
        buf.fill(area, background);
        if !self.easy {
            return;
        }
        let item = ctx.style("class:statusbar-item");
        put(
            buf,
            area,
            area.x,
            area.y.saturating_add(HINTS_ITEM_ROW as u16),
            &hints_item_text(self.show),
            item,
        );
        if self.show {
            for (i, hint) in HINTS.iter().enumerate() {
                let y = area
                    .y
                    .saturating_add(HINTS_FIRST_ROW)
                    .saturating_add(i as u16);
                put(buf, area, area.x, y, hint, background);
            }
        }
    }

    fn handle_event(
        &mut self,
        event: &InputEvent,
        ctx: &mut EventCtx<'_, ChessMsg>,
    ) -> EventResult {
        let InputEvent::Mouse(mouse) = event else {
            return EventResult::Ignored;
        };
        if !self.easy || mouse.kind != MouseKind::Down(MouseButton::Left) {
            return EventResult::Ignored;
        }
        let x = i32::from(mouse.x) - i32::from(ctx.area().x);
        let y = i32::from(mouse.y) - i32::from(ctx.area().y);
        if y == HINTS_ITEM_ROW && (0..HINTS_ITEM_WIDTH).contains(&x) {
            ctx.emit(ChessMsg::ToggleHints);
            EventResult::Handled
        } else {
            EventResult::Ignored
        }
    }
}

/// The widgets of the chess screen.
#[derive(Debug, Clone, Copy)]
pub struct ChessWidgets {
    /// The top bar.
    pub top: WidgetId,
    /// The board.
    pub board: WidgetId,
    /// The hints panel.
    pub hints: WidgetId,
    /// The bottom bar.
    pub bottom: WidgetId,
}

/// Builds the layout: the top bar, the board (64 columns) beside the hints panel, the bottom bar.
pub fn build(ui: &mut Ui<ChessMsg>) -> ChessWidgets {
    ui.set_stylesheet(chess_stylesheet());
    let top = ui.add(ChessTopBar::default());
    let board = ui.add(BoardWidget::default());
    let hints = ui.add(HintsPanel::default());
    let mut bottom_bar = StatusBar::new();
    bottom_bar.set(
        vec![Fragment {
            text: BOTTOM_TEXT.to_owned(),
            style: "class:statusbar",
        }],
        Vec::new(),
    );
    let bottom = ui.add(bottom_bar);
    let middle = ui.add(
        VSplit::new()
            .child(board, Dimension::fixed(BOARD_WIDTH))
            .child(hints, Dimension::fill()),
    );
    let root = ui.add(
        HSplit::new()
            .child(top, Dimension::fixed(1))
            .child(middle, Dimension::fill())
            .child(bottom, Dimension::fixed(1)),
    );
    ui.set_root(root);
    ChessWidgets {
        top,
        board,
        hints,
        bottom,
    }
}
