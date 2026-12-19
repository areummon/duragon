//! Pure slash and note-link inline menu triggers, filtering, and command execution.
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use crate::commands;
use crate::node::Node;
use crate::pos::Pos;
use crate::schema::{Mark, MarkSet, NodeType};
use crate::state::{EditorState, Selection};
use crate::tx::{Origin, Transaction};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    Slash,
    NoteLink,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuMatch {
    pub kind: MenuKind,
    pub query: String,
    pub range: Range<Pos>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlashItemId {
    Text,
    H1,
    H2,
    H3,
    H4,
    BulletList,
    OrderedList,
    Blockquote,
    CodeBlock,
    Divider,
    Image,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SlashItem {
    pub id: SlashItemId,
    pub label: &'static str,
}

/// The 11 slash menu items in exact spec order.
pub const SLASH_ITEMS: &[SlashItem] = &[
    SlashItem { id: SlashItemId::Text, label: "Text" },
    SlashItem { id: SlashItemId::H1, label: "Heading 1" },
    SlashItem { id: SlashItemId::H2, label: "Heading 2" },
    SlashItem { id: SlashItemId::H3, label: "Heading 3" },
    SlashItem { id: SlashItemId::H4, label: "Heading 4" },
    SlashItem { id: SlashItemId::BulletList, label: "Bulleted list" },
    SlashItem { id: SlashItemId::OrderedList, label: "Numbered list" },
    SlashItem { id: SlashItemId::Blockquote, label: "Quote" },
    SlashItem { id: SlashItemId::CodeBlock, label: "Code block" },
    SlashItem { id: SlashItemId::Divider, label: "Divider" },
    SlashItem { id: SlashItemId::Image, label: "Image" },
];

pub fn filter_slash_items(query: &str) -> Vec<&'static SlashItem> {
    let q = query.trim().to_ascii_lowercase();
    SLASH_ITEMS.iter().filter(|item| item.label.to_ascii_lowercase().contains(&q)).collect()
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NoteLinkCandidate {
    pub id: String,
    pub title: String,
}

pub fn filter_note_links<'a>(
    notes: &'a [NoteLinkCandidate],
    current_note_id: Option<&str>,
    query: &str,
) -> Vec<&'a NoteLinkCandidate> {
    let q = query.trim().to_lowercase();
    notes
        .iter()
        .filter(|n| {
            if current_note_id.is_some_and(|cur| cur == n.id) {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let title = if n.title.is_empty() { "Untitled" } else { n.title.as_str() };
            title.to_lowercase().contains(&q)
        })
        .collect()
}

/// Tracks Escape dismissal so an inline menu stays closed while the caret stays after the same trigger.
/// Each menu remembers its own dismissal, as `createInlineMenu` does.
#[derive(Clone, Default, Debug)]
pub struct InlineMenus {
    dismissed_notelink: Option<Pos>,
    dismissed_slash: Option<Pos>,
}

impl InlineMenus {
    pub fn dismiss(&mut self, m: &MenuMatch) {
        *self.dismissed_slot(m.kind) = Some(m.range.start);
    }

    pub fn clear_dismissed(&mut self) {
        self.dismissed_notelink = None;
        self.dismissed_slash = None;
    }

    fn dismissed_slot(&mut self, kind: MenuKind) -> &mut Option<Pos> {
        match kind {
            MenuKind::NoteLink => &mut self.dismissed_notelink,
            MenuKind::Slash => &mut self.dismissed_slash,
        }
    }

    /// Detects whether the caret currently triggers a NoteLink (`[[`) or Slash (`/`) menu.
    pub fn current(&mut self, state: &EditorState, vim_insert_or_off: bool) -> Option<MenuMatch> {
        if !vim_insert_or_off || !state.selection.is_empty(&state.doc) {
            return None;
        }
        let head_pos = state.selection.head(&state.doc);
        let resolved = state.doc.resolve(head_pos).ok()?;
        let parent = resolved.parent();
        if !parent.is_textblock() {
            return None;
        }

        // Build text before caret in the current textblock, with inline atoms as `\u{FFFC}`.
        let before = text_before_caret(parent, resolved.parent_offset);

        // 1. Note-link trigger: `\[\[([^\]\n\u{FFFC}]*)$`
        let can_notelink = !matches!(parent.ty(), NodeType::Title | NodeType::CodeBlock { .. })
            && !has_code_mark(&resolved);
        if can_notelink {
            match match_notelink(&before, head_pos) {
                Some((query, trigger_from)) => {
                    if self.dismissed_notelink != Some(trigger_from) {
                        return Some(MenuMatch { kind: MenuKind::NoteLink, query, range: trigger_from..head_pos });
                    }
                }
                None => self.dismissed_notelink = None,
            }
        }

        // 2. Slash trigger: `(?:^|\s)/([\w ]*)$` in Paragraph only.
        let can_slash = matches!(parent.ty(), NodeType::Paragraph);
        if can_slash {
            match match_slash(&before, head_pos) {
                Some((query, trigger_from)) => {
                    if self.dismissed_slash != Some(trigger_from) {
                        return Some(MenuMatch { kind: MenuKind::Slash, query, range: trigger_from..head_pos });
                    }
                }
                None => self.dismissed_slash = None,
            }
        }
        None
    }
}

/// The marks of the text at the caret, not any stored marks.
fn has_code_mark(resolved: &crate::pos::ResolvedPos) -> bool {
    resolved.marks().contains(&Mark::Code)
}

fn text_before_caret<'a>(parent: &'a Node, parent_offset: u32) -> Cow<'a, str> {
    if parent_offset == 0 {
        return Cow::Borrowed("");
    }
    if let Some(t) = parent.first_child().and_then(Node::text) {
        let need = parent_offset as usize;
        if need <= t.len() && t.is_char_boundary(need) {
            return Cow::Borrowed(&t[..need]);
        }
    }
    let mut out = String::with_capacity(parent_offset as usize);
    let mut acc = 0u32;
    for child in parent.children() {
        if acc >= parent_offset {
            break;
        }
        let next = acc + child.size();
        if let Some(t) = child.text() {
            let take = (parent_offset.min(next) - acc) as usize;
            if take <= t.len() && t.is_char_boundary(take) {
                out.push_str(&t[..take]);
            }
        } else {
            out.push('\u{FFFC}');
        }
        acc = next;
    }
    Cow::Owned(out)
}

/// Matches `\[\[([^\]\n\u{FFFC}]*)$` against `before`.
fn match_notelink(before: &str, head: Pos) -> Option<(String, Pos)> {
    // Walk backward from end while chars are allowed in query (`[^\]\n\u{FFFC}]`).
    let mut start = before.len();
    for (idx, ch) in before.char_indices().rev() {
        if ch == ']' || ch == '\n' || ch == '\u{FFFC}' {
            break;
        }
        if ch == '[' && before[..idx].ends_with('[') {
            let query = &before[idx + 1..];
            let trigger_len = 2 + query.len();
            let from = Pos::new(head.get().saturating_sub(trigger_len as u32));
            return Some((query.to_string(), from));
        }
        start = idx;
    }
    let _ = start;
    None
}

/// Matches `(?:^|\s)/([\w ]*)$` against `before`; JS `\w` is ASCII only.
fn match_slash(before: &str, head: Pos) -> Option<(String, Pos)> {
    for (idx, ch) in before.char_indices().rev() {
        if ch == '/' {
            let prev = before[..idx].chars().next_back();
            if prev.is_none() || prev.is_some_and(char::is_whitespace) {
                let query = &before[idx + 1..];
                let trigger_len = 1 + query.len();
                let from = Pos::new(head.get().saturating_sub(trigger_len as u32));
                return Some((query.to_string(), from));
            }
            return None;
        }
        if !(ch.is_ascii_alphanumeric() || ch == '_' || ch == ' ') {
            return None;
        }
    }
    None
}

/// Deletes `range` (`/query`) and runs the chosen slash block command.
pub fn apply_slash_item(state: &EditorState, range: Range<Pos>, item: SlashItemId, time_ms: u64) -> Option<Transaction> {
    let mut del_tx = state.tr(Origin::Command, time_ms);
    if del_tx.delete(range.start, range.end).is_err() {
        return None;
    }
    del_tx.set_selection(Selection::cursor(range.start));
    let intermediate = state.apply(del_tx).state;

    let cmd = match item {
        SlashItemId::Text => commands::set_paragraph(&intermediate, time_ms),
        SlashItemId::H1 => commands::toggle_heading(&intermediate, 1, time_ms),
        SlashItemId::H2 => commands::toggle_heading(&intermediate, 2, time_ms),
        SlashItemId::H3 => commands::toggle_heading(&intermediate, 3, time_ms),
        SlashItemId::H4 => commands::toggle_heading(&intermediate, 4, time_ms),
        SlashItemId::BulletList => commands::toggle_list(&intermediate, false, time_ms),
        SlashItemId::OrderedList => commands::toggle_list(&intermediate, true, time_ms),
        SlashItemId::Blockquote => commands::toggle_blockquote(&intermediate, time_ms),
        SlashItemId::CodeBlock => commands::set_code_block(&intermediate, time_ms),
        SlashItemId::Divider => commands::insert_horizontal_rule(&intermediate, time_ms),
        // The app intercepts this item (it needs a file picker); the model alone cannot make an image.
        SlashItemId::Image => return None,
    };

    // Compose delete + block command into a single Transaction so Undo reverts both in one step.
    let mut combined = state.tr(Origin::Command, time_ms);
    let _ = combined.delete(range.start, range.end);
    combined.set_selection(Selection::cursor(range.start));
    if let Some(cmd_tx) = cmd.tr {
        for step in cmd_tx.steps() {
            if combined.step(step.clone()).is_err() {
                break;
            }
        }
        combined.set_selection(cmd_tx.selection());
    }
    Some(combined)
}

/// Replaces `range` (`[[query`) with a `NoteLink` atom followed by a space.
pub fn apply_note_link(
    state: &EditorState,
    range: Range<Pos>,
    id: &str,
    title: &str,
    time_ms: u64,
) -> Option<Transaction> {
    let display_title: Arc<str> = if title.is_empty() { "Untitled".into() } else { title.into() };
    let nodes = vec![
        Node::leaf(NodeType::NoteLink { id: id.into(), title: display_title }),
        Node::new_text(" ", MarkSet::new()),
    ];
    let mut tx = state.tr(Origin::Command, time_ms);
    tx.replace_with(range.start, range.end, nodes).ok()?;
    // Caret after NoteLink (size 1) + space (size 1).
    tx.set_selection(Selection::cursor(Pos::new(range.start.get() + 2)));
    Some(tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_doc;
    use serde_json::json;

    fn state_with_para(text: &str) -> EditorState {
        let doc = parse_doc(
            &json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Title" }] },
                    { "type": "paragraph", "content": [{ "type": "text", "text": text }] }
                ]
            }),
            "Title",
        )
        .unwrap();
        // Title is size 7 (1 + 5 + 1), paragraph content starts at 8.
        let end = Pos::new(8 + text.len() as u32);
        EditorState::load(doc, Selection::cursor(end))
    }

    #[test]
    fn slash_query_is_ascii_word_characters_like_js() {
        let mut menus = InlineMenus::default();
        assert!(menus.current(&state_with_para("/head"), true).is_some());
        assert!(menus.current(&state_with_para("/h\u{e9}ad"), true).is_none(), "\\w does not match accented letters");
    }

    #[test]
    fn each_menu_remembers_its_own_dismissal() {
        let mut menus = InlineMenus::default();
        let slash = menus.current(&state_with_para("/he"), true).expect("slash");
        menus.dismiss(&slash);
        assert!(menus.current(&state_with_para("/he"), true).is_none(), "stays closed after its own Escape");
        let link = menus.current(&state_with_para("[[no"), true).expect("note link is unaffected");
        assert_eq!(link.kind, MenuKind::NoteLink);
        menus.dismiss(&link);
        assert!(menus.current(&state_with_para("/he"), true).is_none(), "the slash dismissal survived the link round trip");
    }

    #[test]
    fn slash_trigger_at_start_or_after_whitespace() {
        let mut menus = InlineMenus::default();
        let s1 = state_with_para("/head");
        let m1 = menus.current(&s1, true).expect("slash at start");
        assert_eq!(m1.kind, MenuKind::Slash);
        assert_eq!(m1.query, "head");
        assert_eq!(m1.range, Pos::new(8)..Pos::new(13));

        let s2 = state_with_para("hello /quo");
        let m2 = menus.current(&s2, true).expect("slash after space");
        assert_eq!(m2.kind, MenuKind::Slash);
        assert_eq!(m2.query, "quo");
        assert_eq!(m2.range, Pos::new(14)..Pos::new(18));

        // Mid-word slash does NOT trigger.
        let s3 = state_with_para("http://foo");
        assert!(menus.current(&s3, true).is_none());

        // Dismiss keeps menu closed at the same trigger.
        menus.dismiss(&m2);
        assert!(menus.current(&s2, true).is_none());

        // Vim normal mode suppresses menu.
        menus.clear_dismissed();
        assert!(menus.current(&s1, false).is_none());
    }

    #[test]
    fn notelink_trigger_and_insertion() {
        let mut menus = InlineMenus::default();
        let s = state_with_para("See [[Scr");
        let m = menus.current(&s, true).expect("notelink trigger");
        assert_eq!(m.kind, MenuKind::NoteLink);
        assert_eq!(m.query, "Scr");
        assert_eq!(m.range, Pos::new(12)..Pos::new(17));

        let tx = apply_note_link(&s, m.range, "n2", "Scratch", 100).unwrap();
        let next = s.apply(tx).state;
        let para = &next.doc.children()[1];
        assert_eq!(para.children().len(), 3);
        assert_eq!(para.children()[0].text(), Some("See "));
        assert_eq!(
            para.children()[1].ty(),
            &NodeType::NoteLink { id: "n2".into(), title: "Scratch".into() }
        );
        assert_eq!(para.children()[2].text(), Some(" "));
    }

    #[test]
    fn slash_command_deletes_query_and_converts_block() {
        let s = state_with_para("/h2");
        let mut menus = InlineMenus::default();
        let m = menus.current(&s, true).unwrap();
        let tx = apply_slash_item(&s, m.range, SlashItemId::H2, 100).unwrap();
        let next = s.apply(tx).state;
        assert_eq!(next.doc.children()[1].ty(), &NodeType::Heading(crate::HeadingLevel::H2));
        assert_eq!(next.doc.children()[1].content_size(), 0);
    }

    #[test]
    fn filtering_matches_spec() {
        let heads = filter_slash_items("head");
        assert_eq!(heads.len(), 4);
        assert_eq!(heads[0].id, SlashItemId::H1);

        let notes = vec![
            NoteLinkCandidate { id: "a".into(), title: "Welcome".into() },
            NoteLinkCandidate { id: "b".into(), title: "Scratch".into() },
            NoteLinkCandidate { id: "c".into(), title: "".into() },
        ];
        let matched = filter_note_links(&notes, Some("a"), "scr");
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "b");
        let untitled = filter_note_links(&notes, Some("a"), "untit");
        assert_eq!(untitled.len(), 1);
        assert_eq!(untitled[0].id, "c");
    }

    #[test]
    fn the_image_item_is_listed_last_and_is_left_to_the_app() {
        assert_eq!(SLASH_ITEMS.last().map(|i| i.id), Some(SlashItemId::Image));
        assert_eq!(filter_slash_items("imag").iter().map(|i| i.label).collect::<Vec<_>>(), ["Image"]);
        let state = state_with_para("/ima");
        let range = Pos::new(8)..Pos::new(12);
        assert!(apply_slash_item(&state, range, SlashItemId::Image, 1).is_none(), "the model alone cannot make an image");
    }
}
