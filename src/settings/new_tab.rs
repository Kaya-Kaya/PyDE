use super::{DEFAULTS, Layers, Settings, get, window::SettingsView};
use crate::{
    icons::Icon,
    workspace::{Shells, typography},
};
use gpui::{
    AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, Sizable, checkbox::Checkbox};
use std::collections::BTreeMap;
use toml::{Table, Value};

const MAX_RECENTS: usize = 10;

#[derive(Clone, PartialEq)]
pub(crate) struct Visibility {
    pub recent_limit: usize,
    visible: BTreeMap<String, bool>,
    pub(super) order: BTreeMap<String, Vec<String>>,
}

impl Visibility {
    pub(super) fn read(user: &Table) -> Self {
        let mut values = BTreeMap::new();
        for source in [&*DEFAULTS, user] {
            if let Some(items) = get(source, &["appearance", "new_tab"]).and_then(Value::as_table) {
                for (key, value) in items {
                    if key != "recent_limit"
                        && let Some(visible) = value.as_bool()
                    {
                        values.insert(key.clone(), visible);
                    }
                }
            }
        }
        let order = get(user, &["appearance", "new_tab", "order"])
            .and_then(Value::as_table)
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.clone(), value.clone().try_into().ok()?)))
            .collect();
        Self {
            recent_limit: get(user, &["appearance", "new_tab", "recent_limit"])
                .and_then(Value::as_integer)
                .unwrap_or_else(|| {
                    DEFAULTS["appearance"]["new_tab"]["recent_limit"]
                        .as_integer()
                        .unwrap()
                })
                .clamp(1, MAX_RECENTS as i64) as usize,
            visible: values,
            order,
        }
    }

    pub fn rank(&self, parent: &str, key: &str) -> usize {
        self.order
            .get(parent)
            .and_then(|items| {
                // Older section orders omit the logo. Stable sorting keeps it just above New.
                let rank = |name: &str| items.iter().position(|item| item == name);
                rank(key).or_else(|| {
                    if parent == "sections" && key == "logo" {
                        rank("new")
                    } else {
                        None
                    }
                })
            })
            .unwrap_or(usize::MAX)
    }

    pub fn shows(&self, key: &str) -> bool {
        self.visible.get(key).copied().unwrap_or(true)
    }

    pub fn shell(&self, key: &str, index: usize) -> bool {
        self.visible.get(key).copied().unwrap_or(index == 0)
    }

    pub(super) fn changes(&self, old: &Self) -> impl Iterator<Item = (String, bool)> {
        self.visible
            .iter()
            .filter(|(key, value)| old.visible.get(*key) != Some(*value))
            .map(|(key, value)| (key.clone(), *value))
    }
}

#[test]
fn logo_follows_new_tab_visibility_and_section_order() {
    let mut settings = Visibility::read(&Table::new());
    assert!(settings.shows("logo"));
    let mut sections = ["logo", "new", "actions", "recents"];
    settings.order.insert(
        "sections".into(),
        vec!["actions".into(), "new".into(), "recents".into()],
    );
    sections.sort_by_key(|key| settings.rank("sections", key));
    assert_eq!(sections, ["actions", "logo", "new", "recents"]);

    let custom = r#"
        [appearance.new_tab]
        logo = false
        [appearance.new_tab.order]
        sections = ["new", "actions", "recents", "logo"]
    "#;
    let settings = Visibility::read(&custom.parse().unwrap());
    assert!(!settings.shows("logo"));
    sections.sort_by_key(|key| settings.rank("sections", key));
    assert_eq!(sections, ["new", "actions", "recents", "logo"]);
}

struct Node {
    label: String,
    group: Option<&'static str>,
    children: Vec<Node>,
    // Include hidden descendants when computing a collapsed group's checkbox.
    leaves: Vec<(String, bool)>,
}

impl Node {
    fn key(&self) -> &str {
        self.group.unwrap_or_else(|| &self.leaves[0].0)
    }
    fn leaf(key: &str, label: &str, checked: bool) -> Self {
        Self {
            label: label.into(),
            group: None,
            children: vec![],
            leaves: vec![(key.into(), checked)],
        }
    }

    fn group(key: &'static str, label: &'static str, children: Vec<Self>) -> Self {
        let leaves = children
            .iter()
            .flat_map(|child| child.leaves.iter().cloned())
            .collect();
        Self {
            label: label.into(),
            group: Some(key),
            children,
            leaves,
        }
    }
}

#[derive(Clone)]
pub(super) struct RowDrag {
    parent: &'static str,
    index: usize,
    label: String,
}

impl RowDrag {
    fn insertion(
        &self,
        rows: &[gpui::Bounds<gpui::Pixels>],
        pointer: gpui::Point<gpui::Pixels>,
    ) -> Option<(usize, gpui::Pixels)> {
        let first = rows.first()?;
        let last = rows.last()?;
        if !first.union(last).contains(&pointer) || self.index >= rows.len() {
            return None;
        }
        let slot = rows.partition_point(|row| row.center().y <= pointer.y);
        let target = slot - usize::from(slot > self.index);
        let y = match slot {
            0 => first.top(),
            n if n == rows.len() => last.bottom(),
            n => (rows[n - 1].bottom() + rows[n].top()) / 2.,
        };
        (target != self.index).then_some((target, y))
    }
}

impl Render for RowDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_size(typography::interface(cx))
            .child(self.label.clone())
    }
}

impl SettingsView {
    pub(super) fn new_tab_controls(
        &self,
        settings: &Settings,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let visibility = &settings.new_tab;
        let item = |key: &str, label: &str| Node::leaf(key, label, visibility.shows(key));
        let shells = Shells::available(cx)
            .iter()
            .enumerate()
            .map(|(index, shell)| {
                let label = if index == 0 {
                    format!("{} (Default)", shell.name)
                } else {
                    shell.name.clone()
                };
                Node::leaf(&shell.key, &label, visibility.shell(&shell.key, index))
            })
            .collect();
        let groups = vec![
            item("logo", &format!("{} icon", crate::APP_TITLE)),
            Node::group(
                "new",
                "New…",
                vec![
                    Node::group(
                        "files",
                        "Files",
                        vec![
                            item("python", "Python"),
                            item("notebook", "Jupyter"),
                            item("markdown", "Markdown"),
                        ],
                    ),
                    Node::group("shells", "Shells", shells),
                ],
            ),
            Node::group(
                "actions",
                "Actions",
                vec![
                    item("open_file", "Open File"),
                    item("open_folder", "Open Folder"),
                    item("new_project", "New Project"),
                ],
            ),
            Node::group(
                "recents",
                "Recents",
                vec![
                    item("recent_files", "Recent Files"),
                    item("recent_projects", "Recent Projects"),
                ],
            ),
        ];
        let rows = self.visibility_branch("sections", groups, 0, &mut 0, visibility, cx);
        div()
            .id("new-tab-settings")
            .debug_selector(|| "new-tab-settings".into())
            .mt_3()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .mb_2()
                    .flex()
                    .justify_between()
                    .child("New Tab")
                    .children(self.reset("appearance.new_tab.order", cx)),
            )
            .child(
                div()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .overflow_hidden()
                    .child(rows),
            )
            .child(
                div()
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().child("Recent entries per list"))
                    .children(self.reset("appearance.new_tab.recent_limit", cx))
                    .child(self.number_box(
                        super::number_box::NumberBox {
                            input: self.recent_limit.state.clone(),
                            label: "Recent entries per list",
                            min: 1,
                            max: MAX_RECENTS as u8,
                            value: visibility.recent_limit as u8,
                            set: |s, n| s.new_tab.recent_limit = usize::from(n),
                        },
                        cx,
                    )),
            )
    }

    fn visibility_branch(
        &self,
        parent: &'static str,
        mut nodes: Vec<Node>,
        depth: usize,
        stripe: &mut usize,
        visibility: &Visibility,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut rows = Vec::new();
        let active = self.new_tab_drag.as_ref().and_then(|drag| drag.upgrade());
        nodes.retain(|node| !node.leaves.is_empty());
        nodes.sort_by_key(|node| visibility.rank(parent, node.key()));
        let siblings: Vec<_> = nodes.iter().map(|node| node.key().to_owned()).collect();
        for (index, node) in nodes.into_iter().enumerate() {
            let drag = RowDrag {
                parent,
                index,
                label: node.label.clone(),
            };
            let Node {
                label,
                group,
                children,
                leaves,
            } = node;
            let expanded = group.is_some_and(|key| !self.collapsed_new_tab_groups.contains(key));
            let checked = leaves.iter().all(|(_, visible)| *visible);
            let mixed = !checked && leaves.iter().any(|(_, visible)| *visible);
            let key = group.unwrap_or_else(|| &leaves[0].0);
            let reset = group.is_none()
                && self.local
                && cx.try_global::<Layers>().is_some_and(|layers| {
                    get(&layers.local, &["appearance", "new_tab", key]).is_some()
                });
            let path = format!("appearance.new_tab.{key}");
            let checkbox = Checkbox::new("visible")
                .small()
                .checked(checked)
                .indeterminate(mixed)
                .accessibility_label(label.clone())
                .label(label)
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    this.change(cx, |settings| {
                        for (key, _) in &leaves {
                            settings.new_tab.visible.insert(key.clone(), *checked);
                        }
                    });
                }));
            let indent = cx.theme().font_size;
            let row = div()
                .flex()
                .items_center()
                .pr_2()
                .py_1()
                .pl(indent * 0.5)
                .child(
                    div()
                        .id("drag-handle")
                        .aria_label(format!("Reorder {}", drag.label))
                        .cursor(gpui::CursorStyle::OpenHand)
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(indent * 1.5)
                        .h(indent)
                        .text_color(cx.theme().muted_foreground)
                        .hover(|s| s.text_color(cx.theme().foreground))
                        .on_drag(drag, {
                            let view = cx.entity();
                            move |drag, _, _, cx| {
                                let preview = cx.new(|_| drag.clone());
                                view.update(cx, |this, cx| {
                                    this.new_tab_drag = Some(preview.downgrade());
                                    cx.notify();
                                });
                                preview
                            }
                        })
                        .child(Icon::DragHandle.compact()),
                )
                .child(
                    div()
                        .id("disclosure")
                        .ml(indent * depth as f32)
                        .w(indent * 1.5)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(group, |d, key| {
                            d.cursor_pointer()
                                .aria_label(format!(
                                    "{} {key}",
                                    if expanded { "Collapse" } else { "Expand" }
                                ))
                                .child(Icon::disclosure(expanded).compact())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.collapsed_new_tab_groups.remove(key) {
                                        this.collapsed_new_tab_groups.insert(key);
                                    }
                                    cx.notify();
                                }))
                        }),
                )
                .child(checkbox)
                .child(div().flex_1())
                .when(reset, |d| {
                    d.child(
                        div()
                            .id("reset")
                            .text_size(typography::secondary(cx))
                            .text_color(cx.theme().blue)
                            .cursor_pointer()
                            .child("Reset")
                            .on_click(cx.listener({
                                let path = path.clone();
                                move |this, _, _, cx| this.reset_key(&path, cx)
                            })),
                    )
                });
            let header = div()
                .id(SharedString::from(path))
                .when(*stripe % 2 == 1, |d| {
                    d.bg(cx.theme().foreground.opacity(0.05))
                })
                .child(row);
            *stripe += 1;
            let mut block = div().relative().child(header);
            if let Some(key) = group.filter(|_| expanded) {
                block = block.child(self.visibility_branch(
                    key,
                    children,
                    depth + 1,
                    stripe,
                    visibility,
                    cx,
                ));
            }
            rows.push(block);
        }
        let list = div().children(rows);
        let Some(active) =
            active.filter(|drag| cx.has_active_drag() && drag.read(cx).parent == parent)
        else {
            return list;
        };
        // Measure whole sibling blocks, including any expanded descendants.
        let bounds = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let measured = bounds.clone();
        let paint = bounds.clone();
        div()
            .relative()
            .child(list.on_children_prepainted(move |children, _, _| {
                *measured.borrow_mut() = children.to_vec();
            }))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |area, _, window, cx| {
                        if let Some((_, y)) = active
                            .read(cx)
                            .insertion(&paint.borrow(), window.mouse_position())
                        {
                            let line = gpui::Bounds::new(
                                gpui::point(area.left(), y - px(1.)),
                                gpui::size(area.size.width, px(2.)),
                            );
                            window.paint_quad(gpui::fill(line, cx.theme().primary));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_drop(cx.listener(move |this, drag: &RowDrag, window, cx| {
                if drag.parent == parent
                    && let Some((target, _)) =
                        drag.insertion(&bounds.borrow(), window.mouse_position())
                {
                    let mut next = siblings.clone();
                    let key = next.remove(drag.index);
                    next.insert(target, key);
                    this.change(cx, |settings| {
                        settings.new_tab.order.insert(parent.into(), next);
                    });
                }
            }))
    }
}
