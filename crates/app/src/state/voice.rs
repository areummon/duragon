use duragon_core::events::VoiceEvent;
use duragon_core::voice::VoiceStatus;
use gpui_kit::Context;

/// What the voice helper last said. Push-to-talk and auto-read join it with P9.
#[derive(Default)]
pub struct Voice {
    pub status: Option<VoiceStatus>,
    pub level: f32,
    /// The message being read aloud, and whether the sound is playing.
    pub speaking: Option<(Option<String>, bool)>,
    pub transcript: Option<(String, bool)>,
}

impl Voice {
    pub fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        match event {
            VoiceEvent::Status(s) => self.status = Some(s),
            VoiceEvent::Level(l) => self.level = l,
            VoiceEvent::Transcript { text, is_final } => self.transcript = Some((text, is_final)),
            VoiceEvent::Speaking { message_id, playing } => self.speaking = Some((message_id, playing)),
        }
        cx.notify();
    }
}
