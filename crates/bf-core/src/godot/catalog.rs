//! The Godot node classes the designer knows: where each sits in the class tree, the properties the
//! inspector offers for it, and what a new one starts with. Classes it doesn't know (custom ones, scripts'
//! class_names) are treated by the family of the scene they come from, else as plain nodes.

/// What a property holds, for the inspector's editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Float,
    Int,
    Text,
    Vec2,
    Vec3,
    Color,
    /// An int with named values.
    Enum(&'static [&'static str]),
    /// A resource (texture, mesh, shape, script...): `ExtResource(...)` / `SubResource(...)`.
    Resource,
    /// Anything else, edited as Godot text.
    Other,
}

#[derive(Debug)]
pub struct PropInfo {
    pub name: &'static str,
    pub kind: Kind,
    /// Godot's default, as Godot writes it.
    pub default: &'static str,
}

const fn p(name: &'static str, kind: Kind, default: &'static str) -> PropInfo {
    PropInfo { name, kind, default }
}

/// Where a class draws: in 2D (Node2D), as UI (Control), in 3D (Node3D), or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Node,
    Node2D,
    Control,
    Node3D,
}

#[derive(Debug)]
pub struct ClassInfo {
    pub name: &'static str,
    pub parent: Option<&'static str>,
    /// The group in the Add Node list.
    pub group: &'static str,
    pub props: &'static [PropInfo],
    /// What a new node of this class starts with (as Godot's editor adds it).
    pub new_props: &'static [(&'static str, &'static str)],
}

const fn c(name: &'static str, parent: &'static str, group: &'static str, props: &'static [PropInfo], new_props: &'static [(&'static str, &'static str)]) -> ClassInfo {
    ClassInfo { name, parent: if parent.is_empty() { None } else { Some(parent) }, group, props, new_props }
}

const H_ALIGN: &[&str] = &["Left", "Center", "Right", "Fill"];
const V_ALIGN: &[&str] = &["Top", "Center", "Bottom", "Fill"];
const SIZE_FLAGS: &[&str] = &["Shrink Begin", "Fill", "Expand", "Fill + Expand", "Shrink Center", "", "Expand + Center", "", "Shrink End"];
const PROCESS: &[&str] = &["Inherit", "Pausable", "When Paused", "Always", "Disabled"];
const LAYOUT_MODE: &[&str] = &["Position", "Anchors", "Container", "Uncontrolled"];
const ANCHOR_MODE: &[&str] = &["Fixed Top Left", "Drag Center"];
const LIGHT_BAKE: &[&str] = &["Disabled", "Static", "Dynamic"];
const FREEZE: &[&str] = &["Static", "Kinematic"];

/// The classes, parents before children.
pub static CLASSES: &[ClassInfo] = &[
    c("Node", "", "Other", &[p("process_mode", Kind::Enum(PROCESS), "0"), p("unique_name_in_owner", Kind::Bool, "false")], &[]),
    c("CanvasItem", "Node", "", &[p("visible", Kind::Bool, "true"), p("modulate", Kind::Color, "Color(1, 1, 1, 1)"), p("self_modulate", Kind::Color, "Color(1, 1, 1, 1)"), p("z_index", Kind::Int, "0"), p("y_sort_enabled", Kind::Bool, "false")], &[]),
    // ── 2D ──
    c("Node2D", "CanvasItem", "2D", &[p("position", Kind::Vec2, "Vector2(0, 0)"), p("rotation", Kind::Float, "0.0"), p("scale", Kind::Vec2, "Vector2(1, 1)"), p("skew", Kind::Float, "0.0")], &[]),
    c("Sprite2D", "Node2D", "2D", &[p("texture", Kind::Resource, ""), p("centered", Kind::Bool, "true"), p("offset", Kind::Vec2, "Vector2(0, 0)"), p("flip_h", Kind::Bool, "false"), p("flip_v", Kind::Bool, "false"), p("hframes", Kind::Int, "1"), p("vframes", Kind::Int, "1"), p("frame", Kind::Int, "0"), p("region_enabled", Kind::Bool, "false"), p("region_rect", Kind::Other, "Rect2(0, 0, 0, 0)")], &[]),
    c("AnimatedSprite2D", "Node2D", "2D", &[p("sprite_frames", Kind::Resource, ""), p("animation", Kind::Text, "&\"default\""), p("autoplay", Kind::Text, "\"\""), p("centered", Kind::Bool, "true"), p("offset", Kind::Vec2, "Vector2(0, 0)")], &[]),
    c("Marker2D", "Node2D", "2D", &[p("gizmo_extents", Kind::Float, "10.0")], &[]),
    c("Camera2D", "Node2D", "2D", &[p("enabled", Kind::Bool, "true"), p("anchor_mode", Kind::Enum(ANCHOR_MODE), "1"), p("zoom", Kind::Vec2, "Vector2(1, 1)"), p("offset", Kind::Vec2, "Vector2(0, 0)"), p("position_smoothing_enabled", Kind::Bool, "false")], &[]),
    c("CollisionObject2D", "Node2D", "", &[p("collision_layer", Kind::Int, "1"), p("collision_mask", Kind::Int, "1")], &[]),
    c("Area2D", "CollisionObject2D", "2D Physics", &[p("monitoring", Kind::Bool, "true"), p("monitorable", Kind::Bool, "true")], &[]),
    c("PhysicsBody2D", "CollisionObject2D", "", &[], &[]),
    c("StaticBody2D", "PhysicsBody2D", "2D Physics", &[], &[]),
    c("CharacterBody2D", "PhysicsBody2D", "2D Physics", &[p("motion_mode", Kind::Enum(&["Grounded", "Floating"]), "0"), p("up_direction", Kind::Vec2, "Vector2(0, -1)")], &[]),
    c("RigidBody2D", "PhysicsBody2D", "2D Physics", &[p("mass", Kind::Float, "1.0"), p("gravity_scale", Kind::Float, "1.0"), p("freeze", Kind::Bool, "false"), p("freeze_mode", Kind::Enum(FREEZE), "0")], &[]),
    c("CollisionShape2D", "Node2D", "2D Physics", &[p("shape", Kind::Resource, ""), p("disabled", Kind::Bool, "false"), p("one_way_collision", Kind::Bool, "false")], &[]),
    c("CollisionPolygon2D", "Node2D", "2D Physics", &[p("polygon", Kind::Other, "PackedVector2Array()"), p("disabled", Kind::Bool, "false")], &[]),
    c("RayCast2D", "Node2D", "2D Physics", &[p("enabled", Kind::Bool, "true"), p("target_position", Kind::Vec2, "Vector2(0, 50)")], &[]),
    c("Polygon2D", "Node2D", "2D", &[p("color", Kind::Color, "Color(1, 1, 1, 1)"), p("polygon", Kind::Other, "PackedVector2Array()"), p("texture", Kind::Resource, "")], &[]),
    c("Line2D", "Node2D", "2D", &[p("points", Kind::Other, "PackedVector2Array()"), p("width", Kind::Float, "10.0"), p("default_color", Kind::Color, "Color(1, 1, 1, 1)"), p("closed", Kind::Bool, "false")], &[]),
    c("TileMapLayer", "Node2D", "2D", &[p("tile_set", Kind::Resource, ""), p("enabled", Kind::Bool, "true"), p("collision_enabled", Kind::Bool, "true")], &[]),
    c("PointLight2D", "Node2D", "2D", &[p("color", Kind::Color, "Color(1, 1, 1, 1)"), p("energy", Kind::Float, "1.0"), p("texture", Kind::Resource, ""), p("texture_scale", Kind::Float, "1.0")], &[]),
    c("DirectionalLight2D", "Node2D", "2D", &[p("color", Kind::Color, "Color(1, 1, 1, 1)"), p("energy", Kind::Float, "1.0")], &[]),
    c("Path2D", "Node2D", "2D", &[p("curve", Kind::Resource, "")], &[]),
    c("PathFollow2D", "Node2D", "2D", &[p("progress", Kind::Float, "0.0"), p("loop", Kind::Bool, "true")], &[]),
    c("GPUParticles2D", "Node2D", "2D", &[p("emitting", Kind::Bool, "true"), p("amount", Kind::Int, "8"), p("lifetime", Kind::Float, "1.0"), p("process_material", Kind::Resource, ""), p("texture", Kind::Resource, "")], &[]),
    c("CPUParticles2D", "Node2D", "2D", &[p("emitting", Kind::Bool, "true"), p("amount", Kind::Int, "8"), p("lifetime", Kind::Float, "1.0")], &[]),
    c("AudioStreamPlayer2D", "Node2D", "2D", &[p("stream", Kind::Resource, ""), p("volume_db", Kind::Float, "0.0"), p("autoplay", Kind::Bool, "false")], &[]),
    c("NavigationRegion2D", "Node2D", "2D", &[p("navigation_polygon", Kind::Resource, ""), p("enabled", Kind::Bool, "true")], &[]),
    c("VisibleOnScreenNotifier2D", "Node2D", "2D", &[p("rect", Kind::Other, "Rect2(-10, -10, 20, 20)")], &[]),
    c("Parallax2D", "Node2D", "2D", &[p("scroll_scale", Kind::Vec2, "Vector2(1, 1)"), p("repeat_size", Kind::Vec2, "Vector2(0, 0)")], &[]),
    c("CanvasLayer", "Node", "2D", &[p("layer", Kind::Int, "1"), p("visible", Kind::Bool, "true"), p("offset", Kind::Vec2, "Vector2(0, 0)"), p("follow_viewport_enabled", Kind::Bool, "false")], &[]),
    // ── UI ──
    c("Control", "CanvasItem", "UI", &[
        p("layout_mode", Kind::Enum(LAYOUT_MODE), "0"),
        p("anchor_left", Kind::Float, "0.0"), p("anchor_top", Kind::Float, "0.0"), p("anchor_right", Kind::Float, "0.0"), p("anchor_bottom", Kind::Float, "0.0"),
        p("offset_left", Kind::Float, "0.0"), p("offset_top", Kind::Float, "0.0"), p("offset_right", Kind::Float, "0.0"), p("offset_bottom", Kind::Float, "0.0"),
        p("custom_minimum_size", Kind::Vec2, "Vector2(0, 0)"),
        p("size_flags_horizontal", Kind::Enum(SIZE_FLAGS), "1"), p("size_flags_vertical", Kind::Enum(SIZE_FLAGS), "1"), p("size_flags_stretch_ratio", Kind::Float, "1.0"),
        p("rotation", Kind::Float, "0.0"), p("scale", Kind::Vec2, "Vector2(1, 1)"), p("pivot_offset", Kind::Vec2, "Vector2(0, 0)"),
        p("clip_contents", Kind::Bool, "false"), p("mouse_filter", Kind::Enum(&["Stop", "Pass", "Ignore"]), "0"), p("tooltip_text", Kind::Text, "\"\""), p("theme", Kind::Resource, ""),
    ], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("Label", "Control", "UI", &[p("text", Kind::Text, "\"\""), p("horizontal_alignment", Kind::Enum(H_ALIGN), "0"), p("vertical_alignment", Kind::Enum(V_ALIGN), "0"), p("autowrap_mode", Kind::Enum(&["Off", "Arbitrary", "Word", "Word (Smart)"]), "0"), p("uppercase", Kind::Bool, "false"), p("theme_override_colors/font_color", Kind::Color, ""), p("theme_override_font_sizes/font_size", Kind::Int, "16")], &[("offset_right", "40.0"), ("offset_bottom", "23.0")]),
    c("RichTextLabel", "Control", "UI", &[p("bbcode_enabled", Kind::Bool, "false"), p("text", Kind::Text, "\"\""), p("fit_content", Kind::Bool, "false"), p("scroll_active", Kind::Bool, "true")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("BaseButton", "Control", "", &[p("disabled", Kind::Bool, "false"), p("toggle_mode", Kind::Bool, "false"), p("button_pressed", Kind::Bool, "false")], &[]),
    c("Button", "BaseButton", "UI", &[p("text", Kind::Text, "\"\""), p("icon", Kind::Resource, ""), p("flat", Kind::Bool, "false"), p("alignment", Kind::Enum(&["Left", "Center", "Right"]), "1"), p("theme_override_font_sizes/font_size", Kind::Int, "16")], &[("offset_right", "8.0"), ("offset_bottom", "8.0")]),
    c("CheckBox", "Button", "UI", &[], &[("offset_right", "24.0"), ("offset_bottom", "24.0")]),
    c("CheckButton", "Button", "UI", &[], &[("offset_right", "44.0"), ("offset_bottom", "24.0")]),
    c("OptionButton", "Button", "UI", &[p("selected", Kind::Int, "-1")], &[("offset_right", "32.0"), ("offset_bottom", "20.0")]),
    c("LinkButton", "BaseButton", "UI", &[p("text", Kind::Text, "\"\""), p("uri", Kind::Text, "\"\"")], &[("offset_right", "40.0"), ("offset_bottom", "23.0")]),
    c("TextureButton", "BaseButton", "UI", &[p("texture_normal", Kind::Resource, ""), p("texture_pressed", Kind::Resource, ""), p("texture_hover", Kind::Resource, ""), p("ignore_texture_size", Kind::Bool, "false")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("LineEdit", "Control", "UI", &[p("text", Kind::Text, "\"\""), p("placeholder_text", Kind::Text, "\"\""), p("editable", Kind::Bool, "true"), p("secret", Kind::Bool, "false"), p("max_length", Kind::Int, "0")], &[("offset_right", "67.0"), ("offset_bottom", "31.0")]),
    c("TextEdit", "Control", "UI", &[p("text", Kind::Text, "\"\""), p("placeholder_text", Kind::Text, "\"\""), p("editable", Kind::Bool, "true"), p("wrap_mode", Kind::Enum(&["None", "Boundary"]), "0")], &[("offset_right", "200.0"), ("offset_bottom", "100.0")]),
    c("TextureRect", "Control", "UI", &[p("texture", Kind::Resource, ""), p("expand_mode", Kind::Enum(&["Keep Size", "Ignore Size", "Fit Width", "Fit Width Proportional", "Fit Height", "Fit Height Proportional"]), "0"), p("stretch_mode", Kind::Enum(&["Scale", "Tile", "Keep", "Keep Centered", "Keep Aspect", "Keep Aspect Centered", "Keep Aspect Covered"]), "0"), p("flip_h", Kind::Bool, "false"), p("flip_v", Kind::Bool, "false")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("ColorRect", "Control", "UI", &[p("color", Kind::Color, "Color(1, 1, 1, 1)")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("Panel", "Control", "UI", &[p("theme_override_styles/panel", Kind::Resource, "")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("NinePatchRect", "Control", "UI", &[p("texture", Kind::Resource, ""), p("patch_margin_left", Kind::Int, "0"), p("patch_margin_top", Kind::Int, "0"), p("patch_margin_right", Kind::Int, "0"), p("patch_margin_bottom", Kind::Int, "0")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("Range", "Control", "", &[p("min_value", Kind::Float, "0.0"), p("max_value", Kind::Float, "100.0"), p("step", Kind::Float, "1.0"), p("value", Kind::Float, "0.0")], &[]),
    c("ProgressBar", "Range", "UI", &[p("show_percentage", Kind::Bool, "true"), p("fill_mode", Kind::Enum(&["Begin to End", "End to Begin", "Top to Bottom", "Bottom to Top"]), "0")], &[("offset_right", "4.0"), ("offset_bottom", "27.0")]),
    c("HSlider", "Range", "UI", &[], &[("offset_right", "8.0"), ("offset_bottom", "16.0")]),
    c("VSlider", "Range", "UI", &[], &[("offset_right", "16.0"), ("offset_bottom", "8.0")]),
    c("SpinBox", "Range", "UI", &[p("prefix", Kind::Text, "\"\""), p("suffix", Kind::Text, "\"\"")], &[("offset_right", "86.5"), ("offset_bottom", "31.0")]),
    c("ItemList", "Control", "UI", &[p("select_mode", Kind::Enum(&["Single", "Multi", "Toggle"]), "0"), p("max_columns", Kind::Int, "1")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("Tree", "Control", "UI", &[p("columns", Kind::Int, "1"), p("hide_root", Kind::Bool, "false")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("HSeparator", "Control", "UI", &[], &[("offset_right", "40.0"), ("offset_bottom", "4.0")]),
    c("VSeparator", "Control", "UI", &[], &[("offset_right", "4.0"), ("offset_bottom", "40.0")]),
    c("Container", "Control", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("BoxContainer", "Container", "Containers", &[p("alignment", Kind::Enum(&["Begin", "Center", "End"]), "0"), p("vertical", Kind::Bool, "false"), p("theme_override_constants/separation", Kind::Int, "4")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("VBoxContainer", "BoxContainer", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("HBoxContainer", "BoxContainer", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("GridContainer", "Container", "Containers", &[p("columns", Kind::Int, "1"), p("theme_override_constants/h_separation", Kind::Int, "4"), p("theme_override_constants/v_separation", Kind::Int, "4")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("MarginContainer", "Container", "Containers", &[p("theme_override_constants/margin_left", Kind::Int, "0"), p("theme_override_constants/margin_top", Kind::Int, "0"), p("theme_override_constants/margin_right", Kind::Int, "0"), p("theme_override_constants/margin_bottom", Kind::Int, "0")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("CenterContainer", "Container", "Containers", &[p("use_top_left", Kind::Bool, "false")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("PanelContainer", "Container", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("ScrollContainer", "Container", "Containers", &[p("horizontal_scroll_mode", Kind::Enum(&["Disabled", "Auto", "Always", "Never"]), "1"), p("vertical_scroll_mode", Kind::Enum(&["Disabled", "Auto", "Always", "Never"]), "1")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("TabContainer", "Container", "Containers", &[p("current_tab", Kind::Int, "-1"), p("tabs_visible", Kind::Bool, "true")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("HSplitContainer", "Container", "Containers", &[p("split_offset", Kind::Int, "0")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("VSplitContainer", "Container", "Containers", &[p("split_offset", Kind::Int, "0")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("HFlowContainer", "Container", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("VFlowContainer", "Container", "Containers", &[], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("AspectRatioContainer", "Container", "Containers", &[p("ratio", Kind::Float, "1.0")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    c("SubViewportContainer", "Container", "Containers", &[p("stretch", Kind::Bool, "false")], &[("offset_right", "40.0"), ("offset_bottom", "40.0")]),
    // ── 3D ──
    c("Node3D", "Node", "3D", &[p("position", Kind::Vec3, "Vector3(0, 0, 0)"), p("rotation", Kind::Vec3, "Vector3(0, 0, 0)"), p("scale", Kind::Vec3, "Vector3(1, 1, 1)"), p("visible", Kind::Bool, "true"), p("transform", Kind::Other, "Transform3D(1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0)")], &[]),
    c("VisualInstance3D", "Node3D", "", &[p("layers", Kind::Int, "1")], &[]),
    c("GeometryInstance3D", "VisualInstance3D", "", &[p("material_override", Kind::Resource, ""), p("cast_shadow", Kind::Enum(&["Off", "On", "Double-Sided", "Shadows Only"]), "1")], &[]),
    c("MeshInstance3D", "GeometryInstance3D", "3D", &[p("mesh", Kind::Resource, ""), p("skeleton", Kind::Other, "NodePath(\"\")")], &[]),
    c("Sprite3D", "GeometryInstance3D", "3D", &[p("texture", Kind::Resource, ""), p("pixel_size", Kind::Float, "0.01"), p("billboard", Kind::Enum(&["Disabled", "Enabled", "Y-Billboard"]), "0"), p("centered", Kind::Bool, "true")], &[]),
    c("Label3D", "GeometryInstance3D", "3D", &[p("text", Kind::Text, "\"\""), p("pixel_size", Kind::Float, "0.005"), p("font_size", Kind::Int, "32"), p("billboard", Kind::Enum(&["Disabled", "Enabled", "Y-Billboard"]), "0")], &[]),
    c("CSGShape3D", "GeometryInstance3D", "", &[p("operation", Kind::Enum(&["Union", "Intersection", "Subtraction"]), "0"), p("use_collision", Kind::Bool, "false"), p("material", Kind::Resource, "")], &[]),
    c("CSGBox3D", "CSGShape3D", "3D", &[p("size", Kind::Vec3, "Vector3(1, 1, 1)")], &[]),
    c("CSGSphere3D", "CSGShape3D", "3D", &[p("radius", Kind::Float, "0.5")], &[]),
    c("CSGCylinder3D", "CSGShape3D", "3D", &[p("radius", Kind::Float, "0.5"), p("height", Kind::Float, "2.0")], &[]),
    c("CSGCombiner3D", "CSGShape3D", "3D", &[], &[]),
    c("GridMap", "Node3D", "3D", &[p("mesh_library", Kind::Resource, ""), p("cell_size", Kind::Vec3, "Vector3(2, 2, 2)")], &[]),
    c("Marker3D", "Node3D", "3D", &[p("gizmo_extents", Kind::Float, "0.25")], &[]),
    c("Camera3D", "Node3D", "3D", &[p("current", Kind::Bool, "false"), p("projection", Kind::Enum(&["Perspective", "Orthogonal", "Frustum"]), "0"), p("fov", Kind::Float, "75.0"), p("size", Kind::Float, "1.0"), p("near", Kind::Float, "0.05"), p("far", Kind::Float, "4000.0")], &[]),
    c("Light3D", "VisualInstance3D", "", &[p("light_color", Kind::Color, "Color(1, 1, 1, 1)"), p("light_energy", Kind::Float, "1.0"), p("shadow_enabled", Kind::Bool, "false"), p("light_bake_mode", Kind::Enum(LIGHT_BAKE), "2")], &[]),
    c("DirectionalLight3D", "Light3D", "3D", &[], &[]),
    c("OmniLight3D", "Light3D", "3D", &[p("omni_range", Kind::Float, "5.0"), p("omni_attenuation", Kind::Float, "1.0")], &[]),
    c("SpotLight3D", "Light3D", "3D", &[p("spot_range", Kind::Float, "5.0"), p("spot_angle", Kind::Float, "45.0")], &[]),
    c("WorldEnvironment", "Node", "3D", &[p("environment", Kind::Resource, ""), p("camera_attributes", Kind::Resource, "")], &[]),
    c("CollisionObject3D", "Node3D", "", &[p("collision_layer", Kind::Int, "1"), p("collision_mask", Kind::Int, "1")], &[]),
    c("Area3D", "CollisionObject3D", "3D Physics", &[p("monitoring", Kind::Bool, "true"), p("monitorable", Kind::Bool, "true")], &[]),
    c("PhysicsBody3D", "CollisionObject3D", "", &[], &[]),
    c("StaticBody3D", "PhysicsBody3D", "3D Physics", &[], &[]),
    c("CharacterBody3D", "PhysicsBody3D", "3D Physics", &[p("motion_mode", Kind::Enum(&["Grounded", "Floating"]), "0"), p("up_direction", Kind::Vec3, "Vector3(0, 1, 0)")], &[]),
    c("RigidBody3D", "PhysicsBody3D", "3D Physics", &[p("mass", Kind::Float, "1.0"), p("gravity_scale", Kind::Float, "1.0"), p("freeze", Kind::Bool, "false"), p("freeze_mode", Kind::Enum(FREEZE), "0")], &[]),
    c("CollisionShape3D", "Node3D", "3D Physics", &[p("shape", Kind::Resource, ""), p("disabled", Kind::Bool, "false")], &[]),
    c("RayCast3D", "Node3D", "3D Physics", &[p("enabled", Kind::Bool, "true"), p("target_position", Kind::Vec3, "Vector3(0, -1, 0)")], &[]),
    c("GPUParticles3D", "GeometryInstance3D", "3D", &[p("emitting", Kind::Bool, "true"), p("amount", Kind::Int, "8"), p("lifetime", Kind::Float, "1.0"), p("process_material", Kind::Resource, "")], &[]),
    c("AudioStreamPlayer3D", "Node3D", "3D", &[p("stream", Kind::Resource, ""), p("volume_db", Kind::Float, "0.0"), p("autoplay", Kind::Bool, "false")], &[]),
    c("NavigationRegion3D", "Node3D", "3D", &[p("navigation_mesh", Kind::Resource, ""), p("enabled", Kind::Bool, "true")], &[]),
    c("Path3D", "Node3D", "3D", &[p("curve", Kind::Resource, "")], &[]),
    c("PathFollow3D", "Node3D", "3D", &[p("progress", Kind::Float, "0.0"), p("loop", Kind::Bool, "true")], &[]),
    // ── other nodes ──
    c("Timer", "Node", "Other", &[p("wait_time", Kind::Float, "1.0"), p("one_shot", Kind::Bool, "false"), p("autostart", Kind::Bool, "false")], &[]),
    c("AudioStreamPlayer", "Node", "Other", &[p("stream", Kind::Resource, ""), p("volume_db", Kind::Float, "0.0"), p("autoplay", Kind::Bool, "false"), p("bus", Kind::Text, "&\"Master\"")], &[]),
    c("AnimationPlayer", "Node", "Other", &[p("autoplay", Kind::Text, "\"\""), p("libraries", Kind::Other, "{}")], &[]),
    c("AnimationTree", "Node", "Other", &[p("tree_root", Kind::Resource, ""), p("anim_player", Kind::Other, "NodePath(\"\")"), p("active", Kind::Bool, "true")], &[]),
    c("HTTPRequest", "Node", "Other", &[p("timeout", Kind::Float, "0.0")], &[]),
    c("SubViewport", "Node", "Other", &[p("size", Kind::Other, "Vector2i(512, 512)"), p("transparent_bg", Kind::Bool, "false")], &[]),
    c("MultiplayerSpawner", "Node", "Other", &[p("spawn_path", Kind::Other, "NodePath(\"\")")], &[]),
    c("MultiplayerSynchronizer", "Node", "Other", &[p("root_path", Kind::Other, "NodePath(\"..\")")], &[]),
];

pub fn class(name: &str) -> Option<&'static ClassInfo> {
    CLASSES.iter().find(|c| c.name == name)
}

/// The class and its ancestors, nearest first (a class the designer doesn't know is a plain Node).
pub fn lineage(name: &str) -> Vec<&'static ClassInfo> {
    let mut out = Vec::new();
    let mut at = class(name).or_else(|| class("Node"));
    while let Some(c) = at {
        out.push(c);
        at = c.parent.and_then(class);
    }
    out
}

pub fn inherits(name: &str, ancestor: &str) -> bool {
    lineage(name).iter().any(|c| c.name == ancestor)
}

pub fn family(name: &str) -> Family {
    for c in lineage(name) {
        match c.name {
            "Node2D" => return Family::Node2D,
            "Control" => return Family::Control,
            "Node3D" => return Family::Node3D,
            _ => {}
        }
    }
    Family::Node
}

pub fn is_container(name: &str) -> bool {
    inherits(name, "Container")
}

/// The properties the inspector shows for a class, grouped by the class that has them (nearest first).
pub fn properties(name: &str) -> Vec<(&'static str, &'static [PropInfo])> {
    lineage(name).into_iter().filter(|c| !c.props.is_empty()).map(|c| (c.name, c.props)).collect()
}

pub fn prop_info(class_name: &str, key: &str) -> Option<&'static PropInfo> {
    lineage(class_name).into_iter().flat_map(|c| c.props.iter()).find(|p| p.name == key)
}

/// The classes for the Add Node list, by group.
pub fn addable() -> Vec<(&'static str, Vec<&'static ClassInfo>)> {
    let order = ["2D", "2D Physics", "UI", "Containers", "3D", "3D Physics", "Other"];
    order.iter().map(|g| (*g, CLASSES.iter().filter(|c| c.group == *g).collect::<Vec<_>>())).filter(|(_, v)| !v.is_empty()).collect()
}
