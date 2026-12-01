//! The named states `bin/parity` renders. A state is a window size, a stored appearance and the steps that put the
//! app in it. Each later unit adds the states its surfaces own, named as the baseline screenshots are.
use duragon_core::model::Appearance;
use gpui_kit::{px, size};

use super::harness::{launch_with, Fixture, Harness, Root};

pub struct State {
    pub name: &'static str,
    pub root: Root,
    pub size: (f32, f32),
    pub appearance: Appearance,
    /// Runs after boot, before the screenshot.
    pub prepare: fn(&mut Harness),
}

fn nothing(_: &mut Harness) {}

/// Lets the gallery's entrances finish, so the screenshot shows each surface open.
fn let_motion_finish(h: &mut Harness) {
    h.draw().advance(std::time::Duration::from_millis(800));
}

pub const ALL: &[State] = &[
    State { name: "app-default-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, prepare: nothing },
    State { name: "app-default-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, prepare: nothing },
    State { name: "gallery-light", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Light, prepare: let_motion_finish },
    State { name: "gallery-dark", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Dark, prepare: let_motion_finish },
];

pub fn find(name: &str) -> Option<&'static State> {
    ALL.iter().find(|s| s.name == name)
}

impl State {
    pub fn launch(&self) -> Harness {
        let fixture = Fixture { appearance: Some(self.appearance), ..Fixture::default() };
        let mut h = launch_with(fixture, self.root, size(px(self.size.0), px(self.size.1)));
        (self.prepare)(&mut h);
        h
    }
}
