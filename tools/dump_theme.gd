# godot --headless -s dump_theme.gd -- theme.txt
# Writes the engine's default control theme for the types the runtime supports.
extends SceneTree
func _init() -> void:
	var t := ThemeDB.get_default_theme()
	var f := FileAccess.open(OS.get_cmdline_user_args()[0], FileAccess.WRITE)
	for c in "Control Label Button Panel PanelContainer RichTextLabel ProgressBar TabContainer LineEdit ItemList BoxContainer HBoxContainer VBoxContainer GridContainer MarginContainer ScrollContainer TextureButton CheckBox CheckButton HSlider VSlider HSeparator VSeparator".split(" "):
		for n in t.get_color_list(c): f.store_line("%s/colors/%s %s" % [c, n, var_to_str(t.get_color(n, c))])
		for n in t.get_constant_list(c): f.store_line("%s/constants/%s %d" % [c, n, t.get_constant(n, c)])
		for n in t.get_stylebox_list(c):
			var s := t.get_stylebox(n, c)
			var l := "%s/styles/%s @%s" % [c, n, s.get_class()]
			for p in s.get_property_list():
				if p.usage & PROPERTY_USAGE_STORAGE and not (p.name in ["script", "resource_name", "resource_path", "resource_local_to_scene"]):
					var v = s.get(p.name)
					if not v is Object and v != ClassDB.class_get_property_default_value(s.get_class(), p.name): l += "|%s=%s" % [p.name, var_to_str(v)]
			f.store_line(l)
	quit()
