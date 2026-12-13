use mlua::{ExternalError, FromLua, IntoLua, Lua, Value};
use yazi_shared::event::ActionCow;

#[derive(Debug)]
pub struct MoveToOpt {
	pub force:   bool,
	pub hovered: bool,
}

impl From<ActionCow> for MoveToOpt {
	fn from(a: ActionCow) -> Self { Self { force: a.bool("force"), hovered: a.bool("hovered") } }
}

impl FromLua for MoveToOpt {
	fn from_lua(_: Value, _: &Lua) -> mlua::Result<Self> { Err("unsupported".into_lua_err()) }
}

impl IntoLua for MoveToOpt {
	fn into_lua(self, _: &Lua) -> mlua::Result<Value> { Err("unsupported".into_lua_err()) }
}

#[cfg(test)]
mod tests {
	use yazi_shared::event::{Action, ActionCow};

	use super::MoveToOpt;

	#[test]
	fn test_move_to_opt_flags() {
		let a: ActionCow = Action {
			args: Action::parse_args(["--hovered".into()], None).unwrap(),
			..Default::default()
		}
		.into();
		let opt: MoveToOpt = a.into();
		assert!(!opt.force);
		assert!(opt.hovered);

		let a: ActionCow = Action {
			args: Action::parse_args(["--force".into(), "--hovered".into()], None).unwrap(),
			..Default::default()
		}
		.into();
		let opt: MoveToOpt = a.into();
		assert!(opt.force);
		assert!(opt.hovered);

		let a: ActionCow =
			Action { args: Action::parse_args(std::iter::empty(), None).unwrap(), ..Default::default() }
				.into();
		let opt: MoveToOpt = a.into();
		assert!(!opt.force);
		assert!(!opt.hovered);
	}
}
