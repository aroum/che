use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use tokio::{fs, process::Command};
use yazi_shared::{strip_trailing_newline, wtf8::{FromWtf8, FromWtf8Vec}};

pub(super) struct Git;

impl Git {
	pub(super) async fn clone(url: &str, path: &Path) -> Result<()> {
		Self::exec(|c| c.args(["clone", url]).arg(path)).await?;
		Self::materialize(path).await
	}

	pub(super) async fn fetch(path: &Path) -> Result<()> {
		Self::exec(|c| c.arg("fetch").current_dir(path)).await
	}

	pub(super) async fn checkout(path: &Path, rev: &str) -> Result<()> {
		Self::exec(|c| c.args(["checkout", rev, "--force"]).current_dir(path)).await?;
		Self::materialize(path).await
	}

	pub(super) async fn pull(path: &Path) -> Result<()> {
		Self::fetch(path).await?;
		Self::checkout(path, "origin/HEAD").await?;
		Ok(())
	}

	pub(super) async fn revision(path: &Path) -> Result<String> {
		let output = Command::new("git")
			.args(["rev-parse", "--short", "HEAD"])
			.current_dir(path)
			.output()
			.await
			.context("Failed to get current revision")?;

		if !output.status.success() {
			bail!("Getting revision failed: {}", output.status);
		}

		Ok(strip_trailing_newline(
			String::from_utf8(output.stdout).context("Failed to parse revision")?,
		))
	}

	async fn materialize(path: &Path) -> Result<()> {
		let path = fs::canonicalize(path).await.context("Failed to resolve Git repository")?;
		let output = Command::new("git")
			.args(["ls-files", "--stage", "-z"])
			.current_dir(&path)
			.output()
			.await
			.context("Failed to list Git files")?;
		if !output.status.success() {
			bail!("Listing Git files failed: {}", output.status);
		}

		for ent in output.stdout.split(|&c| c == 0).filter(|b| !b.is_empty()) {
			if !ent.starts_with(b"120000 ") {
				continue;
			}

			let Some(tab) = ent.iter().position(|&b| b == b'\t') else { continue };
			let link = path.join(
				Path::from_wtf8(&ent[tab + 1..]).context("Git path cannot be represented by the OS")?,
			);

			let is_symlink = fs::symlink_metadata(&link).await?.file_type().is_symlink();
			let original = if is_symlink {
				fs::read_link(&link).await? // TODO: compat for old caches, remove in the future
			} else {
				PathBuf::from_wtf8_vec(fs::read(&link).await?)
					.context("Git symlink origin cannot be represented by the OS")?
			};
			let original = fs::canonicalize(link.parent().unwrap_or(&path).join(original))
				.await
				.with_context(|| format!("failed to resolve Git symlink target `{}`", link.display()))?;

			if !original.starts_with(&path) {
				bail!("Git symlink target escapes repository: `{}`", link.display());
			} else if is_symlink {
				fs::remove_file(&link).await?;
			}

			fs::copy(original, &link)
				.await
				.with_context(|| format!("failed to materialize `{}`", link.display()))?;
		}

		Ok(())
	}

	async fn exec(f: impl FnOnce(&mut Command) -> &mut Command) -> Result<()> {
		let status = f(Command::new("git").args([
			"-c",
			"advice.detachedHead=false",
			"-c",
			"core.eol=lf",
			"-c",
			"core.autocrlf=false",
			"-c",
			"core.symlinks=false",
			"-c",
			"clone.defaultRemoteName=origin",
			"-c",
			"checkout.defaultRemote=origin",
		]))
		.status()
		.await
		.context("Failed to execute `git` command")?;

		if !status.success() {
			bail!("`git` command failed: {status}");
		}

		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use std::process::Command as StdCommand;

	use super::Git;

	#[tokio::test]
	async fn test_materialize_git_and_legacy_symlinks() {
		let root = std::env::temp_dir().join(format!("che-git-symlink-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();

		let run_git = |args: &[&str]| {
			let status = StdCommand::new("git")
				.args(args)
				.current_dir(&root)
				.status()
				.expect("run git");
			assert!(status.success(), "git {args:?} failed");
		};

		run_git(&["init", "-q"]);
		std::fs::write(root.join("target.txt"), b"hello symlink").unwrap();
		run_git(&["add", "target.txt"]);

		let hash_out = StdCommand::new("git")
			.args(["hash-object", "-w", "--stdin"])
			.current_dir(&root)
			.stdin(std::process::Stdio::piped())
			.stdout(std::process::Stdio::piped())
			.spawn()
			.and_then(|mut child| {
				use std::io::Write;
				child.stdin.take().unwrap().write_all(b"target.txt").unwrap();
				child.wait_with_output()
			})
			.expect("hash-object");
		assert!(hash_out.status.success());
		let oid = String::from_utf8(hash_out.stdout).unwrap().trim().to_string();

		// Register a mode-120000 symlink entry in git index
		run_git(&["update-index", "--add", "--cacheinfo", &format!("120000,{oid},plain_link.txt")]);
		std::fs::write(root.join("plain_link.txt"), b"target.txt").unwrap();

		Git::materialize(&root).await.expect("materialize plain link");
		assert_eq!(std::fs::read_to_string(root.join("plain_link.txt")).unwrap(), "hello symlink");

		let _ = std::fs::remove_dir_all(&root);

		#[cfg(unix)]
		{
			let legacy_root =
				std::env::temp_dir().join(format!("che-git-legacy-symlink-test-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&legacy_root);
			std::fs::create_dir_all(&legacy_root).unwrap();

			let run_legacy_git = |args: &[&str]| {
				let status = StdCommand::new("git")
					.args(args)
					.current_dir(&legacy_root)
					.status()
					.expect("run git");
				assert!(status.success(), "git {args:?} failed");
			};

			run_legacy_git(&["init", "-q"]);
			std::fs::write(legacy_root.join("target.txt"), b"hello symlink").unwrap();
			run_legacy_git(&["add", "target.txt"]);
			run_legacy_git(&["update-index", "--add", "--cacheinfo", &format!("120000,{oid},os_link.txt")]);
			std::os::unix::fs::symlink("target.txt", legacy_root.join("os_link.txt")).unwrap();

			Git::materialize(&legacy_root).await.expect("materialize legacy os symlink");
			let meta = std::fs::symlink_metadata(legacy_root.join("os_link.txt")).unwrap();
			assert!(!meta.file_type().is_symlink(), "legacy symlink should be replaced with file copy");
			assert_eq!(
				std::fs::read_to_string(legacy_root.join("os_link.txt")).unwrap(),
				"hello symlink"
			);

			let _ = std::fs::remove_dir_all(&legacy_root);
		}
	}
}
