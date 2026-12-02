//! The named states `bin/parity` renders. A state is a window size, a stored appearance and the steps that put the
//! app in it. Each later unit adds the states its surfaces own, named as the baseline screenshots are.
use duragon_core::model::Appearance;
use gpui_kit::{px, size};

use super::harness::{launch_with, Fixture, Harness, Root};
use super::parity::Rect;

pub struct State {
    pub name: &'static str,
    pub root: Root,
    pub size: (f32, f32),
    pub appearance: Appearance,
    /// Per-state masks skipped during parity comparison (e.g. surfaces owned by a later unit).
    pub masks: &'static [Rect],
    /// Runs after boot, before the screenshot.
    pub prepare: fn(&mut Harness),
}

fn nothing(_: &mut Harness) {}

/// Lets the gallery's entrances finish, so the screenshot shows each surface open.
fn let_motion_finish(h: &mut Harness) {
    h.draw().advance(std::time::Duration::from_millis(800));
}

/// Every named parity state. Every entry here must map to an existing `<name>.png` in the baseline directory.
pub const ALL: &[State] = &[
    State { name: "app-default-light", root: Root::App, size: (1280., 860.), appearance: Appearance::Light, masks: &[], prepare: nothing },
    State { name: "app-default-dark", root: Root::App, size: (1280., 860.), appearance: Appearance::Dark, masks: &[], prepare: nothing },
];

/// Kit gallery render states (not baseline-backed screens; rendered via `parity --gallery`).
pub const GALLERY: &[State] = &[
    State { name: "gallery-light", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Light, masks: &[], prepare: let_motion_finish },
    State { name: "gallery-dark", root: Root::Gallery, size: (1180., 1080.), appearance: Appearance::Dark, masks: &[], prepare: let_motion_finish },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::parity::{baseline_dir, compare, shift, DEFAULT_ALLOW};

    #[test]
    fn the_gallery_settles_without_redrawing_forever() {
        // A refresh that notifies global observers every frame keeps the headless clock from ever parking.
        for state in GALLERY {
            state.launch();
        }
    }

    #[test]
    fn every_named_state_maps_to_an_existing_baseline_file() {
        let dir = baseline_dir();
        assert!(dir.is_dir(), "baseline directory missing: {}", dir.display());
        assert!(!ALL.is_empty(), "states::ALL must not be empty");
        for state in ALL {
            let path = dir.join(format!("{}.png", state.name));
            assert!(path.is_file(), "state {:?} has no baseline file at {}", state.name, path.display());
        }
    }

    #[test]
    fn one_pixel_shifted_baselines_pass_default_threshold() {
        let dir = baseline_dir();
        for name in ["app-default-light", "app-default-dark", "header-mind-menu-light", "customize-general-dark"] {
            let path = dir.join(format!("{name}.png"));
            let base = image::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).to_rgba8();
            for (dx, dy) in [(1, 0), (0, 1)] {
                let (report, _) = compare(&shift(&base, dx, dy), &base);
                assert!(
                    report.matches(DEFAULT_ALLOW),
                    "{name} shifted ({dx},{dy}) should pass DEFAULT_ALLOW ({DEFAULT_ALLOW}): {:.4}% ({} regions)",
                    report.fraction() * 100.0,
                    report.regions.len(),
                );
            }
        }
    }
}
