//! The Godot scene designer in a tab: opening it for a `.tscn` (View Designer, Shift+F7, or the tab strip's
//! button), View Code (F7), the code's caret selecting the node it is on, and opening the scripts and scenes
//! it points to.

use super::*;
use crate::godot_designer::{GodotDesigner, GodotEvent};

impl Workbench {
    /// Whether an installed module that is turned on brings this designer (`godot`).
    pub(super) fn module_designer(&self, kind: &str) -> bool {
        let disabled: Vec<String> = self.settings.get("modules.disabled", Vec::new());
        self.modules.iter().any(|m| !disabled.contains(&m.id) && m.designers.iter().any(|d| d == kind))
    }

    /// Opens (or shows) the designer of a Godot scene (it comes with the Godot module).
    pub(super) fn open_godot_designer(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.module_designer("godot") {
            self.log("View Designer: the Godot scene designer comes with the Godot module; install it from the Modules view.");
            self.show_panel(PanelView::Output, cx);
            return;
        }
        if let Some(i) = self.tabs.iter().position(|t| matches!(&t.page, Some(Page::Godot(d)) if bf_core::paths::same_path(&d.read(cx).path, &path))) {
            self.activate(i, window, cx);
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.log(format!("Could not open {}: {e}", path.display()));
                return;
            }
        };
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let saved = String::from_utf8_lossy(if bom { &bytes[3..] } else { &bytes[..] }).into_owned();
        let editor = cx.new(|cx| EditorView::new(&saved, Some(path.clone()), cx));
        // The scene open as text with unsaved edits: the designer starts from those.
        let open_text = self.tabs.iter().find(|t| t.is_document() && t.path.as_deref().is_some_and(|p| bf_core::paths::same_path(p, &path))).map(|t| t.editor.read(cx).state.buffer.text());
        editor.update(cx, |e, cx| {
            self.configure_editor(e);
            if let Some(text) = &open_text {
                e.replace_text_minimal(text, cx);
                if *text == saved.replace("\r\n", "\n") {
                    e.state.buffer.mark_saved();
                }
            }
        });
        let view = cx.new(|cx| GodotDesigner::new(editor.clone(), path.clone(), cx));
        let sub = cx.subscribe_in(&view, window, Self::on_godot_event);
        let title = format!("{} [Scene]", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        self.add_tab(editor, Some(path), title, bom, window, cx);
        if let Some(tab) = self.tabs.last_mut() {
            tab.page = Some(Page::Godot(view.clone()));
            tab._subs.push(sub);
        }
        view.read(cx).focus(window);
        cx.notify();
    }

    /// The code's caret moved in a `.tscn`: its open designer selects the node there.
    pub(super) fn follow_godot_caret(&mut self, editor: &Entity<EditorView>, window: &Window, cx: &mut Context<Self>) {
        if !editor.focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(path) = self.tabs.iter().find(|t| t.editor == *editor && t.is_document()).and_then(|t| t.path.clone()) else { return };
        if !bf_core::godot::is_scene(&path) {
            return;
        }
        let line = editor.read(cx).state.caret().line;
        for t in &self.tabs {
            if let Some(Page::Godot(d)) = &t.page
                && bf_core::paths::same_path(&d.read(cx).path, &path)
            {
                d.update(cx, |d, cx| d.select_line(line, cx));
            }
        }
    }

    fn on_godot_event(&mut self, view: &Entity<GodotDesigner>, event: &GodotEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            GodotEvent::ViewCode { line } => {
                let path = view.read(cx).path.clone();
                self.open_file(path, line.map(|line| Point { line, col: 0 }), window, cx);
            }
            GodotEvent::Bake(scene) => {
                let mut sent = false;
                for p in self.plugins.iter().filter(|p| p.manifest.designers.iter().any(|d| d == "godot")) {
                    p.event("godotBake", Some(scene));
                    sent = true;
                }
                if !sent {
                    view.update(cx, |d, cx| d.bake_unavailable(cx));
                }
            }
            GodotEvent::Open(file) => {
                if bf_core::godot::is_scene(file) {
                    self.open_godot_designer(file.clone(), window, cx);
                } else {
                    self.open_file(file.clone(), None, window, cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ViewDesigner;
    use crate::workbench::settings_page::view_tests::workbench;

    const SCENE: &str = r#"[gd_scene format=3]

[sub_resource type="RectangleShape2D" id="box"]
size = Vector2(40, 40)

[node name="Level" type="Node2D"]

[node name="Player" type="CharacterBody2D" parent="."]
position = Vector2(200, 100)

[node name="Shape" type="CollisionShape2D" parent="Player"]
shape = SubResource("box")
"#;

    fn selector(name: &str) -> &'static str {
        Box::leak(name.to_owned().into_boxed_str())
    }

    fn bounds(cx: &mut gpui::VisualTestContext, name: &str) -> gpui::Bounds<gpui::Pixels> {
        cx.run_until_parked();
        cx.debug_bounds(selector(name)).unwrap_or_else(|| panic!("{name} is drawn"))
    }

    fn click(cx: &mut gpui::VisualTestContext, name: &str) {
        let b = bounds(cx, name);
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }

    /// Shift+F7 on a scene opens its designer: nodes are selected in the tree and on the canvas, dragged,
    /// added from the class list, set in the inspector, renamed, deleted and undone, all through the file.
    #[gpui::test]
    fn designs_a_godot_scene(cx: &mut gpui::TestAppContext) {
        let (guard, wb, cx) = workbench(cx, "godot-designer");
        let dir = guard.dir.join("game");
        std::fs::create_dir_all(dir.join("levels")).unwrap();
        std::fs::write(dir.join("project.godot"), "config_version=5\n").unwrap();
        let file = dir.join("levels").join("level.tscn");
        std::fs::write(&file, SCENE).unwrap();
        wb.update_in(cx, |wb, window, cx| {
            wb.open_folder(dir.clone(), window, cx);
            wb.open_file(file.clone(), None, window, cx);
        });
        cx.run_until_parked();
        // Without the Godot module there is no designer.
        cx.dispatch_action(ViewDesigner);
        cx.run_until_parked();
        wb.read_with(cx, |wb, _| assert!(!matches!(wb.tabs[wb.active.unwrap()].page, Some(Page::Godot(_)))));
        let module = guard.dir.join("config/modules/godot");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("module.json"), r#"{ "id": "byteforge.godot", "name": "Godot", "designers": ["godot"] }"#).unwrap();
        wb.update_in(cx, |wb, _, cx| {
            wb.modules = bf_core::plugins::discover(&wb.paths.user_modules());
            wb.refresh_module_contributions(cx);
        });
        cx.dispatch_action(ViewDesigner);
        cx.run_until_parked();
        let designer = wb.read_with(cx, |wb, _| match wb.active.and_then(|i| wb.tabs[i].page.clone()) {
            Some(Page::Godot(d)) => d,
            _ => panic!("the active tab is the Godot designer"),
        });
        wb.read_with(cx, |wb, _| assert_eq!(wb.tabs[wb.active.unwrap()].title, "level.tscn [Scene]"));
        designer.read_with(cx, |d, _| assert_eq!(d.mode(), bf_core::godot::Mode::TwoD));
        let text = |wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext| {
            wb.read_with(cx, |wb, cx| wb.tabs.iter().find(|t| matches!(t.page, Some(Page::Godot(_)))).unwrap().editor.read(cx).state.buffer.text())
        };
        bounds(cx, "godot-view");
        // Draw once more: the canvas has its size now, so the scene gets framed.
        designer.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        bounds(cx, "godot-view");

        // Drag the collision shape (centered on the player at 200, 100): the shape moves by its position.
        let from = designer.read_with(cx, |d, _| d.window_point(200.0, 100.0)).unwrap();
        let to = designer.read_with(cx, |d, _| d.window_point(230.0, 110.0)).unwrap();
        cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(from + gpui::point(px(5.), px(0.)), Some(MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert_eq!(d.selected_path(), Some("Player/Shape"), "{:?}", d.message()));
        assert!(text(&wb, cx).contains("shape = SubResource(\"box\")\nposition = Vector2(30, 10)\n"), "{}", text(&wb, cx));

        // Select the player in the tree and set its position in the inspector.
        click(cx, "godot-node-1");
        click(cx, "godot-prop-position");
        cx.simulate_input("10, 20");
        cx.press("enter");
        cx.run_until_parked();
        assert!(text(&wb, cx).contains("[node name=\"Player\" type=\"CharacterBody2D\" parent=\".\"]\nposition = Vector2(10, 20)\n"), "{}", text(&wb, cx));

        // Add a Sprite2D under it from the class list (typed and picked with Enter).
        click(cx, "godot-add-node");
        cx.simulate_input("Sprite2D");
        cx.press("enter");
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert_eq!(d.selected_path(), Some("Player/Sprite2D"), "{:?}", d.message()));
        assert!(text(&wb, cx).contains("[node name=\"Sprite2D\" type=\"Sprite2D\" parent=\"Player\"]"), "{}", text(&wb, cx));

        // Rename it (F2), then delete it and undo.
        cx.press("f2");
        cx.simulate_input("Body");
        cx.press("enter");
        cx.run_until_parked();
        assert!(text(&wb, cx).contains("[node name=\"Body\" type=\"Sprite2D\" parent=\"Player\"]"), "{}", text(&wb, cx));
        cx.press("delete");
        cx.run_until_parked();
        assert!(!text(&wb, cx).contains("name=\"Body\""));
        cx.press("ctrl-z");
        cx.run_until_parked();
        assert!(text(&wb, cx).contains("name=\"Body\""));

        // Typing in the text shows in the designer.
        let code_editor = wb.read_with(cx, |wb, _| wb.tabs.iter().find(|t| t.is_document()).unwrap().editor.clone());
        let now = text(&wb, cx);
        code_editor.update(cx, |e, cx| e.replace_text_minimal(&now.replace("name=\"Body\"", "name=\"Hero\""), cx));
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert!(d.model().unwrap().nodes.iter().any(|n| n.path == "Player/Hero")));
    }

    const WORLD: &str = r#"[gd_scene format=3]

[sub_resource type="BoxMesh" id="box"]
size = Vector3(2, 2, 2)

[node name="World" type="Node3D"]

[node name="Crate" type="MeshInstance3D" parent="."]
mesh = SubResource("box")

[node name="Spawn" type="Marker3D" parent="."]
position = Vector3(4, 0, 0)

[node name="Tree" type="Node3D" parent="."]
position = Vector3(-4, 0, 0)
"#;

    /// A 3D scene opens in the 3D view: a click selects what's under it, the gizmo's X arrow moves it along X,
    /// a marker selects a node without geometry, and Godot's bake (here: given directly) draws what the scripts
    /// built, moving with its node.
    #[gpui::test]
    fn designs_a_godot_scene_in_3d(cx: &mut gpui::TestAppContext) {
        let (guard, wb, cx) = workbench(cx, "godot-3d");
        let dir = guard.dir.join("game");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("project.godot"), "config_version=5\n").unwrap();
        let file = dir.join("world.tscn");
        std::fs::write(&file, WORLD).unwrap();
        let module = guard.dir.join("config/modules/godot");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("module.json"), r#"{ "id": "byteforge.godot", "name": "Godot", "designers": ["godot"] }"#).unwrap();
        wb.update_in(cx, |wb, window, cx| {
            wb.modules = bf_core::plugins::discover(&wb.paths.user_modules());
            wb.refresh_module_contributions(cx);
            wb.open_folder(dir.clone(), window, cx);
            wb.open_godot_designer(file.clone(), window, cx);
        });
        cx.run_until_parked();
        let designer = wb.read_with(cx, |wb, _| match wb.active.and_then(|i| wb.tabs[i].page.clone()) {
            Some(Page::Godot(d)) => d,
            _ => panic!("the active tab is the Godot designer"),
        });
        designer.read_with(cx, |d, _| assert_eq!(d.mode(), bf_core::godot::Mode::Perspective));
        let text = |wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext| {
            wb.read_with(cx, |wb, cx| wb.tabs.iter().find(|t| matches!(t.page, Some(Page::Godot(_)))).unwrap().editor.read(cx).state.buffer.text())
        };
        bounds(cx, "godot-view");
        designer.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        bounds(cx, "godot-view");
        // The module isn't running here: the view says so and draws what the file describes.
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert!(d.bake_status().is_some_and(|m| m.contains("isn't running")), "{:?}", d.bake_status()));

        // Click the crate.
        let at = designer.read_with(cx, |d, _| d.window_point3([0.0, 0.0, 0.0])).unwrap();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert_eq!(d.selected_path(), Some("Crate"), "{:?}", d.message()));

        // Drag the gizmo's X arrow (it reaches 80 px), grabbed 40 px out, by what's 1 m further along X there.
        let (g, grab, to) = designer.read_with(cx, |d, _| {
            let (o, half) = (d.window_point3([0.0; 3]).unwrap(), d.window_point3([0.5, 0.0, 0.0]).unwrap());
            let per_meter = f32::from((half.x - o.x).abs().max((half.y - o.y).abs())) * 2.0;
            let g = 40.0 / per_meter;
            (g, d.window_point3([g, 0.0, 0.0]).unwrap(), d.window_point3([g + 1.0, 0.0, 0.0]).unwrap())
        });
        assert!(g > 0.0);
        cx.simulate_mouse_down(grab, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(grab + (to - grab) / 2.0, Some(MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        let moved = text(&wb, cx);
        let line = moved.lines().find(|l| l.starts_with("position = Vector3(") && !l.contains("(4, 0, 0)") && !l.contains("(-4, 0, 0)")).unwrap_or_else(|| panic!("{moved}"));
        let nums: Vec<f32> = line.trim_start_matches("position = Vector3(").trim_end_matches(')').split(", ").map(|n| n.parse().unwrap()).collect();
        assert!((nums[0] - 1.0).abs() < 0.01 && nums[1] == 0.0 && nums[2] == 0.0, "1 m along X: {line}");
        cx.press("ctrl-z");
        cx.run_until_parked();

        // The spawn point has no geometry: a marker, which selects it.
        let at = designer.read_with(cx, |d, _| d.window_point3([4.0, 0.0, 0.0])).unwrap();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert_eq!(d.selected_path(), Some("Spawn")));

        // Godot's bake: a box the tree's script built, around the tree's origin. It's drawn where the tree is
        // and picks the tree.
        let (verts, indices) = bf_core::godot::solid("BoxMesh", &|_| None).unwrap();
        designer.update(cx, |d, cx| d.set_baked(vec![bf_core::godot::Baked { path: "Tree".into(), color: 0x308030ff, verts, indices }], cx));
        cx.run_until_parked();
        let at = designer.read_with(cx, |d, _| d.window_point3([-4.0, 0.0, 0.0])).unwrap();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        designer.read_with(cx, |d, _| assert_eq!(d.selected_path(), Some("Tree")));
    }
}
