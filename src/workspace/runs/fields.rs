//! One row per literal argument, path, or environment key/value pair.
use crate::{icons::Icon, workspace::typography};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
};

struct FieldRow<const N: usize> {
    inputs: [Entity<InputState>; N],
    private: bool,
}

pub(super) struct FieldList<const N: usize> {
    collapsed: bool,
    hints: [&'static str; N],
    rows: Vec<FieldRow<N>>,
}

impl<const N: usize> FieldList<N> {
    pub(super) fn new<T: 'static>(
        hints: [&'static str; N],
        values: impl IntoIterator<Item = ([String; N], bool)>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Entity<Self> {
        let list = cx.new(|cx| {
            let mut list = Self {
                collapsed: false,
                hints,
                rows: Vec::new(),
            };
            for (row, private) in values {
                list.push(row, private, window, cx);
            }
            list
        });
        // The containing dialog needs a new measurement when rows change.
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        list
    }

    pub(super) fn section(list: &Entity<Self>, label: &'static str, cx: &App) -> gpui::Div {
        let collapsed = list.read(cx).collapsed;
        let count = list.read(cx).rows.len();
        let toggle = list.clone();
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .id(label)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w(px(182.))
                    .min_h(px(24.))
                    .flex_shrink_0()
                    .child(Icon::disclosure(!collapsed).compact())
                    .child(label)
                    .on_click(move |_, _, cx| {
                        toggle.update(cx, |list, cx| {
                            list.collapsed = !list.collapsed;
                            cx.notify();
                        })
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(!collapsed, |d| d.child(list.clone()))
                    .when(collapsed, |d| {
                        d.flex()
                            .items_center()
                            .min_h(px(24.))
                            .text_size(typography::secondary(cx))
                            .text_color(cx.theme().muted_foreground)
                            .child(match count {
                                0 => "None".to_string(),
                                1 => "1 item".to_string(),
                                n => format!("{n} items"),
                            })
                    }),
            )
    }

    fn push(
        &mut self,
        values: [String; N],
        private: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut hints = self.hints.into_iter();
        let inputs = values.map(|value| {
            let hint = hints.next().unwrap();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(hint)
            })
        });
        if private {
            inputs[1].update(cx, |field, cx| field.set_masked(true, window, cx));
        }
        self.rows.push(FieldRow { inputs, private });
    }

    pub(super) fn values<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Iterator<Item = ([String; N], bool)> + 'a {
        self.rows.iter().map(|row| {
            (
                row.inputs
                    .each_ref()
                    .map(|field| field.read(cx).value().to_string()),
                row.private,
            )
        })
    }
}

impl FieldList<1> {
    pub(super) fn strings(&self, cx: &App) -> Vec<String> {
        self.values(cx).map(|([value], _)| value).collect()
    }
}

#[gpui::test]
fn masking_preserves_the_actual_environment_value(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_component::init);
    let (list, cx) = cx.add_window_view(|window, cx| {
        let mut list = FieldList {
            collapsed: false,
            hints: ["Key", "Value"],
            rows: Vec::new(),
        };
        list.push(["TOKEN".into(), "demo=value".into()], true, window, cx);
        list
    });
    let value = list.read_with(cx, |list, cx| {
        assert!(!list.rows[0].inputs[0].read(cx).presentation().is_masked());
        assert!(list.rows[0].inputs[1].read(cx).presentation().is_masked());
        assert_eq!(list.values(cx).next().unwrap().0[1], "demo=value");
        list.rows[0].inputs[1].clone()
    });
    cx.update(|window, cx| value.update(cx, |field, cx| field.toggle_masked(window, cx)));
    list.read_with(cx, |list, cx| {
        assert!(!value.read(cx).presentation().is_masked());
        assert_eq!(
            list.values(cx).next(),
            Some((["TOKEN".into(), "demo=value".into()], true))
        );
    });
}

impl<const N: usize> FieldList<N> {
    fn set_private(
        &mut self,
        index: usize,
        private: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = &mut self.rows[index];
        row.private = private;
        row.inputs[1].update(cx, |field, cx| field.set_masked(private, window, cx));
        cx.notify();
    }
}

impl<const N: usize> Render for FieldList<N> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = Button::new("add")
            .small()
            .ghost()
            .accessibility_label("Add row")
            .child(Icon::Plus.compact())
            .on_click(cx.listener(|this, _, window, cx| {
                this.push(std::array::from_fn(|_| String::new()), false, window, cx);
                this.rows.last().unwrap().inputs[0].update(cx, |field, cx| field.focus(window, cx));
                cx.notify();
            }));
        div()
            .flex()
            .items_start()
            .gap_1()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.rows.is_empty().then(|| {
                        div()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .text_size(typography::secondary(cx))
                            .text_color(cx.theme().muted_foreground)
                            .child("None")
                    }))
                    .children(self.rows.iter().enumerate().map(|(index, row)| {
                        div()
                            .id(index)
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(row.inputs.iter().zip(self.hints).map(|(input, hint)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(input).small().aria_label(hint))
                            }))
                            .when(row.private, |d| {
                                let value=row.inputs[1].clone();
                                let masked=value.read(cx).presentation().is_masked();
                                d.child(Button::new("reveal").small().ghost()
                                    .accessibility_label(if masked {"Reveal value"}else{"Hide value"})
                                    .child(Icon::Watch.compact())
                                    .on_click(move |_,window,cx|value.update(cx,|field,cx|field.toggle_masked(window,cx))))
                            })
                            .when(N == 2, |d| {
                                d.child(
                                    Checkbox::new("private")
                                        .small()
                                        .label("Private")
                                        .checked(row.private)
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, window, cx| {
                                                if *checked {return this.set_private(index,true,window,cx);}
                                                let field=this.rows[index].inputs[1].clone();
                                                let answer=window.prompt(gpui::PromptLevel::Warning,"Share this environment variable?",Some("Saving will write its name and value to .pyde/project.toml, which may be committed to Git."), &["Cancel","Make Shared"],cx);
                                                cx.spawn_in(window,async move |this,cx|{
                                                    if matches!(answer.await,Ok(1)) {
                                                        let _=this.update_in(cx,|this,window,cx| {
                                                            if let Some(i)=this.rows.iter().position(|row|row.inputs[1]==field){this.set_private(i,false,window,cx);}
                                                        });
                                                    }
                                                }).detach();
                                            },
                                        )),
                                )
                            })
                            .child(
                                Button::new("remove")
                                    .small()
                                    .ghost()
                                    .accessibility_label("Remove row")
                                    .child(Icon::Close.compact())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rows.remove(index);
                                        cx.notify();
                                    })),
                            )
                    })),
            )
            .child(add)
    }
}
