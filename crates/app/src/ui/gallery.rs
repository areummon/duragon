//! The kit gallery: every component in one window, in whichever theme the app is in. Click a stage's title to replay
//! its mount and unmount.
use gpui_kit::*;

use super::*;
use crate::theme::theme;

pub struct Gallery {
    open: [bool; 6],
    speed: f32,
    scroll: ScrollHandle,
}

const STAGES: [&str; 6] = ["Menu", "Tooltip", "Dialog", "Right sheet", "Toast", "Select"];

impl Gallery {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<crate::theme::ThemeState>(|_, cx| cx.notify()).detach();
        Self { open: [true; 6], speed: 0.6, scroll: ScrollHandle::new() }
    }

    fn stage(&self, i: usize, cx: &mut Context<Self>, body: impl IntoElement) -> Div {
        let t = theme(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(("stage-title", i))
                    .text_size(r(12.))
                    .text_color(t.c.faint)
                    .cursor(crate::cursors::hand())
                    .on_click(cx.listener(move |g, _, _, cx| {
                        g.open[i] = !g.open[i];
                        cx.notify();
                    }))
                    .child(format!("{}  (click to {})", STAGES[i], if self.open[i] { "close" } else { "open" })),
            )
            .child(div().relative().h(px(200.)).overflow_hidden().rounded(r(12.)).border_1().border_color(t.c.rule).bg(t.c.shelf).child(body))
    }
}

fn heading(t: &crate::theme::Theme, text: &'static str) -> Div {
    div().font_family(t.font.serif).text_size(px(22.)).font_weight(FontWeight(500.)).text_color(t.c.ink).child(text)
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let o = self.open;
        let controls = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(heading(&t, "Controls"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_6()
                    .child(switch("sw-on", true, window, cx))
                    .child(switch("sw-off", false, window, cx))
                    .child(toggle("tg-on", true, window, cx))
                    .child(toggle("tg-off", false, window, cx))
                    .child(solid_button("btn-solid", "Create Mind", false, None, window, cx))
                    .child(solid_button("btn-disabled", "Save", true, None, window, cx))
                    .child(close_button("btn-close", None, window, cx))
                    .child(div().flex().gap_2().child(kbd("⌘K", cx)).child(kbd("Ctrl+Shift+N", cx))),
            )
            .child(
                div().flex().items_center().gap_4().child(div().text_size(r(13.)).text_color(t.c.graphite).child(format!("Speaking speed {:.1}x", 0.5 + self.speed))).child(
                    slider("speed", self.speed, 220., { let me = cx.entity(); move |v, _, cx| me.update(cx, |g, cx| { g.speed = v; cx.notify(); }) }, |_, _| {}, window, cx),
                ),
            );

        let body = div().absolute().top(px(16.)).left(px(16.)).children(menu(
                "g-menu",
                o[0],
                vec![
                    MenuEntry::Group("Mind".into()),
                    MenuEntry::Row { label: "Duragon".into(), kbd: None, checked: true, focused: false },
                    MenuEntry::Row { label: "Rename".into(), kbd: Some("F2".into()), checked: false, focused: true },
                    MenuEntry::Separator,
                    MenuEntry::Row { label: "Move to Trash".into(), kbd: Some("⌘⌫".into()), checked: false, focused: false },
                ],
                std::rc::Rc::new(|_, _| {}),
                window,
                cx,
            ));
        let menu_stage = self.stage(0, cx, body);
        let body = div()
                .absolute()
                .top(px(90.))
                .left(px(40.))
                .child(div().text_size(r(15.)).text_color(t.c.ink).child("E = mc²"))
                .child(div().absolute().top(px(28.)).left(px(0.)).w(px(250.)).children(tooltip("g-tip", o[1], "energy equals mass times the speed of light squared", window, cx)));
        let tip_stage = self.stage(1, cx, body);
        let me = cx.entity();
        let body = div().absolute().inset_0().child(div().p_4().text_size(r(14.)).text_color(t.c.ink).child("Page content underneath")).children(dialog(
                "g-dialog",
                o[2],
                Some(Box::new(move |_, _, cx| {
                    me.update(cx, |g, cx| {
                        g.open[2] = false;
                        cx.notify();
                    });
                })),
                px(11.),
                div().flex().flex_col().gap_3().w(r(300.)).pt(r(22.)).pb(r(20.)).pl(r(22.)).pr(r(56.)).child(div().font_family(t.font.serif).text_size(r(20.)).child("Delete this note?")).child(
                    div().text_size(r(13.)).text_color(t.c.graphite).child("It moves to the trash and stays there for thirty days."),
                ),
                window,
                cx,
            ));
        let dialog_stage = self.stage(2, cx, body);
        let body = sheet("g-sheet", o[3], Drawer { side: Side::Right, width: 230., slide: 230. }, div().p_4().text_size(r(14.)).child("Chat panel"), window, cx);
        let sheet_stage = self.stage(3, cx, body);
        let body = div().absolute().left(px(24.)).bottom(px(20.)).children(toast("g-toast", o[4], "Moved to Trash", Some("Undo".into()), window, cx));
        let toast_stage = self.stage(4, cx, body);
        let body = div()
                .absolute()
                .top(px(16.))
                .left(px(16.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(select_trigger("g-select", "sonnet", o[5], window, cx))
                .children(menu(
                    "g-select-list",
                    o[5],
                    vec![
                        MenuEntry::Row { label: "sonnet".into(), kbd: None, checked: true, focused: false },
                        MenuEntry::Row { label: "opus".into(), kbd: None, checked: false, focused: false },
                        MenuEntry::Row { label: "haiku".into(), kbd: None, checked: false, focused: false },
                    ],
                    std::rc::Rc::new(|_, _| {}),
                    window,
                    cx,
                ));
        let select_stage = self.stage(5, cx, body);

        let palette = card(&t).rounded(r(14.)).overflow_hidden().w(r(560.)).child(command_list(
            "g-cmd",
            "",
            vec![
                CommandRow { title: "Welcome to Duragon".into(), hint: None, icon: CommandIcon::Note },
                CommandRow { title: "Scratch".into(), hint: None, icon: CommandIcon::Note },
                CommandRow { title: "New note: Ideas".into(), hint: None, icon: CommandIcon::Create },
            ],
            0,
            window,
            cx,
        ));
        let rows = (1..=24).map(|i| div().py(px(3.)).text_size(r(13.)).child(format!("Scrollable row {i}")));
        let scroller = div().w(r(260.)).h(px(130.)).rounded(r(10.)).border_1().border_color(t.c.rule).bg(t.c.paper).px(px(8.)).child(scroll_area(
            "g-scroll",
            &self.scroll,
            div().flex().flex_col().py(px(8.)).children(rows),
            cx,
        ));

        div()
            .size_full()
            .bg(t.c.paper)
            .text_color(t.c.ink)
            .font_family(t.font.sans)
            .text_size(t.size.note)
            .p_6()
            .flex()
            .flex_col()
            .gap_5()
            .child(div().font_family(t.font.serif).text_size(px(34.)).font_weight(FontWeight(500.)).child(if t.dark { "Kit gallery, dark" } else { "Kit gallery, light" }))
            .child(controls)
            .child(heading(&t, "Surfaces"))
            .child(div().grid().grid_cols(3).gap_4().child(menu_stage).child(tip_stage).child(dialog_stage).child(sheet_stage).child(toast_stage).child(select_stage))
            .child(heading(&t, "Command list and scroll"))
            .child(div().flex().gap_6().child(palette).child(scroller))
    }
}
