use super::*;

const LEVEL: &str = r#"[gd_scene load_steps=3 format=3 uid="uid://abc"]

[ext_resource type="Script" path="res://player.gd" id="1_aaaaa"]

[sub_resource type="RectangleShape2D" id="RectangleShape2D_1"]
size = Vector2(40, 20)

[node name="Level" type="Node2D"]

[node name="Player" type="CharacterBody2D" parent="."]
position = Vector2(100, 50)
script = ExtResource("1_aaaaa")

[node name="Shape" type="CollisionShape2D" parent="Player"]
shape = SubResource("RectangleShape2D_1")

[node name="Hud" type="CanvasLayer" parent="."]

[node name="Box" type="VBoxContainer" parent="Hud"]
offset_left = 400.0
offset_right = 600.0
offset_bottom = 100.0

[node name="Title" type="Label" parent="Hud/Box"]
layout_mode = 2
text = "Hello
world"

[node name="Go" type="Button" parent="Hud/Box"]
layout_mode = 2
size_flags_vertical = 3
text = "Go"

[connection signal="pressed" from="Hud/Box/Go" to="Player" method="_on_go"]
"#;

fn scene() -> Scene {
    Scene::parse(LEVEL).unwrap()
}

fn ctx_layout(s: &Scene, mode: Mode) -> SceneLayout {
    let measure = |t: &str, size: f32| t.chars().count() as f32 * size * 0.5;
    let read = |_: &str| None;
    let image = |_: &Path| None;
    layout(s, mode, &Ctx { project: None, viewport: (1152.0, 648.0), measure: &measure, read: &read, image_size: &image })
}

#[test]
fn reads_the_tree_values_and_multiline_props() {
    let s = scene();
    let names: Vec<_> = s.nodes.iter().map(|n| (n.path.as_str(), n.depth, n.parent)).collect();
    assert_eq!(names, [(".", 0, None), ("Player", 1, Some(0)), ("Player/Shape", 2, Some(1)), ("Hud", 1, Some(0)), ("Hud/Box", 2, Some(3)), ("Hud/Box/Title", 3, Some(4)), ("Hud/Box/Go", 3, Some(4))]);
    assert_eq!(s.value(5, "text"), Some(Value::Str("Hello\nworld".into())));
    assert_eq!(s.script_path(1).as_deref(), Some("res://player.gd"));
    assert_eq!(s.value(1, "position").unwrap().nums(), Some(vec![100.0, 50.0]));
    assert_eq!(s.at_line(s.line_of(2) + 1), Some(2));
    assert!(Scene::parse("[gd_resource type=\"Theme\"]\n").is_err());
    assert_eq!(Value::parse("Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 2.5, -3)").unwrap().nums().unwrap()[10], 2.5);
    assert_eq!(Value::parse("&\"default\""), Some(Value::StringName("default".into())));
    assert_eq!(Value::parse("NodePath(\"../A\")"), Some(Value::NodePath("../A".into())));
    assert_eq!(packed_bytes(&Value::parse("PackedByteArray(\"AAABAP//\")").unwrap()), Some(vec![0, 0, 1, 0, 255, 255]));
    assert_eq!(color_rgba(&Value::parse("Color(1, 0, 0.5, 1)").unwrap()), Some(0xff0080ff));
    assert_eq!((fmt_num(2.0), fmt_num(-0.125), fmt_float(3.0), fmt_float(0.5)), ("2".into(), "-0.125".into(), "3.0".into(), "0.5".into()));
}

#[test]
fn sets_and_removes_props_in_place() {
    let s = scene();
    let t = s.set_props(1, &[("position", Some(fmt_vec2(5.0, 6.0))), ("z_index", Some("2".into()))]);
    assert!(t.contains("[node name=\"Player\" type=\"CharacterBody2D\" parent=\".\"]\nposition = Vector2(5, 6)\nscript = ExtResource(\"1_aaaaa\")\nz_index = 2\n"), "{t}");
    let t = Scene::parse(&t).unwrap().set_props(1, &[("z_index", None), ("position", None)]);
    assert!(t.contains("parent=\".\"]\nscript = ExtResource(\"1_aaaaa\")\n\n[node name=\"Shape\""), "{t}");
    // A node with no props gets one under its header.
    let t = s.set_props(0, &[("visible", Some("false".into()))]);
    assert!(t.contains("[node name=\"Level\" type=\"Node2D\"]\nvisible = false\n\n"), "{t}");
}

#[test]
fn renames_with_children_and_connections() {
    let s = scene();
    let t = s.rename(4, "Menu").unwrap();
    assert!(t.contains("[node name=\"Menu\" type=\"VBoxContainer\" parent=\"Hud\"]"));
    assert!(t.contains("[node name=\"Title\" type=\"Label\" parent=\"Hud/Menu\"]"));
    assert!(t.contains("[connection signal=\"pressed\" from=\"Hud/Menu/Go\" to=\"Player\" method=\"_on_go\"]"));
    assert!(s.rename(4, "a/b").is_err());
    assert!(s.rename(3, "Player").is_err());
    Scene::parse(&t).unwrap();
}

#[test]
fn removes_subtrees_and_their_connections() {
    let s = scene();
    let t = s.remove(&[4]).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes.len(), 4);
    assert!(!t.contains("[connection"));
    assert!(t.ends_with("[node name=\"Hud\" type=\"CanvasLayer\" parent=\".\"]\n"), "{t:?}");
    assert!(s.remove(&[0]).is_err());
}

#[test]
fn duplicates_adds_and_pastes() {
    let s = scene();
    let (t, ix) = s.duplicate(1).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].path, "Player2");
    assert_eq!(after.nodes[ix + 1].path, "Player2/Shape");
    assert_eq!(after.nodes[ix + 2].path, "Hud");

    let (t, ix) = s.add_node(4, "Label", "Label", &[("layout_mode", "2".into())]);
    let after = Scene::parse(&t).unwrap();
    assert_eq!((after.nodes[ix].path.as_str(), after.nodes[ix].ty.as_deref()), ("Hud/Box/Label", Some("Label")));
    assert_eq!(after.prop(ix, "layout_mode"), Some("2"));
    // Added at the end of the file: one blank line before, the connection stays.
    assert!(t.contains("[connection"));

    let clip = s.copy_text(2);
    let (t, ix) = s.paste(0, &clip).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].path, "Shape");
    assert!(s.paste(0, "hello").is_err());
}

#[test]
fn instances_scenes_and_sets_resources() {
    let s = scene();
    let (t, ix) = s.instance(0, "res://enemies/slime_blue.tscn", &[("position", fmt_vec2(1.0, 2.0))]);
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].name, "SlimeBlue");
    assert_eq!(after.instance_path(ix).as_deref(), Some("res://enemies/slime_blue.tscn"));
    assert!(t.starts_with("[gd_scene load_steps=4 format=3"), "{t}");
    // The second instance reuses the ext_resource.
    let (t2, _) = after.instance(0, "res://enemies/slime_blue.tscn", &[]);
    assert_eq!(t2.matches("[ext_resource type=\"PackedScene\"").count(), 1);
    assert!(t2.contains("[node name=\"SlimeBlue2\""));

    let t = s.set_resource(2, "texture", "Texture2D", "res://a.png");
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.ext_path(&after.value(2, "texture").unwrap()).as_deref(), Some("res://a.png"));
}

#[test]
fn reparents_and_reorders() {
    let s = scene();
    let (t, ix) = s.reparent(2, 3, None).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].path, "Hud/Shape");
    assert!(s.reparent(1, 2, None).is_err(), "into its own child");
    let (t, ix) = s.reparent(5, 0, None).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].path, "Title");
    assert_eq!(after.nodes[ix].parent, Some(0));

    let (t, ix) = s.move_among_siblings(6, false).unwrap();
    let after = Scene::parse(&t).unwrap();
    assert_eq!(after.nodes[ix].path, "Hud/Box/Go");
    let kids: Vec<_> = after.children(4).map(|k| after.nodes[k].name.clone()).collect();
    assert_eq!(kids, ["Go", "Title"]);
    // Its connection still points at it.
    assert!(t.contains("from=\"Hud/Box/Go\""));
    let (t, _) = after.move_among_siblings(ix, true).unwrap();
    let back = Scene::parse(&t).unwrap();
    assert_eq!(back.children(4).map(|k| back.nodes[k].name.clone()).collect::<Vec<_>>(), ["Title", "Go"]);
}

#[test]
fn lays_out_2d_nodes_and_containers() {
    let s = scene();
    let lay = ctx_layout(&s, Mode::TwoD);
    // The collision shape: 40×20 centered on the player at (100, 50).
    assert_eq!(lay.bounds_of(2), Some(Rect::new(80.0, 40.0, 40.0, 20.0)));
    assert_eq!(lay.hit(100.0, 50.0, 4.0), Some(2));
    // The box is 200×100; the label takes two lines, the button expands into the rest.
    let Some(Frame::Control { rect: title, in_container: true, .. }) = lay.frames.get(&5).copied() else { panic!() };
    assert_eq!(title, Rect::new(0.0, 0.0, 200.0, 46.0));
    let Some(Frame::Control { rect: go, .. }) = lay.frames.get(&6).copied() else { panic!() };
    assert_eq!(go, Rect::new(0.0, 50.0, 200.0, 50.0));
    // Containers' children can't be dragged; the player moves by its position.
    assert!(move_changes(&s, &lay, 6, Mode::TwoD, 5.0, 5.0, None).is_err());
    assert_eq!(move_changes(&s, &lay, 1, Mode::TwoD, 10.0, -3.0, None).unwrap(), [("position".to_owned(), Some("Vector2(110, 47)".to_owned()))]);
    assert_eq!(move_changes(&s, &lay, 1, Mode::TwoD, 3.0, 3.0, Some(8.0)).unwrap(), [("position".to_owned(), Some("Vector2(104, 56)".to_owned()))]);
    let r = resize_changes(&s, &lay, 4, 1, 1, 20.0, 10.0);
    assert_eq!(r, [("offset_right".to_owned(), Some("620.0".to_owned())), ("offset_bottom".to_owned(), Some("110.0".to_owned()))]);
}

#[test]
fn lays_out_3d_nodes_from_each_side() {
    let text = r#"[gd_scene format=3]

[sub_resource type="BoxMesh" id="m"]
size = Vector3(2, 1, 4)

[node name="World" type="Node3D"]

[node name="Group" type="Node3D" parent="."]
transform = Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, 10, 0, 0)

[node name="Crate" type="MeshInstance3D" parent="Group"]
transform = Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 3, 5)
mesh = SubResource("m")

[node name="Lamp" type="OmniLight3D" parent="."]
position = Vector3(-1, 2, 0)
"#;
    let s = Scene::parse(text).unwrap();
    let u = UNITS_PER_METER;
    let top = ctx_layout(&s, Mode::ThreeD(View3::Top));
    assert_eq!(top.bounds_of(2), Some(Rect::new(9.0 * u, 3.0 * u, 2.0 * u, 4.0 * u)));
    assert_eq!(top.items.iter().find(|d| d.node == 3).and_then(|d| d.marker), Some((-u, 0.0)));
    let front = ctx_layout(&s, Mode::ThreeD(View3::Front));
    assert_eq!(front.bounds_of(2), Some(Rect::new(9.0 * u, -3.5 * u, 2.0 * u, u)));
    // Dragging in the top view moves along X and Z, keeping the Transform3D's basis.
    let ch = move_changes(&s, &top, 2, Mode::ThreeD(View3::Top), u, -2.0 * u, None).unwrap();
    assert_eq!(ch, [("transform".to_owned(), Some("Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 3, 3)".to_owned()))]);
    let ch = move_changes(&s, &front, 3, Mode::ThreeD(View3::Front), 0.0, -u, None).unwrap();
    assert_eq!(ch, [("position".to_owned(), Some("Vector3(-1, 3, 0)".to_owned()))]);
    // A point dropped in the top view, in Group's coordinates.
    assert_eq!(local_point(&top, &s, 1, Mode::ThreeD(View3::Top), 12.0 * u, u), Some(vec![("position".to_owned(), "Vector3(2, 0, 1)".to_owned())]));
}

#[test]
fn anchors_controls_and_reads_tilemaps() {
    let text = r#"[gd_scene format=3]

[sub_resource type="TileSet" id="ts"]
tile_size = Vector2i(32, 32)

[node name="Ui" type="Control"]
anchors_preset = 15
anchor_right = 1.0
anchor_bottom = 1.0

[node name="Corner" type="ColorRect" parent="."]
anchor_left = 1.0
anchor_right = 1.0
offset_left = -100.0
offset_bottom = 50.0
color = Color(1, 0, 0, 1)

[node name="Tiles" type="TileMapLayer" parent="."]
tile_map_data = PackedByteArray("AAABAAIAAAAAAAAAAAD//wAAAQAAAAAAAAA=")
tile_set = SubResource("ts")
"#;
    let s = Scene::parse(text).unwrap();
    let lay = ctx_layout(&s, Mode::TwoD);
    assert_eq!(lay.bounds_of(0), Some(Rect::new(0.0, 0.0, 1152.0, 648.0)));
    assert_eq!(lay.bounds_of(1), Some(Rect::new(1052.0, 0.0, 100.0, 50.0)));
    let corner = lay.items.iter().find(|d| d.node == 1).unwrap();
    assert_eq!(corner.shapes[0].fill, Some(0xff0000ff));
    // Two cells: (1, 2) and (-1, 0), 32 px each.
    assert_eq!(lay.bounds_of(2), Some(Rect::new(-32.0, 0.0, 96.0, 96.0)));
    let ch = move_changes(&s, &lay, 1, Mode::TwoD, -10.0, 4.0, None).unwrap();
    assert_eq!(ch[0], ("offset_left".to_owned(), Some("-110.0".to_owned())));
    assert_eq!(ch[3], ("offset_bottom".to_owned(), Some("54.0".to_owned())));
}

#[test]
fn catalog_knows_families_and_inheritance() {
    assert_eq!(family("CharacterBody2D"), Family::Node2D);
    assert_eq!(family("VBoxContainer"), Family::Control);
    assert_eq!(family("OmniLight3D"), Family::Node3D);
    assert_eq!(family("Timer"), Family::Node);
    assert_eq!(family("MyCustomThing"), Family::Node);
    assert!(is_container("MarginContainer") && !is_container("Label"));
    assert_eq!(prop_info("Button", "visible").map(|p| p.default), Some("true"));
    let groups: Vec<_> = addable().into_iter().map(|(g, _)| g).collect();
    assert_eq!(groups, ["2D", "2D Physics", "UI", "Containers", "3D", "3D Physics", "Other"]);
    // Every class's parent is in the catalog.
    for c in CLASSES {
        assert!(c.parent.is_none_or(|p| class(p).is_some()), "{}", c.name);
    }
}

#[test]
fn project_paths() {
    let dir = std::env::temp_dir().join(format!("bf-godot-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("levels")).unwrap();
    std::fs::write(dir.join("project.godot"), "[display]\n\nwindow/size/viewport_width=1280\nwindow/size/viewport_height=720\n").unwrap();
    let scene = dir.join("levels").join("a.tscn");
    assert_eq!(project_dir(&scene).as_deref(), Some(dir.as_path()));
    assert_eq!(path_to_res(&dir, &scene).as_deref(), Some("res://levels/a.tscn"));
    assert_eq!(res_to_path(&dir, "res://levels/a.tscn"), Some(scene));
    assert_eq!(viewport_size(Some(&dir)), (1280.0, 720.0));
    assert_eq!(viewport_size(None), (1152.0, 648.0));
    let _ = std::fs::remove_dir_all(dir);
}

const WORLD: &str = r#"[gd_scene format=3]

[sub_resource type="BoxMesh" id="box"]
size = Vector3(2, 2, 2)

[sub_resource type="StandardMaterial3D" id="red"]
albedo_color = Color(1, 0, 0, 1)

[sub_resource type="SphereShape3D" id="ball"]

[node name="World" type="Node3D"]

[node name="Holder" type="Node3D" parent="."]
transform = Transform3D(0, 0, 1, 0, 1, 0, -1, 0, 0, 10, 0, 0)

[node name="Crate" type="MeshInstance3D" parent="Holder"]
position = Vector3(0, 1, 0)
mesh = SubResource("box")
material_override = SubResource("red")

[node name="Area" type="Area3D" parent="."]

[node name="Shape" type="CollisionShape2D" parent="Area"]

[node name="Ball" type="CollisionShape3D" parent="Area"]
shape = SubResource("ball")

[node name="Wall" type="CSGBox3D" parent="."]
size = Vector3(4, 3, 0.5)
"#;

#[test]
fn primitives_are_closed_triangle_meshes() {
    let none = |_: &str| None;
    for kind in ["BoxMesh", "SphereMesh", "CylinderMesh", "CapsuleMesh", "TorusMesh", "PrismMesh", "PlaneMesh", "QuadMesh", "CSGCylinder3D", "CapsuleShape3D"] {
        let (verts, indices) = solid(kind, &none).unwrap_or_else(|| panic!("{kind}"));
        assert!(!indices.is_empty() && indices.len() % 3 == 0, "{kind}");
        assert!(indices.iter().all(|&i| (i as usize) < verts.len()), "{kind}");
    }
    let (verts, indices) = solid("BoxMesh", &|k| (k == "size").then(|| Value::parse("Vector3(2, 4, 6)").unwrap())).unwrap();
    assert_eq!((verts.len(), indices.len()), (8, 36));
    assert!(verts.contains(&[1.0, 2.0, 3.0]) && verts.contains(&[-1.0, -2.0, -3.0]));
    assert!(solid("ArrayMesh", &none).is_none());
}

#[test]
fn the_perspective_layout_gives_solids_relative_to_their_nodes() {
    let s = Scene::parse(WORLD).unwrap();
    let lay = ctx_layout(&s, Mode::Perspective);
    let crate_ = s.nodes.iter().position(|n| n.name == "Crate").unwrap();
    let part = lay.parts.iter().find(|p| p.node == crate_).unwrap();
    // In the crate's own coordinates: the box around its origin, red.
    assert_eq!(part.color, 0xff0000ff);
    assert!(part.verts.iter().all(|v| v.iter().all(|c| (c.abs() - 1.0).abs() < 1e-4)), "{:?}", part.verts);
    // Its global transform: the holder's turn and place, then up 1.
    let g = global3(&lay, crate_).unwrap();
    let o = g.apply([0.0; 3]);
    assert!((o[0] - 10.0).abs() < 1e-4 && (o[1] - 1.0).abs() < 1e-4 && o[2].abs() < 1e-4, "{o:?}");
    let x = g.apply_vector([1.0, 0.0, 0.0]);
    assert!((x[2] + 1.0).abs() < 1e-4, "turned 90 degrees: {x:?}");
    // The collision shape is drawn as lines, the CSG box solid; a 2D shape under a 3D node isn't.
    let ball = s.nodes.iter().position(|n| n.name == "Ball").unwrap();
    assert!(lay.parts.iter().any(|p| p.node == ball && p.wire));
    let wall = s.nodes.iter().position(|n| n.name == "Wall").unwrap();
    assert!(lay.parts.iter().any(|p| p.node == wall && !p.wire && p.color == 0xb8bec8ff));
    assert_eq!(lay.parts.len(), 3);
    // Moving the crate 2 m along world X: the holder is turned, so that's its local -Z... in the crate's parent's
    // coordinates, which is the holder: x world = -z local.
    let changes = move3d_changes(&s, &lay, crate_, [2.0, 0.0, 0.0], None);
    assert_eq!(changes, vec![("position".to_owned(), Some("Vector3(0, 1, 2)".to_owned()))]);
    let snapped = move3d_changes(&s, &lay, crate_, [0.3, 0.0, 0.0], Some(0.25));
    assert_eq!(snapped, vec![("position".to_owned(), Some("Vector3(0, 1, 0.25)".to_owned()))]);
    // A point dropped at world (10, 0, 5) is (-5, 0, 0) in the holder.
    let holder = s.nodes.iter().position(|n| n.name == "Holder").unwrap();
    assert_eq!(local_point3(&lay, &s, holder, [10.0, 0.0, 5.0]), Some(vec![("position".to_owned(), "Vector3(-5, 0, 0)".to_owned())]));
}

#[test]
fn the_camera_projects_and_casts_rays_alike() {
    let cam = Camera { target: [1.0, 0.0, -2.0], yaw: 0.4, pitch: 0.7, dist: 12.0, fov: 1.0 };
    let (w, h) = (640.0, 400.0);
    // The target is in the middle.
    let (x, y, z) = cam.project(cam.target, w, h).unwrap();
    assert!((x - 320.0).abs() < 1e-3 && (y - 200.0).abs() < 1e-3 && (z - 12.0).abs() < 1e-3);
    for (px, py) in [(100.0, 300.0), (500.0, 350.0), (320.0, 220.0)] {
        let g = cam.ground(px, py, w, h, 0.0).unwrap();
        assert!(g[1].abs() < 1e-4);
        let (qx, qy, _) = cam.project(g, w, h).unwrap();
        assert!((qx - px).abs() < 0.05 && (qy - py).abs() < 0.05, "{px},{py} -> {qx},{qy}");
    }
    // Behind the camera: not on the picture.
    assert!(cam.project(cam.eye(), w, h).is_none());
}

#[test]
fn renders_what_is_in_front_with_ids_for_picking() {
    let (verts, indices) = solid("BoxMesh", &|_| None).unwrap();
    let near = M34 { m: M34::IDENTITY.m, o: [0.0, 0.0, 0.0] };
    let far = M34 { m: M34::IDENTITY.m, o: [0.0, 0.0, -6.0] };
    let items = [
        Item { verts: &verts, indices: &indices, xf: far, color: 0x0000ffff, id: 2, wire: false },
        Item { verts: &verts, indices: &indices, xf: near, color: 0xff0000ff, id: 1, wire: false },
    ];
    let style = Style { sky_top: 0x203040ff, sky_bottom: 0x405060ff, grid: 0xffffff30, axis_x: 0xff0000ff, axis_z: 0x0000ffff, selection: 0xffcc00ff };
    // Looking from +Z at the near box (1 m, 12 px across here), the far one hidden behind it.
    let cam = Camera { target: [0.0, 0.0, 0.0], yaw: 0.0, pitch: 0.0, dist: 5.0, fov: 1.0 };
    let img = render(&items, &cam, 200, 120, &style, 0);
    assert_eq!(img.id_at(100, 60), 1);
    assert_eq!(img.id_at(2, 2), 0);
    let px = |x: usize, y: usize| &img.bgra[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
    assert!(px(100, 55)[2] > 100 && px(100, 55)[0] < 30, "red, shaded: {:?}", px(100, 55));
    assert_eq!(px(100, 2)[3], 255);
    // Selected: tinted and outlined.
    let img = render(&items, &cam, 200, 120, &style, 1);
    let edge = (0..200).find(|&x| img.id_at(x, 60) == 1).unwrap();
    assert_eq!(&img.bgra[(60 * 200 + edge) * 4..(60 * 200 + edge) * 4 + 3], &[0x00, 0xcc, 0xff]);
    // The camera inside the near box: its faces behind the camera are clipped, the far box shows.
    let inside = Camera { target: [0.0, 0.0, -1.0], yaw: 0.0, pitch: 0.0, dist: 1.0, fov: 1.0 };
    let img = render(&items[..1], &inside, 200, 120, &style, 0);
    assert_eq!(img.id_at(100, 60), 2);
}

#[test]
fn reads_a_bake() {
    let mut b = b"BFGB".to_vec();
    let u = |v: u32, b: &mut Vec<u8>| b.extend(v.to_le_bytes());
    u(1, &mut b);
    u(1, &mut b);
    u(10, &mut b);
    b.extend(b"Trees/Tree");
    u(0x11223344, &mut b);
    u(3, &mut b);
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        b.extend(f.to_le_bytes());
    }
    u(3, &mut b);
    for i in [0u32, 1, 2] {
        b.extend(i.to_le_bytes());
    }
    let parts = read_bake(&b).unwrap();
    assert_eq!(parts, vec![Baked { path: "Trees/Tree".into(), color: 0x11223344, verts: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], indices: vec![0, 1, 2] }]);
    assert!(read_bake(&b[..b.len() - 2]).is_err());
    assert!(read_bake(b"nope").is_err());
}
