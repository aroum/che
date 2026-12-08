use mlua::Table;

#[test]
fn test_yazi_plugin_init_loads_all_builtin_components() {
	let root = std::env::temp_dir().join(format!("che-components-test-{}", std::process::id()));
	let config_dir = root.join("config");
	let _ = std::fs::create_dir_all(&config_dir);

	unsafe {
		std::env::set_var("CHE_CONFIG_HOME", &config_dir);
	}

	yazi_boot::init_default();
	yazi_shared::init();
	yazi_fs::init();
	yazi_config::init().expect("yazi_config::init");
	yazi_config::init_flavor(false).expect("yazi_config::init_flavor");
	yazi_vfs::init();
	yazi_dds::init();
	yazi_plugin::init().expect("yazi_plugin::init failed");

	let globals = yazi_plugin::LUA.globals();
	for component in [
		"Current", "Entity", "Header", "Linemode", "Marker", "Modal", "Parent", "Preview", "Progress",
		"Rail", "DualPane", "Root", "Status", "Tab", "Tabs", "Tasks",
	] {
		let tbl: Table = globals
			.raw_get(component)
			.unwrap_or_else(|e| panic!("Missing global component `{component}`: {e}"));
		assert!(tbl.contains_key("new").unwrap_or(false) || tbl.contains_key("_id").unwrap_or(false));
	}

	let _ = std::fs::remove_dir_all(&root);
}
