# Run with a stock Godot 4.7 editor: godot --headless -s dump_classdb.gd -- api.txt classdb.txt
# Writes the public class metadata used by the recompiler and the runtime.
extends SceneTree

const RUNTIME_CLASSES := "Node Node3D Node2D CanvasItem Control ColorRect Panel PanelContainer TextureRect Label RichTextLabel Button BaseButton TextureButton CheckButton CheckBox OptionButton HSlider VSlider Slider Range LineEdit TextEdit ItemList ScrollContainer HScrollBar VScrollBar ScrollBar NinePatchRect VBoxContainer HBoxContainer BoxContainer MarginContainer GridContainer CenterContainer AspectRatioContainer Container TabContainer TabBar ProgressBar ReferenceRect HSeparator VSeparator SubViewportContainer SubViewport Viewport Window CanvasLayer VideoStreamPlayer AudioStreamPlayer AudioStreamPlayer2D AudioStreamPlayer3D Sprite2D AnimatedSprite2D Polygon2D Line2D Camera2D TileMapLayer Area2D CollisionShape2D CollisionPolygon2D CollisionObject2D PhysicsBody2D CharacterBody2D StaticBody2D AnimatableBody2D Marker2D BackBufferCopy AnimationMixer AnimationPlayer AnimationTree VisualInstance3D GeometryInstance3D MeshInstance3D MultiMeshInstance3D Sprite3D SpriteBase3D AnimatedSprite3D Label3D Light3D OmniLight3D SpotLight3D DirectionalLight3D Camera3D WorldEnvironment CollisionObject3D CollisionShape3D PhysicsBody3D StaticBody3D AnimatableBody3D CharacterBody3D Area3D RayCast3D Marker3D NavigationRegion3D NavigationAgent3D CSGShape3D CSGPrimitive3D CSGBox3D CSGCylinder3D CSGSphere3D CSGCombiner3D Skeleton3D Timer Resource Material BaseMaterial3D StandardMaterial3D ShaderMaterial CanvasItemMaterial Shader Texture Texture2D CompressedTexture2D AtlasTexture ImageTexture GradientTexture2D ViewportTexture CanvasTexture Gradient Curve Image StyleBox StyleBoxFlat StyleBoxEmpty StyleBoxTexture StyleBoxLine Theme Font FontFile FontVariation SystemFont LabelSettings TileSet TileSetSource TileSetAtlasSource TileData Shape2D RectangleShape2D CircleShape2D ConvexPolygonShape2D SpriteFrames AnimationLibrary Animation AnimationRootNode AnimationNode AnimationNodeStateMachine AnimationNodeAnimation AnimationNodeStateMachineTransition AnimationNodeStateMachinePlayback AudioStream AudioStreamWAV AudioStreamMP3 AudioStreamOggVorbis AudioStreamGenerator AudioStreamGeneratorPlayback AudioStreamPlayback AudioBusLayout VideoStream VideoStreamTheora Mesh PrimitiveMesh BoxMesh QuadMesh PlaneMesh SphereMesh CylinderMesh TorusMesh CapsuleMesh ArrayMesh ImmediateMesh MultiMesh SurfaceTool Shape3D BoxShape3D SphereShape3D CylinderShape3D CapsuleShape3D ConcavePolygonShape3D ConvexPolygonShape3D NavigationMesh Environment Sky ProceduralSkyMaterial CameraAttributes PackedScene SceneState Script GDScript RefCounted Object Tween Tweener PropertyTweener IntervalTweener CallbackTweener MethodTweener SceneTreeTimer SceneTree MainLoop InputEvent InputEventKey InputEventMouse InputEventMouseButton InputEventMouseMotion InputEventScreenTouch InputEventScreenDrag InputEventJoypadButton InputEventJoypadMotion InputEventAction InputEventWithModifiers InputEventFromWindow World3D World2D PhysicsRayQueryParameters3D PhysicsShapeQueryParameters3D PhysicsPointQueryParameters3D PhysicsTestMotionParameters3D PhysicsTestMotionResult3D PhysicsMaterial KinematicCollision3D KinematicCollision2D PhysicsDirectSpaceState3D FileAccess DirAccess ConfigFile JSON RegEx RegExMatch Expression AStar3D AStar2D Translation RandomNumberGenerator FastNoiseLite TextParagraph TextLine GPUParticles3D CPUParticles3D GPUParticles2D CPUParticles2D OccluderInstance3D Occluder3D"

# Abstract classes report no defaults, so read those from a subclass that can be created.
func concrete(c: String) -> String:
	if ClassDB.can_instantiate(c):
		return c
	for k in ClassDB.get_inheriters_from_class(c):
		if ClassDB.can_instantiate(k):
			return k
	return c

func depth(c: String) -> int:
	return 0 if c == "" else 1 + depth(ClassDB.get_parent_class(c))

# Values that differ per instance or only exist in the editor.
const SKIP := ["scene_file_path", "resource_scene_unique_id", "resource_local_to_scene", "seed", "state", "layout_mode", "anchors_preset", "physics_interpolation_mode", "auto_translate", "propagate_maximum_size", "unique_name_in_owner", "global_scale"]

func text(v: Variant, type: int) -> String:
	if v is Object: v = null
	if typeof(v) == TYPE_NIL and type != TYPE_NIL and type != TYPE_OBJECT:
		v = type_convert(null, type)
	var s := var_to_str(v)
	return "null" if "\n" in s else s

func _init() -> void:
	var args := OS.get_cmdline_user_args()
	var f := FileAccess.open(args[0], FileAccess.WRITE)
	for c in ClassDB.get_class_list():
		var line := "class %s %s" % [c, ClassDB.get_parent_class(c)]
		for k in ClassDB.class_get_integer_constant_list(c, true):
			line += " %s=%d" % [k, ClassDB.class_get_integer_constant(c, k)]
		for e in ClassDB.class_get_enum_list(c, true):
			line += " %s{%s}" % [e, ",".join(ClassDB.class_get_enum_constants(c, e, true))]
		f.store_line(line)
	f = FileAccess.open(args[1], FileAccess.WRITE)
	var wanted := {}
	for c in (RUNTIME_CLASSES + " NavigationLink3D").split(" "):
		while c != "" and ClassDB.class_exists(c):
			wanted[c] = true
			c = ClassDB.get_parent_class(c)
	var known := {}
	var order := wanted.keys()
	order.sort_custom(func(a, b): return depth(a) < depth(b))
	for c in order:
		f.store_line("class %s %s" % [c, ClassDB.get_parent_class(c)])
		var sigs := []
		for s in ClassDB.class_get_signal_list(c, true):
			sigs.append(s.name)
		if sigs:
			f.store_line("s " + " ".join(sigs))
		var methods := []
		for m in ClassDB.class_get_method_list(c, true):
			if not m.name.begins_with("_"):
				methods.append(m.name)
		if methods:
			f.store_line("m " + " ".join(methods))
		# ClassDB reports no defaults for abstract classes and misses values a subclass sets in its constructor,
		# so read a live instance and also write inherited properties whose default changes here.
		var k := concrete(c)
		var o: Object = ClassDB.instantiate(k) if ClassDB.can_instantiate(k) else null
		var parent := ClassDB.get_parent_class(c)
		known[c] = known.get(parent, {}).duplicate()
		var own := {}
		for p in ClassDB.class_get_property_list(c, true):
			own[p.name] = true
		for p in ClassDB.class_get_property_list(c, false):
			if p.usage & (PROPERTY_USAGE_GROUP | PROPERTY_USAGE_CATEGORY | PROPERTY_USAGE_SUBGROUP | PROPERTY_USAGE_ARRAY):
				continue
			var s := text(ClassDB.class_get_property_default_value(k, p.name), p.type)
			if o and not (p.name in SKIP) and p.type != TYPE_RID:
				s = text(o.get(p.name), p.type)
			if own.has(p.name) or (known[c].has(p.name) and known[c][p.name] != s and k == c and not (p.name in SKIP) and p.type != TYPE_RID):
				f.store_line("p %s %d %s" % [p.name, p.type, s])
				known[c][p.name] = s
	# The runtime's own texture type for video playback.
	f.store_line("class VideoTexture Texture2D")
	quit()
