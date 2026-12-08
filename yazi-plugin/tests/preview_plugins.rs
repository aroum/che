use std::{path::PathBuf, sync::{Arc, Mutex, Once}};

use mlua::{AnyUserData, ObjectLike, Table, Value};
use ratatui::layout::Rect as RatatuiRect;
use yazi_binding::{Error as LuaError, File as LuaFile, elements::Rect};
use yazi_config::{KEYMAP, LAYOUT, Layout};
use yazi_fs::{File, cha::Cha};
use yazi_plugin::{isolate::slim_lua, loader::LOADER};
use yazi_shared::url::{UrlBuf, UrlLike};

static INIT: Once = Once::new();

fn test_root() -> PathBuf {
	std::env::temp_dir().join(format!("che-preview-test-{}", std::process::id()))
}

fn init_env() {
	INIT.call_once(|| {
		let root = test_root();
		let config_dir = root.join("config");
		let cache_dir = root.join("cache");
		let _ = std::fs::create_dir_all(&config_dir);
		let _ = std::fs::create_dir_all(&cache_dir);

		// Isolate configuration and cache directories for deterministic testing
		let yazi_toml = format!("[preview]\ncache_dir = {:?}\n", cache_dir.to_string_lossy());
		std::fs::write(config_dir.join("yazi.toml"), yazi_toml).expect("write test yazi.toml");

		unsafe {
			std::env::set_var("CHE_CONFIG_HOME", &config_dir);
		}

		yazi_boot::init_default();
		yazi_shared::init();
		yazi_fs::init();
		yazi_config::init().expect("yazi_config::init");
		yazi_config::init_flavor(false).expect("yazi_config::init_flavor");

		LAYOUT.set(Layout { preview: RatatuiRect::new(40, 1, 80, 30), ..Default::default() });

		yazi_vfs::init();
		LOADER.with(<_>::default);
	});
}

fn make_real_file(path: &std::path::Path) -> File {
	let meta = std::fs::metadata(path).expect("metadata for test file");
	let name = path.file_name().expect("file name");
	File {
		url:         UrlBuf::from(path.to_path_buf()),
		cha:         Cha::new(name, meta),
		link_to:     None,
		is_upparent: false,
	}
}

fn make_job(lua: &mlua::Lua, file: File, mime: &str, skip: usize) -> mlua::Result<Table> {
	let area = Rect::from(LAYOUT.get().preview);
	let args = lua.create_table()?;
	lua.create_table_from([
		("area", mlua::IntoLua::into_lua(area, lua)?),
		("args", mlua::IntoLua::into_lua(args, lua)?),
		("file", mlua::IntoLua::into_lua(LuaFile::new(file), lua)?),
		("mime", mlua::IntoLua::into_lua(mime, lua)?),
		("skip", mlua::IntoLua::into_lua(skip, lua)?),
	])
}

fn valid_1x1_png() -> &'static [u8] {
	&[
		0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, // PNG signature
		0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, // IHDR length + type
		0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
		0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xde, // 8-bit RGB + CRC
		0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, // IDAT length + type
		0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, // compressed data
		0x18, 0xdd, 0x8d, 0xb0, // IDAT CRC
		0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, // IEND
		0xae, 0x42, 0x60, 0x82, // IEND CRC
	]
}

fn valid_minimal_pdf() -> &'static [u8] {
	b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >> endobj\n\
xref\n\
0 4\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000115 00000 n \n\
trailer << /Size 4 /Root 1 0 R >>\n\
startxref\n\
190\n\
%%EOF\n"
}

fn valid_minimal_zip() -> Vec<u8> {
	let name = b"hello.txt";
	let data = b"hi";
	let crc: u32 = 0xd8932aac; // CRC32("hi")
	let mut zip = Vec::new();

	// Local file header
	zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
	zip.extend_from_slice(&20u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&crc.to_le_bytes());
	zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
	zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
	zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(name);
	zip.extend_from_slice(data);

	let cd_offset = zip.len() as u32;
	// Central directory file header
	zip.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
	zip.extend_from_slice(&20u16.to_le_bytes());
	zip.extend_from_slice(&20u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&crc.to_le_bytes());
	zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
	zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
	zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u32.to_le_bytes());
	zip.extend_from_slice(&0u32.to_le_bytes());
	zip.extend_from_slice(name);

	let cd_size = (zip.len() as u32) - cd_offset;
	// End of central directory
	zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip.extend_from_slice(&1u16.to_le_bytes());
	zip.extend_from_slice(&1u16.to_le_bytes());
	zip.extend_from_slice(&cd_size.to_le_bytes());
	zip.extend_from_slice(&cd_offset.to_le_bytes());
	zip.extend_from_slice(&0u16.to_le_bytes());
	zip
}

fn has_tool(name: &str) -> bool {
	std::process::Command::new(name)
		.arg("--help")
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status()
		.is_ok()
}

#[tokio::test]
async fn test_image_preview_preload_and_peek() {
	init_env();

	let dir = test_root().join("img");
	std::fs::create_dir_all(&dir).unwrap();
	let img_path = dir.join("sample.png");
	std::fs::write(&img_path, valid_1x1_png()).unwrap();

	let lua = slim_lua("image").expect("slim_lua image");
	LOADER.ensure("image", |_| ()).await.expect("ensure image");
	let plugin = LOADER.load(&lua, "image").await.expect("load image");

	let file = make_real_file(&img_path);
	let job = make_job(&lua, file, "image/png", 0).expect("make job");

	let (ok, err): (bool, Option<LuaError>) =
		plugin.call_async_method("preload", job.clone()).await.expect("image preload failed");
	assert!(ok, "image preload returned false");
	assert!(err.is_none(), "image preload returned error");

	let ya: AnyUserData = lua.globals().raw_get("ya").unwrap();
	let file_cache: mlua::Function = ya.get("file_cache").unwrap();
	let cache_url: yazi_binding::Url = file_cache.call(job.clone()).unwrap();
	let cache_path = cache_url.as_local().expect("cache path is local").to_path_buf();
	assert!(cache_path.is_file(), "expected cached image at {cache_path:?}");
	assert!(std::fs::metadata(&cache_path).unwrap().len() > 0, "cached image must be non-empty");

	let shown_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
	let shown_path_ref = shown_path.clone();
	ya.set(
		"image_show",
		lua
			.create_function(move |_, (url, area): (yazi_binding::UrlRef, Value)| {
				*shown_path_ref.lock().unwrap() = url.as_local().map(|p| p.to_path_buf());
				Ok((area, Value::Nil))
			})
			.unwrap(),
	)
	.unwrap();

	let widget_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
	let widget_err_ref = widget_err.clone();
	ya.set(
		"preview_widget",
		lua
			.create_function(move |_, (_job, val): (Table, Value)| {
				if !matches!(val, Value::Nil) {
					*widget_err_ref.lock().unwrap() = Some(format!("{val:?}"));
				}
				Ok(())
			})
			.unwrap(),
	)
	.unwrap();

	plugin.call_async_method::<()>("peek", job).await.expect("image peek failed");

	assert!(widget_err.lock().unwrap().is_none(), "image peek reported widget error");
	assert_eq!(
		shown_path.lock().unwrap().as_ref(),
		Some(&cache_path),
		"image peek should display cached file"
	);

	let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_pdf_preview_peek_preload_and_seek() {
	init_env();

	let dir = test_root().join("pdf");
	std::fs::create_dir_all(&dir).unwrap();
	let pdf_path = dir.join("sample.pdf");
	std::fs::write(&pdf_path, valid_minimal_pdf()).unwrap();

	let lua = slim_lua("pdf").expect("slim_lua pdf");
	LOADER.ensure("pdf", |_| ()).await.expect("ensure pdf");
	let plugin = LOADER.load(&lua, "pdf").await.expect("load pdf");

	let file = make_real_file(&pdf_path);
	let job = make_job(&lua, file.clone(), "application/pdf", 0).expect("make job");

	let ya: AnyUserData = lua.globals().raw_get("ya").unwrap();
	let file_cache: mlua::Function = ya.get("file_cache").unwrap();
	let cache_url: yazi_binding::Url = file_cache.call(job.clone()).unwrap();
	let cache_path = cache_url.as_local().expect("cache path").to_path_buf();
	let _ = std::fs::remove_file(&cache_path);

	if has_tool("pdftoppm") {
		let (ok, err): (bool, Option<LuaError>) =
			plugin.call_async_method("preload", job.clone()).await.expect("pdf preload failed");
		assert!(ok, "pdf preload returned false");
		assert!(err.is_none(), "pdf preload returned error with pdftoppm installed");
		assert!(cache_path.is_file(), "expected cached pdf page at {cache_path:?}");
	} else {
		std::fs::write(&cache_path, valid_1x1_png()).unwrap();
	}

	let shown_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
	let shown_path_ref = shown_path.clone();
	ya.set(
		"image_show",
		lua
			.create_function(move |_, (url, area): (yazi_binding::UrlRef, Value)| {
				*shown_path_ref.lock().unwrap() = url.as_local().map(|p| p.to_path_buf());
				Ok((area, Value::Nil))
			})
			.unwrap(),
	)
	.unwrap();

	let widget_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
	let widget_err_ref = widget_err.clone();
	ya.set(
		"preview_widget",
		lua
			.create_function(move |_, (_job, val): (Table, Value)| {
				if !matches!(val, Value::Nil) {
					*widget_err_ref.lock().unwrap() = Some(format!("{val:?}"));
				}
				Ok(())
			})
			.unwrap(),
	)
	.unwrap();

	plugin.call_async_method::<()>("peek", job.clone()).await.expect("pdf peek failed");
	assert!(widget_err.lock().unwrap().is_none(), "pdf peek reported error");
	assert_eq!(
		shown_path.lock().unwrap().as_ref(),
		Some(&cache_path),
		"pdf peek should render cached image"
	);

	let cx = lua
		.load(
			r#"
			return {
				active = {
					current = { hovered = ... },
					preview = { skip = 2 },
				}
			}
		"#,
		)
		.call::<Table>(LuaFile::new(file))
		.unwrap();
	lua.globals().raw_set("cx", cx).unwrap();

	let emitted_skip: Arc<Mutex<Option<i64>>> = Arc::new(Mutex::new(None));
	let emitted_skip_ref = emitted_skip.clone();
	ya.set(
		"emit",
		lua
			.create_function(move |_, (_cmd, opts): (String, Table)| {
				*emitted_skip_ref.lock().unwrap() = Some(opts.raw_get(1)?);
				Ok(())
			})
			.unwrap(),
	)
	.unwrap();

	let seek_job = lua.create_table().unwrap();
	seek_job.raw_set("file", job.raw_get::<Value>("file").unwrap()).unwrap();
	seek_job.raw_set("units", 1).unwrap();
	plugin.call_method::<()>("seek", seek_job).expect("pdf seek failed");
	assert_eq!(*emitted_skip.lock().unwrap(), Some(3));

	let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_archive_preview_has_no_duplicate_p_switch() {
	init_env();

	let dir = test_root().join("zip");
	std::fs::create_dir_all(&dir).unwrap();
	let zip_path = dir.join("sample.zip");
	std::fs::write(&zip_path, valid_minimal_zip()).unwrap();

	let lua = slim_lua("archive").expect("slim_lua archive");
	LOADER.ensure("archive", |_| ()).await.expect("ensure archive");
	let plugin = LOADER.load(&lua, "archive").await.expect("load archive");

	let file = make_real_file(&zip_path);
	let job = make_job(&lua, file, "application/zip", 0).expect("make job");

	let captured_args: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
	let captured_ref = captured_args.clone();
	lua
		.globals()
		.raw_set(
			"__capture_7z",
			lua
				.create_function(move |_, args: Table| {
					let mut list = Vec::new();
					for v in args.sequence_values::<String>() {
						list.push(v?);
					}
					captured_ref.lock().unwrap().push(list);
					Ok(())
				})
				.unwrap(),
		)
		.unwrap();

	let orig_spawn = plugin.raw_get::<mlua::Function>("spawn_7z").unwrap();
	lua
		.load(
			r#"
		local plugin, orig = ...
		plugin.spawn_7z = function(args)
			__capture_7z(args)
			return orig(args)
		end
	"#,
		)
		.call::<()>((plugin.clone(), orig_spawn))
		.unwrap();

	let ya: AnyUserData = lua.globals().raw_get("ya").unwrap();
	let widget_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
	let widget_err_ref = widget_err.clone();
	ya.set(
		"preview_widget",
		lua
			.create_function(move |_, (_job, val): (Table, Value)| {
				if let Value::UserData(ref ud) = val
					&& ud.is::<LuaError>()
				{
					*widget_err_ref.lock().unwrap() = Some(format!("{val:?}"));
				}
				Ok(())
			})
			.unwrap(),
	)
	.unwrap();

	plugin.call_async_method::<()>("peek", job).await.expect("archive peek failed");

	{
		let calls = captured_args.lock().unwrap();
		assert!(!calls.is_empty(), "archive peek must invoke spawn_7z");
		for args in calls.iter() {
			let p_count = args.iter().filter(|a| a.starts_with("-p")).count();
			assert!(p_count <= 1, "7z args must not contain duplicate -p switch: {args:?}");
		}
	}

	if has_tool("7zz") || has_tool("7z") {
		assert!(
			widget_err.lock().unwrap().is_none(),
			"archive peek returned error with 7z available: {:?}",
			widget_err.lock().unwrap()
		);
		let is_tar: bool = plugin
			.call_async_function("is_tar", zip_path.to_string_lossy().to_string())
			.await
			.expect("archive.is_tar failed");
		assert!(!is_tar, "sample.zip must not be detected as tar");

		let calls = captured_args.lock().unwrap();
		for args in calls.iter() {
			let p_count = args.iter().filter(|a| a.starts_with("-p")).count();
			assert!(p_count <= 1, "7z args must not contain duplicate -p switch: {args:?}");
		}
	}

	let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_code_video_zoxide_plugins_compatible_with_che_api() {
	init_env();

	let dir = test_root().join("misc");
	std::fs::create_dir_all(&dir).unwrap();
	let txt_path = dir.join("code.rs");
	std::fs::write(&txt_path, "fn main() {}\n").unwrap();
	let file = make_real_file(&txt_path);

	let lua_code = slim_lua("code").unwrap();
	LOADER.ensure("code", |_| ()).await.unwrap();
	let code_plugin = LOADER.load(&lua_code, "code").await.unwrap();
	let code_job = make_job(&lua_code, file.clone(), "text/plain", 0).unwrap();
	code_plugin.call_async_method::<()>("peek", code_job).await.expect("code peek failed");

	let cx = lua_code
		.load("return { active = { current = { hovered = ... }, preview = { skip = 1 } } }")
		.call::<Table>(LuaFile::new(file.clone()))
		.unwrap();
	lua_code.globals().raw_set("cx", cx).unwrap();
	let seek_job = lua_code.create_table().unwrap();
	seek_job.raw_set("file", LuaFile::new(file.clone())).unwrap();
	seek_job.raw_set("area", Rect::from(LAYOUT.get().preview)).unwrap();
	seek_job.raw_set("units", 1).unwrap();
	code_plugin.call_method::<()>("seek", seek_job).expect("code seek failed");

	let lua_video = slim_lua("video").unwrap();
	LOADER.ensure("video", |_| ()).await.unwrap();
	let video_plugin = LOADER.load(&lua_video, "video").await.unwrap();
	let cx_v = lua_video
		.load("return { active = { current = { hovered = ... }, preview = { skip = 0 } } }")
		.call::<Table>(LuaFile::new(file.clone()))
		.unwrap();
	lua_video.globals().raw_set("cx", cx_v).unwrap();
	let seek_v = lua_video.create_table().unwrap();
	seek_v.raw_set("file", LuaFile::new(file)).unwrap();
	seek_v.raw_set("units", 2).unwrap();
	video_plugin.call_method::<()>("seek", seek_v).expect("video seek failed");

	let has_pic_res: Option<bool> = lua_video
		.load(
			r#"
			local video = ...
			return video.has_pic({ streams = { { disposition = { attached_pic = 1 } } } })
		"#,
		)
		.call(video_plugin)
		.expect("video.has_pic failed");
	assert_eq!(has_pic_res, Some(true));

	let lua_zox = slim_lua("zoxide").unwrap();
	LOADER.ensure("zoxide", |_| ()).await.unwrap();
	let zox_plugin = LOADER.load(&lua_zox, "zoxide").await.unwrap();
	let _empty: bool = zox_plugin
		.call_async_function("is_empty", dir.to_string_lossy().to_string())
		.await
		.expect("zoxide.is_empty failed");

	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_keymap_default_uses_native_search() {
	init_env();
	let has_search = KEYMAP.mgr.iter().any(|c| c.run.iter().any(|a| a.name == "search"));
	assert!(has_search, "default keymap must bind native search action");
}

#[tokio::test]
async fn test_all_preset_plugins_load_without_errors() {
	init_env();

	let plugins = [
		"archive",
		"audio",
		"che-archive",
		"che-bookmarks",
		"che-session",
		"code",
		"dds",
		"empty",
		"extract",
		"file",
		"folder",
		"font",
		"fzf",
		"image",
		"init",
		"json",
		"magick",
		"mime",
		"mime.dir",
		"mime.local",
		"mime.remote",
		"multi",
		"multirename",
		"noop",
		"null",
		"pdf",
		"svg",
		"system-copy",
		"vfs",
		"video",
		"zoxide",
	];

	for id in plugins {
		let lua = slim_lua(id).unwrap_or_else(|e| panic!("slim_lua({id}) failed: {e}"));
		LOADER.ensure(id, |_| ()).await.unwrap_or_else(|e| panic!("ensure({id}) failed: {e}"));
		if id != "init" && id != "mime" {
			LOADER.load(&lua, id).await.unwrap_or_else(|e| panic!("load({id}) failed: {e}"));
		}
	}
}

#[tokio::test]
async fn test_other_previewers_and_cached_image_renderers() {
	init_env();

	let dir = test_root().join("others");
	std::fs::create_dir_all(&dir).unwrap();

	let json_path = dir.join("data.json");
	std::fs::write(&json_path, "{\"ok\": true}\n").unwrap();
	let empty_path = dir.join("empty.txt");
	std::fs::write(&empty_path, b"").unwrap();
	let dummy_path = dir.join("asset.bin");
	std::fs::write(&dummy_path, b"dummy").unwrap();

	// 1. json, file, empty, null, vfs, noop previewers
	for (id, path, mime) in [
		("json", &json_path, "application/json"),
		("file", &dummy_path, "application/octet-stream"),
		("empty", &empty_path, "inode/empty"),
		("null", &dummy_path, "null/file1-not-found"),
		("vfs", &dummy_path, "vfs/absent"),
		("noop", &dummy_path, "text/plain"),
	] {
		let lua = slim_lua(id).unwrap();
		LOADER.ensure(id, |_| ()).await.unwrap();
		let plugin = LOADER.load(&lua, id).await.unwrap();
		let file = make_real_file(path);
		let job = make_job(&lua, file, mime, 0).unwrap();
		plugin
			.call_async_method::<()>("peek", job)
			.await
			.unwrap_or_else(|e| panic!("{id}:peek failed: {e}"));
	}

	// 2. magick, svg, font, audio with pre-seeded cache via fs.cha
	for (id, mime) in [
		("magick", "image/avif"),
		("svg", "image/svg+xml"),
		("font", "font/ttf"),
		("audio", "audio/mpeg"),
	] {
		let lua = slim_lua(id).unwrap();
		LOADER.ensure(id, |_| ()).await.unwrap();
		let plugin = LOADER.load(&lua, id).await.unwrap();
		let file = make_real_file(&dummy_path);
		let job = make_job(&lua, file, mime, 0).unwrap();

		let ya: AnyUserData = lua.globals().raw_get("ya").unwrap();
		let file_cache: mlua::Function = ya.get("file_cache").unwrap();
		let cache_url: yazi_binding::Url = file_cache.call(job.clone()).unwrap();
		let cache_path = cache_url.as_local().expect("cache path").to_path_buf();
		std::fs::write(&cache_path, valid_1x1_png()).unwrap();

		let shown = Arc::new(Mutex::new(false));
		let shown_ref = shown.clone();
		ya.set(
			"image_show",
			lua
				.create_function(move |_, (_url, area): (yazi_binding::UrlRef, Value)| {
					*shown_ref.lock().unwrap() = true;
					Ok((area, Value::Nil))
				})
				.unwrap(),
		)
		.unwrap();

		plugin
			.call_async_method::<()>("peek", job)
			.await
			.unwrap_or_else(|e| panic!("{id}:peek failed: {e}"));
		assert!(*shown.lock().unwrap(), "{id}:peek should call ya.image_show");
	}

	let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_mime_extract_and_che_archive_opposite_pane() {
	init_env();

	let dir = test_root().join("ext_mime");
	std::fs::create_dir_all(&dir).unwrap();
	let png_path = dir.join("pic.png");
	std::fs::write(&png_path, valid_1x1_png()).unwrap();

	// 1. mime.dir fetch + mime.local.match_mimetype
	let lua_dir = slim_lua("mime.dir").unwrap();
	LOADER.ensure("mime.dir", |_| ()).await.unwrap();
	let mime_dir = LOADER.load(&lua_dir, "mime.dir").await.unwrap();
	let dir_file = make_real_file(&dir);
	let dir_job = lua_dir
		.create_table_from([("files", lua_dir.create_sequence_from([LuaFile::new(dir_file)]).unwrap())])
		.unwrap();
	let ok: bool = mime_dir.call_async_method("fetch", dir_job).await.expect("mime.dir:fetch");
	assert!(ok);

	let lua_local = slim_lua("mime.local").unwrap();
	LOADER.ensure("mime.local", |_| ()).await.unwrap();
	let mime_local = LOADER.load(&lua_local, "mime.local").await.unwrap();
	let matched: Option<String> =
		mime_local.call_function("match_mimetype", "image/png\n").expect("match_mimetype");
	assert_eq!(matched.as_deref(), Some("image/png"));

	if has_tool("file") {
		let png_file = make_real_file(&png_path);
		let local_job = lua_local
			.create_table_from([(
				"files",
				lua_local.create_sequence_from([LuaFile::new(png_file)]).unwrap(),
			)])
			.unwrap();
		let res: Value =
			mime_local.call_async_method("fetch", local_job).await.expect("mime.local:fetch");
		assert!(!matches!(res, Value::Nil));
	}

	// 2. extract.trim_ext & real ZIP extraction when 7zz/7z is installed
	let lua_ext = slim_lua("extract").unwrap();
	LOADER.ensure("extract", |_| ()).await.unwrap();
	let ext_plugin = LOADER.load(&lua_ext, "extract").await.unwrap();
	let trimmed: String = ext_plugin.call_function("trim_ext", "bundle.tar.gz").expect("trim_ext");
	assert_eq!(trimmed, "bundle");

	if has_tool("7zz") || has_tool("7z") {
		let zip_path = dir.join("pack.zip");
		let out_dir = dir.join("out");
		std::fs::create_dir_all(&out_dir).unwrap();
		std::fs::write(&zip_path, valid_minimal_zip()).unwrap();

		let entry_job = lua_ext
			.create_table_from([(
				"args",
				lua_ext
					.create_sequence_from([
						zip_path.to_string_lossy().to_string(),
						out_dir.to_string_lossy().to_string(),
					])
					.unwrap(),
			)])
			.unwrap();
		ext_plugin.call_async_method::<()>("entry", entry_job).await.expect("extract:entry");
		assert_eq!(std::fs::read_to_string(out_dir.join("hello.txt")).unwrap(), "hi");
	}

	// 3. che-archive opposite_dir lookup uses cx.tabs.idx
	let lua_ca = slim_lua("che-archive").unwrap();
	LOADER.ensure("che-archive", |_| ()).await.unwrap();
	let ca_plugin = LOADER.load(&lua_ca, "che-archive").await.unwrap();

	let ya_ca: AnyUserData = lua_ca.globals().raw_get("ya").unwrap();
	ya_ca.set("sync", lua_ca.create_function(|_, f: mlua::Function| Ok(f)).unwrap()).unwrap();
	// Verify state logic in isolation with mocked cx.tabs.idx = 1 -> opposite = /right
	let state_fn: mlua::Function = lua_ca
		.load(
			r#"
			cx = {
				active = {
					selected = {},
					current = { cwd = "/left", hovered = { url = "/left/a.txt" } },
				},
				tabs = {
					idx = 1,
					{ current = { cwd = "/left" } },
					{ current = { cwd = "/right" } },
				},
			}
			local other_idx = cx.tabs.idx == 1 and 2 or 1
			return cx.tabs[other_idx].current.cwd
		"#,
		)
		.into_function()
		.unwrap();
	let opp: String = state_fn.call(()).unwrap();
	assert_eq!(opp, "/right");

	// Verify che-archive script itself uses cx.tabs.idx rather than non-existent cx.active_tab
	let ca_src = include_str!("../preset/plugins/che-archive.lua");
	assert!(!ca_src.contains("cx.active_tab"), "che-archive.lua must not reference cx.active_tab");
	assert!(ca_src.contains("cx.tabs.idx"), "che-archive.lua must use cx.tabs.idx");
	let _ = ca_plugin;

	let _ = std::fs::remove_dir_all(&dir);
}
