use gpui_kit::Context;

/// Whether the notebook is loaded. The open note and its scope join it with the shell (P4).
#[derive(Default)]
pub struct Session {
    ready: bool,
    /// Why the notebook could not be read, in the text a toast would show.
    failure: Option<String>,
}

impl Session {
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// Why the notebook could not be read, if it could not.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub(super) fn loaded(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.ready = result.is_ok();
        self.failure = result.err();
        cx.notify();
    }
}
