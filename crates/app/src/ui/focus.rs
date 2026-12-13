//! Keyboard focus (`src/lib/focus.ts`, spec 8.2): which controls Tab reaches, how focus shows, and the keys of an open menu.
//!
//! Tab itself runs through the window root over the rendered tab stops. A control joins them with [`KeyStop`], a dialog
//! confines them with `focus_trap`, and an open menu owns Up/Down/Tab through [`menu_keys`].
use std::rc::Rc;

use gpui_kit::*;

use crate::theme::Theme;

pub type CloseFn = Rc<dyn Fn(&mut Window, &mut App)>;

const MENU_CONTEXT: &str = "Menu";
const TOOLBAR_CONTEXT: &str = "SelectionToolbar";

actions!(focus_nav, [MenuTab, MenuTabBack, ToolbarBack]);

/// Tab inside an open menu or the selection toolbar is bound in their key contexts, so it wins over the window root's.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", MenuTab, Some(MENU_CONTEXT)),
        KeyBinding::new("shift-tab", MenuTabBack, Some(MENU_CONTEXT)),
        KeyBinding::new("shift-tab", ToolbarBack, Some(TOOLBAR_CONTEXT)),
    ]);
}

pub const TOOLBAR_KEY_CONTEXT: &str = TOOLBAR_CONTEXT;

/// `button:focus-visible` (`ui.css:49`): a 1px `riddle-line` outline 2px off the control, which fills nothing.
fn ring(t: &Theme) -> OutlineRing {
    OutlineRing {
        width: px(1.),
        offset: px(2.),
        color: Hsla::from(t.c.riddle_line),
    }
}

/// `.head:focus-visible` of the Customize rows: the same outline 4px inside the row, which takes radius 11.
fn inside_ring(t: &Theme) -> OutlineRing {
    OutlineRing {
        width: px(1.),
        offset: px(-4.),
        color: Hsla::from(t.c.riddle_line),
    }
}

fn keyboard_press(e: &ClickEvent) -> Option<MouseDownEvent> {
    let ClickEvent::Keyboard(k) = e else {
        return None;
    };
    Some(MouseDownEvent {
        button: MouseButton::Left,
        position: k.bounds.center(),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    })
}

pub trait KeyStop: StatefulInteractiveElement + Styled + Sized {
    /// Reachable by Tab, drawn with the focus ring when keyboard focus lands on it. Enter and Space click it.
    fn button_stop(self, t: &Theme) -> Self {
        let ring = ring(t);
        self.focusable().tab_stop(true).focus_visible(move |s| s.outline(ring))
    }

    /// A row whose focus ring sits inside its edge (`.head:focus-visible`): the outline 4px in, with radius 11.
    fn button_stop_inside(self, t: &Theme) -> Self {
        let ring = inside_ring(t);
        self.focusable()
            .tab_stop(true)
            .focus_visible(move |s| s.outline(ring).rounded(px(11.)))
    }

    /// [`press`](Self::press) with the inside ring.
    fn press_inside(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        activate(self.button_stop_inside(t), false, f)
    }

    /// Text that acts like a link (`.close:focus-visible`): a dotted riddle-line underline in place of the ring.
    fn press_text(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let line = t.c.riddle_line;
        activate(
            self.focusable()
                .tab_stop(true)
                .focus_visible(move |s| s.dotted_underline(line)),
            false,
            f,
        )
    }

    /// A button that sits at opacity 0 until hover (`.more:focus-visible`): focus shows it.
    fn press_revealed(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let ring = ring(t);
        activate(
            self.focusable()
                .tab_stop(true)
                .focus_visible(move |s| s.outline(ring).opacity(1.)),
            false,
            f,
        )
    }

    /// A menu row: reachable by Tab and the arrow keys, and drawn `shelf` like hover (`.menu-item:focus-visible`).
    fn item_stop(self, t: &Theme) -> Self {
        let bg = t.c.shelf;
        self.focusable()
            .tab_stop(true)
            .focus_visible(move |s| s.bg(bg))
    }

    /// A button that acts on the left press, and on Enter or Space once focused.
    fn press(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        activate(self.button_stop(t), false, f)
    }

    /// A button that acts without taking focus from where it was pressed (the editor's selection toolbar).
    fn press_keep(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        activate(self.button_stop(t), true, f)
    }

    /// A menu row that acts on the press. Pressing it leaves focus where it was: the menu closes under it.
    fn press_item(
        self,
        t: &Theme,
        f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        activate(self.item_stop(t), true, f)
    }
}

impl<T: StatefulInteractiveElement + Styled + Sized> KeyStop for T {}

fn activate<E: StatefulInteractiveElement>(
    el: E,
    keep_focus: bool,
    f: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> E {
    let f = Rc::new(f);
    let by_key = f.clone();
    el.on_mouse_down(MouseButton::Left, move |e, window, cx| {
        if keep_focus {
            window.prevent_default();
        }
        f(e, window, cx);
    })
    .on_click(move |e, window, cx| {
        if let Some(press) = keyboard_press(e) {
            by_key(&press, window, cx);
        }
    })
}

/// Moves focus to the next tab stop in `forward`'s direction that is in (`inside`) or out of `scope`.
/// Tab order wraps round the whole window, so this walks one cycle at most.
fn advance_within(
    window: &mut Window,
    cx: &mut App,
    scope: &FocusHandle,
    forward: bool,
    inside: bool,
) {
    let step = |window: &mut Window, cx: &mut App| {
        if forward {
            window.focus_next(cx)
        } else {
            window.focus_prev(cx)
        }
    };
    let mut seen = Vec::new();
    loop {
        step(window, cx);
        let focused = window.focused(cx);
        if scope.contains_focused(window, cx) == inside || seen.contains(&focused) {
            return;
        }
        seen.push(focused);
    }
}

/// The menu is what the keys are for while focus is in it, or still on what had focus as it opened.
fn is_active(menu: &FocusHandle, opener: Option<&FocusHandle>, window: &Window, cx: &App) -> bool {
    menu.contains_focused(window, cx) || window.focused(cx).as_ref() == opener
}

/// Down, Up and Tab with focus outside an open menu move into it, before whatever has focus sees them (`menuKeys`'s
/// capture listener on the window). Up from outside lands on the last item.
fn enter_from_outside(menu: &FocusHandle, opener: Option<&FocusHandle>, k: &Keystroke, window: &mut Window, cx: &mut App) {
    if menu.contains_focused(window, cx) || !is_active(menu, opener, window, cx) {
        return;
    }
    if k.modifiers.control || k.modifiers.alt || k.modifiers.platform || !matches!(k.key.as_str(), "down" | "up" | "tab") {
        return;
    }
    window.focus(menu, cx);
    window.focus_next(cx);
    if k.key == "up" {
        advance_within(window, cx, menu, false, true);
    }
    cx.stop_propagation();
}

/// Focus moving anywhere but the menu and its opener closes the menu (`dismissOnOutside`'s `focusin`). An item that
/// unmounts under focus, as when a row swaps the menu's content, moves nothing: the menu takes focus back on its first
/// item (`menuKeys`'s `swapped`).
fn on_focus_left(
    menu: &FocusHandle,
    opener: Option<&FocusHandle>,
    on_close: &CloseFn,
    item_unmounted: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if is_active(menu, opener, window, cx) {
        return;
    }
    if item_unmounted && window.is_focusable_now(menu) {
        window.focus(menu, cx);
        window.focus_next(cx);
    } else {
        on_close(window, cx);
    }
}

struct MenuState {
    handle: FocusHandle,
    open: Option<OpenMenu>,
}

/// What had focus as the menu opened, and the listeners that live exactly as long as the menu is open.
struct OpenMenu {
    opener: Option<FocusHandle>,
    _listeners: Vec<Subscription>,
}

fn open_menu(menu: &FocusHandle, on_close: &CloseFn, window: &mut Window, cx: &mut App) -> OpenMenu {
    let opener = window.focused(cx);
    let keys = {
        let (menu, opener) = (menu.clone(), opener.clone());
        cx.intercept_keystrokes(move |e, window, cx| enter_from_outside(&menu, opener.as_ref(), &e.keystroke, window, cx))
    };
    let mut listeners = vec![keys];
    for watched in std::iter::once(menu).chain(opener.as_ref()) {
        let in_menu = watched == menu;
        let (menu, opener, on_close) = (menu.clone(), opener.clone(), on_close.clone());
        listeners.push(window.on_focus_out(watched, cx, move |e, window, cx| {
            let item_unmounted = in_menu && e.blurred.upgrade().is_none_or(|b| !window.is_focusable_now(&b));
            on_focus_left(&menu, opener.as_ref(), &on_close, item_unmounted, window, cx)
        }));
    }
    if opener.as_ref().is_some_and(|o| o.tab_stop) && window.last_input_was_keyboard() {
        let first = menu.clone();
        window.defer(cx, move |window, cx| {
            window.focus(&first, cx);
            window.focus_next(cx);
        });
    }
    OpenMenu { opener, _listeners: listeners }
}

/// The keys of one open menu (`menuKeys`): a menu opened from the keyboard takes focus on its first item, Up and
/// Down walk the items round, and Tab closes it and carries on from what opened it.
pub struct MenuKeys {
    handle: FocusHandle,
    on_close: CloseFn,
    opener: Option<FocusHandle>,
}

pub fn menu_keys(
    id: &ElementId,
    open: bool,
    on_close: CloseFn,
    window: &mut Window,
    cx: &mut App,
) -> MenuKeys {
    let state = window.use_keyed_state(
        ElementId::NamedChild(id.clone().into(), "menu-keys".into()),
        cx,
        |_, cx| MenuState {
            handle: cx.focus_handle(),
            open: None,
        },
    );
    let (handle, opener) = state.update(cx, |s, cx| {
        if !open {
            s.open = None;
        } else if s.open.is_none() {
            s.open = Some(open_menu(&s.handle, &on_close, window, cx));
        }
        (s.handle.clone(), s.open.as_ref().and_then(|o| o.opener.clone()))
    });
    MenuKeys {
        handle,
        on_close,
        opener,
    }
}

impl MenuKeys {
    /// The menu's container: tracks the menu's focus and answers its keys. Tab is an action, since the window root binds it.
    pub fn wrap<E: StatefulInteractiveElement>(self, el: E) -> E {
        let MenuKeys {
            handle,
            on_close,
            opener,
        } = self;
        let walk = handle.clone();
        let leave = move |forward: bool, window: &mut Window, cx: &mut App| {
            if let Some(opener) = opener
                .as_ref()
                .filter(|o| window.is_focusable_now(o))
            {
                window.focus(opener, cx);
            }
            on_close(window, cx);
            advance_within(window, cx, &handle, forward, false);
        };
        let leave = Rc::new(leave);
        let back = leave.clone();
        el.track_focus(&walk.clone())
            .key_context(MENU_CONTEXT)
            .on_action(move |_: &MenuTab, window, cx| leave(true, window, cx))
            .on_action(move |_: &MenuTabBack, window, cx| back(false, window, cx))
            .on_key_down(move |e: &KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                if k.modifiers.control
                    || k.modifiers.alt
                    || k.modifiers.platform
                    || k.modifiers.shift
                {
                    return;
                }
                if matches!(k.key.as_str(), "down" | "up") {
                    advance_within(window, cx, &walk, k.key == "down", true);
                    cx.stop_propagation();
                }
            })
    }
}

/// A modal takes focus as it opens (`takeFocus`), once its layer has noted what had it. `was_open` is the view's own flag.
pub fn take_focus_on_open(
    was_open: &mut bool,
    open: bool,
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    if open && !*was_open {
        let h = handle.clone();
        window.defer(cx, move |window, cx| window.focus(&h, cx));
    }
    *was_open = open;
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn outline_ring_keeps_square_corners_square_and_grows_rounded_corners() {
        let ring = OutlineRing { width: px(1.), offset: px(2.), color: Hsla::default() };
        assert_eq!(ring.corner_radii(Corners::all(px(0.))), Corners::all(px(0.)));
        assert_eq!(ring.corner_radii(Corners::all(px(6.))), Corners::all(px(9.)));

        let mixed = Corners {
            top_left: px(0.),
            top_right: px(6.),
            bottom_right: px(0.),
            bottom_left: px(4.),
        };
        assert_eq!(
            ring.corner_radii(mixed),
            Corners { top_left: px(0.), top_right: px(9.), bottom_right: px(0.), bottom_left: px(7.) }
        );

        let inset = OutlineRing { width: px(1.), offset: px(-4.), color: Hsla::default() };
        assert_eq!(inset.corner_radii(Corners::all(px(11.))), Corners::all(px(8.)));
        assert_eq!(inset.corner_radii(Corners::all(px(2.))), Corners::all(px(0.)));
    }
}
