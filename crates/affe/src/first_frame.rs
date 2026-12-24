//! The hidden `--exit-after-first-frame` mode: draw one frame, then quit.
//!
//! "First frame" means the first frame the event loop draws through the terminal backend: the
//! loop renders it before it reads any input, so it is the frame without syntax colours (the
//! highlighter thread has only just started). [`igel::EventLoop::run`] checks
//! [`App::should_quit`] right after that frame has been written and flushed, so the process
//! exits with the terminal restored the normal way. The startup timing test uses this to
//! measure the time from spawning the process to the first frame (Requirement 8.1, 8.5).

use igel::{App, Buffer, Event};

/// Wraps an app so that it quits as soon as its first frame has been rendered.
pub struct ExitAfterFirstFrame<A> {
    inner: A,
    rendered: bool,
}

impl<A> ExitAfterFirstFrame<A> {
    pub fn new(inner: A) -> Self {
        ExitAfterFirstFrame {
            inner,
            rendered: false,
        }
    }
}

impl<A: App> App for ExitAfterFirstFrame<A> {
    type User = A::User;

    fn handle_event(&mut self, event: Event<A::User>) -> bool {
        self.inner.handle_event(event)
    }

    fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
        let cursor = self.inner.render(buffer);
        self.rendered = true;
        cursor
    }

    fn should_quit(&self) -> bool {
        self.rendered || self.inner.should_quit()
    }
}

#[cfg(test)]
mod tests {
    use igel::{EventLoop, TestBackend};

    use super::*;

    struct Blank;

    impl App for Blank {
        type User = ();

        fn handle_event(&mut self, _: Event<()>) -> bool {
            true
        }

        fn render(&mut self, buffer: &mut Buffer) -> Option<(u16, u16)> {
            buffer.clear();
            None
        }
    }

    #[test]
    fn the_loop_returns_after_exactly_one_frame() {
        let mut event_loop = EventLoop::new(TestBackend::new(20, 5)).unwrap();
        let mut app = ExitAfterFirstFrame::new(Blank);
        event_loop.run(&mut app).unwrap();
        assert_eq!(event_loop.frames_rendered(), 1);
    }
}
