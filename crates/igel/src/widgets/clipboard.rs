//! The clipboard abstraction used by [`LineInput`](super::LineInput).

use std::cell::RefCell;
use std::rc::Rc;

/// Where Ctrl+C, Ctrl+X and Ctrl+V of a text input go.
///
/// The widget set does not know the system clipboard: the application injects an implementation
/// (the editor's `pbcopy`/`xclip`/`wl-copy` backend). [`MemoryClipboard`] is an in-process one for
/// tests and demos.
pub trait ClipboardProvider {
    /// Replaces the clipboard contents.
    fn set_text(&mut self, text: &str);

    /// The clipboard contents, or `None` if it is unavailable. The text may contain `\r\n`.
    fn text(&mut self) -> Option<String>;
}

/// A clipboard held in memory. Clones share the contents, so several inputs (or a test) can use
/// the same clipboard.
#[derive(Clone, Debug, Default)]
pub struct MemoryClipboard {
    content: Rc<RefCell<String>>,
}

impl MemoryClipboard {
    /// An empty clipboard.
    pub fn new() -> MemoryClipboard {
        MemoryClipboard::default()
    }

    /// The current contents.
    pub fn contents(&self) -> String {
        self.content.borrow().clone()
    }
}

impl ClipboardProvider for MemoryClipboard {
    fn set_text(&mut self, text: &str) {
        *self.content.borrow_mut() = text.to_owned();
    }

    fn text(&mut self) -> Option<String> {
        Some(self.content.borrow().clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_the_contents() {
        let a = MemoryClipboard::new();
        let mut b = a.clone();
        b.set_text("hello");
        assert_eq!(a.contents(), "hello");
        assert_eq!(b.text().as_deref(), Some("hello"));
    }
}
