//! Per-call context budget. A payload is a list of sections, each saying when it may give way;
//! `fit` cuts them in that order until the text fits.
use std::collections::BTreeSet;

use crate::doc::ImageAttr;

/// What one attached image counts against a task's budget, in tokens.
pub const IMAGE_TOKENS: usize = 1_600;
/// The most images one call carries.
pub const MAX_IMAGES: usize = 4;

/// Chars / 4, rounded up: more than the tokenizer counts for most text, so a fitted payload stays under.
pub fn tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

/// What gives way first when a payload is over budget, in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    OldMessages,
    ShrinkClosedThreads,
    DropClosedThreads,
    DistantNote,
    OpenThreads,
}

/// When a cut happens: by stage, then by rank within the stage, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Step(pub Stage, pub usize);

/// What a run of dropped sections is counted in, for the marker that stands in for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Words,
    Messages,
    Threads,
}

/// An image in the note, carried beside the section that reads as its `[image: alt]`.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionImage {
    pub attr: ImageAttr,
    /// What the note's text says in its place, such as `[image: cat]`.
    pub marker: String,
    /// How far it sits from the focus, in pieces of the note. The nearest are sent first.
    pub rank: usize,
}

/// A section with neither `shorten` nor `drop` is never cut.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub text: String,
    pub image: Option<SectionImage>,
    pub shorten: Option<(Step, String)>,
    pub drop: Option<(Step, Unit)>,
}

impl Section {
    pub fn keep(text: impl Into<String>) -> Self {
        Self { text: text.into(), image: None, shorten: None, drop: None }
    }

    pub fn droppable(text: impl Into<String>, at: Step, unit: Unit) -> Self {
        Self { drop: Some((at, unit)), ..Self::keep(text) }
    }

    pub fn with_image(self, image: Option<SectionImage>) -> Self {
        Self { image, ..self }
    }

    pub fn shortened(self, at: Step, short: Option<String>) -> Self {
        Self { shorten: short.map(|s| (at, s)), ..self }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Cut {
    Whole,
    Short,
    Gone,
}

/// Room counted for each omission marker, more than any marker takes.
const MARKER_CHARS: usize = 48;

/// The sections' text cut to `budget_tokens`, and the stages that gave way. Under budget it is the plain concatenation.
/// Sections that are never cut stay even when they alone are over budget.
pub fn fit(sections: &[Section], budget_tokens: usize) -> (String, BTreeSet<Stage>) {
    let fitted = fit_images(sections, budget_tokens, false);
    (fitted.text, fitted.stages)
}

/// A payload cut to its budget, with the images whose sections stayed.
pub struct Fitted {
    pub text: String,
    pub stages: BTreeSet<Stage>,
    /// In note order.
    pub images: Vec<SectionImage>,
}

/// `fit`, and when `with_images`, the up to `MAX_IMAGES` images nearest the focus too, each counted as `IMAGE_TOKENS`
/// before the text is cut. An image whose section is cut goes with it, and its tokens are not given back.
pub fn fit_images(sections: &[Section], budget_tokens: usize, with_images: bool) -> Fitted {
    let mut picked: Vec<usize> = Vec::new();
    if with_images {
        let mut near: Vec<usize> = (0..sections.len()).filter(|&i| sections[i].image.is_some()).collect();
        near.sort_by_key(|&i| sections[i].image.as_ref().map_or(0, |im| im.rank));
        near.truncate(MAX_IMAGES);
        near.sort_unstable();
        picked = near;
    }
    let budget_tokens = budget_tokens.saturating_sub(picked.len() * IMAGE_TOKENS);
    let limit = budget_tokens.saturating_mul(4);
    let len = |i: usize, cut: Cut| match cut {
        Cut::Whole => sections[i].text.chars().count(),
        Cut::Short => sections[i].shorten.as_ref().map_or(0, |(_, s)| s.chars().count()),
        Cut::Gone => 0,
    };
    let mut cuts = vec![Cut::Whole; sections.len()];
    let mut total: usize = (0..sections.len()).map(|i| len(i, Cut::Whole)).sum();
    let mut steps: Vec<(Step, usize, Cut)> = Vec::new();
    for (i, s) in sections.iter().enumerate() {
        if let Some((at, _)) = &s.shorten {
            steps.push((*at, i, Cut::Short));
        }
        if let Some((at, _)) = &s.drop {
            steps.push((*at, i, Cut::Gone));
        }
    }
    steps.sort_by_key(|(at, i, _)| (*at, *i));
    let unit = |i: usize| sections[i].drop.map(|(_, u)| u);
    let mut cut_stages = BTreeSet::new();
    for (Step(stage, _), i, cut) in steps {
        if total <= limit {
            break;
        }
        let before = len(i, cuts[i]);
        match cut {
            Cut::Short if cuts[i] == Cut::Whole => {
                cuts[i] = Cut::Short;
                total = total - before + len(i, Cut::Short);
            }
            Cut::Gone => {
                let gone = |j: usize| cuts[j] == Cut::Gone && unit(j) == unit(i);
                let joins = (i > 0 && gone(i - 1)) as usize + (i + 1 < sections.len() && gone(i + 1)) as usize;
                cuts[i] = Cut::Gone;
                total = match joins {
                    0 => total - before + MARKER_CHARS,
                    1 => total - before,
                    _ => total - before - MARKER_CHARS,
                };
            }
            _ => continue,
        }
        cut_stages.insert(stage);
    }
    let images = picked.into_iter().filter(|&i| cuts[i] != Cut::Gone).filter_map(|i| sections[i].image.clone()).collect();
    Fitted { text: render(sections, &cuts), stages: cut_stages, images }
}

fn render(sections: &[Section], cuts: &[Cut]) -> String {
    use std::fmt::Write as _;

    let cap: usize = sections
        .iter()
        .zip(cuts)
        .map(|(s, cut)| match cut {
            Cut::Whole => s.text.len(),
            Cut::Short => s.shorten.as_ref().map_or(0, |(_, t)| t.len()),
            Cut::Gone => 32,
        })
        .sum();
    let mut out = String::with_capacity(cap);
    let mut run: Option<(Unit, usize, bool)> = None;
    let flush = |out: &mut String, run: &mut Option<(Unit, usize, bool)>| {
        if let Some((unit, n, newline)) = run.take() {
            if n == 0 {
                return;
            }
            let s = if n == 1 { "" } else { "s" };
            let tail = if newline { "\n" } else { " " };
            match unit {
                Unit::Words => {
                    let _ = write!(out, "[… {n} word{s} omitted …]{tail}");
                }
                Unit::Messages => {
                    let _ = write!(out, "[… {n} earlier message{s} omitted …]{tail}");
                }
                Unit::Threads => {
                    let _ = write!(out, "[… {n} thread{s} omitted …]{tail}");
                }
            }
        }
    };
    for (s, cut) in sections.iter().zip(cuts) {
        match cut {
            Cut::Gone => {
                let unit = s.drop.map_or(Unit::Words, |(_, u)| u);
                let n = if unit == Unit::Words { s.text.split_whitespace().count() } else { 1 };
                match &mut run {
                    Some((u, count, newline)) if *u == unit => {
                        *count += n;
                        *newline = s.text.ends_with('\n');
                    }
                    _ => {
                        flush(&mut out, &mut run);
                        run = Some((unit, n, s.text.ends_with('\n')));
                    }
                }
            }
            Cut::Short => {
                flush(&mut out, &mut run);
                out.push_str(s.shorten.as_ref().map_or("", |(_, t)| t));
            }
            Cut::Whole => {
                flush(&mut out, &mut run);
                out.push_str(&s.text);
            }
        }
    }
    flush(&mut out, &mut run);
    out
}
