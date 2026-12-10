//! The TODOS panel: TODO / FIXME / BUG / HACK / XXX / NOTE comments of the whole workspace, as a tree by file.

use super::*;

impl Workbench {
    /// Rescans the workspace for tagged comments (off the UI thread); runs on folder open and file changes.
    pub(super) fn refresh_todos(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        self.todo_scan = Some(cx.spawn(async move |this, cx| {
            let todos = cx.background_executor().spawn(async move { bf_core::todos::scan_files(&workspace.files()) }).await;
            let _ = this.update(cx, |wb, cx| {
                wb.todo_scan = None;
                if wb.todos != todos {
                    wb.todos = todos;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn render_todos(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = Theme::global(cx);
        let muted = t.c("foreground.muted");
        if self.todos.is_empty() {
            let tags = bf_core::todos::TAGS.join(", ");
            return div().p_3().text_color(muted).child(format!("No {tags} comments in the workspace.")).into_any_element();
        }
        let root = self.workspace.root();
        let icon_size = t.m("panel.iconSize", 14.0);
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        let mut current: Option<&PathBuf> = None;
        for (i, (path, todo)) in self.todos.iter().enumerate() {
            let collapsed = self.todo_collapsed.contains(path);
            if current != Some(path) {
                current = Some(path);
                let count = self.todos.iter().filter(|(p, _)| p == path).count();
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = path.parent().map(|p| root.as_ref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).display().to_string()).unwrap_or_default();
                let toggle = path.clone();
                rows.push(
                    div()
                        .id(SharedString::from(format!("todo-file-{i}")))
                        .px_3()
                        .pt_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.c("list.hoverBackground")))
                        .child(icon(if collapsed { "chevronRight" } else { "chevronDown" }, icon_size, t.c("icon.foreground")))
                        .child(crate::explorer::file_icon_view(&name, false, false, t.m("explorer.iconSize", 15.0), &t))
                        .child(div().whitespace_nowrap().font_weight(gpui::FontWeight::SEMIBOLD).child(name))
                        .child(div().whitespace_nowrap().text_size(px(11.)).text_color(muted).child(dir))
                        .child(div().px(px(6.)).rounded(px(9.)).text_size(px(11.)).bg(t.bg("badge.background")).text_color(t.c("badge.foreground")).child(count.to_string()))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if !wb.todo_collapsed.remove(&toggle) {
                                wb.todo_collapsed.insert(toggle.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            if collapsed {
                continue;
            }
            let color = match todo.tag {
                "BUG" | "FIXME" => t.c("problemsErrorIcon.foreground"),
                "TODO" | "HACK" | "XXX" => t.c("problemsWarningIcon.foreground"),
                _ => t.c("problemsInfoIcon.foreground"),
            };
            let (p, at) = (path.clone(), Point::new(todo.line, todo.col));
            rows.push(
                div()
                    .id(SharedString::from(format!("todo-{i}")))
                    .pl(px(40.))
                    .pr_3()
                    .py(px(1.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.c("list.hoverBackground")))
                    .child(div().w(px(44.)).flex_none().font_weight(gpui::FontWeight::BOLD).text_color(color).child(todo.tag))
                    .child(div().whitespace_nowrap().overflow_hidden().child(todo.text.clone()))
                    .child(div().whitespace_nowrap().text_size(px(11.)).text_color(muted).child(format!("Ln {}", todo.line + 1)))
                    .on_click(cx.listener(move |wb, _, w, cx| wb.open_file(p.clone(), Some(at), w, cx)))
                    .into_any_element(),
            );
        }
        div().id("todos").size_full().overflow_y_scroll().text_size(px(12.)).children(rows).into_any_element()
    }
}
