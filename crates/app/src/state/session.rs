use gpui_kit::Context;

/// Whether the notebook is loaded. The open note and its scope join it with the shell (P4).
#[derive(Default)]
pub struct Session {
    pub ready: bool,
    /// Why the notebook could not be read, in the text a toast would show.
    pub failure: Option<String>,
}

impl Session {
    pub(super) fn loaded(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.ready = result.is_ok();
        self.failure = result.err();
        cx.notify();
    }
}
