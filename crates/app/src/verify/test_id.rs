//! Typed element ids, so tests and the driver cannot mistype a selector.
use gpui_kit::{ElementId, InteractiveElement, Stateful};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TestId {
    /// Legacy placeholder ids kept for compatibility.
    NoteList,
    NoteRow(String),
    /// Shell views (P4).
    Workspace,
    TopBarSidebar,
    TopBarChat,
    Sidebar,
    SidebarFind,
    SidebarNewNote,
    SidebarAllNotes,
    SidebarNewFolder,
    SidebarTrash,
    SidebarSettings,
    SidebarRow(String),
    SidebarRowMenu(String),
    SidebarFolder(String),
    SidebarFolderMenu(String),
    PageStage,
    PageHandleLeft,
    PageHandleRight,
    NoteSlot,
    VimPill,
    VoiceHint,
    ListeningPill,
    Toast,
    /// P5: Palette, NoteHeaderRow, Trash & History dialogs.
    PaletteScrim,
    PaletteBox,
    PaletteInput,
    PaletteItem(usize),
    HeaderRow,
    HeaderMind,
    HeaderTell,
    HeaderMode,
    HeaderVoice,
    HeaderWeb,
    HeaderHistory,
    HeaderExport,
    TrashDialog,
    TrashRestore(String),
    TrashDelete(String),
    TrashConfirmDelete(String),
    TrashKeep(String),
    TrashEmpty,
    HistoryDialog,
    HistoryRevision(String),
    HistoryRestore,
    /// P6: Tell card, Brief bar, Mind dialog, Customize dialog.
    TellCard,
    TellInput,
    TellCancel,
    TellSave,
    BriefBar,
    MindDialog,
    MindPreset(String),
    MindSave,
    MindCancel,
    MindDelete,
    CustomizeDialog,
    CustomizeNav(String),
    KeyboardRebind(String),
    KeyboardReset(String),
    KeyboardResetAll,
    /// P7: Chat panel & Drawing dialog.
    ChatPanel,
    ChatInput,
    ChatSend,
    ChatCopy,
    ChatClear,
    ChatPin,
    ChatClose,
    ChatChip(usize),
    DrawingDialog,
}

impl TestId {
    pub fn element_id(&self) -> ElementId {
        ElementId::Name(serde_json::to_string(self).unwrap_or_default().into())
    }
}

pub trait TestIdExt: InteractiveElement + Sized {
    fn test_id(self, id: TestId) -> Stateful<Self> {
        self.id(id.element_id())
    }
}

impl<T: InteractiveElement> TestIdExt for T {}
