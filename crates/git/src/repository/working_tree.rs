use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, RenameFlags, Stat, fstat, mkdirat, openat, readlinkat,
    renameat_with, statat, symlinkat,
};
use rustix::io::Errno;

use super::{GitBinary, linked_worktree_git_dir};

// Read the worktree directly: even a temporary "git add --all" would store
// untracked data as Git objects and run it through clean/smudge filters.
pub(super) async fn create(git: GitBinary, common: PathBuf, path: PathBuf) -> Result<()> {
    let source = git.working_directory.canonicalize()?;
    ensure!(
        [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE"
        ]
        .iter()
        .all(|name| std::env::var_os(name).is_none()),
        "Cannot copy a working tree with Git directory or index overrides"
    );
    let parent = path.parent().context("Missing worktree parent")?;
    ensure!(
        path.is_absolute() && !path.starts_with(&source),
        "Choose a worktree directory outside the source repository"
    );
    let root = File::open(&source)?;
    let head = git.run(&["rev-parse", "--verify", "HEAD"]).await?;
    let files = listed_files(&git).await?;
    let before = manifest(&root, &files)?;
    // Refuse a symlink in the configured destination. The worktree path
    // comes from the project's settings, which can be repository-controlled.
    let parent_dir = directory(&File::open("/")?, parent.strip_prefix("/")?, true)?;
    let name = path.file_name().context("Missing worktree name")?;
    ensure!(
        matches!(
            statat(&parent_dir, name, AtFlags::SYMLINK_NOFOLLOW),
            Err(Errno::NOENT)
        ),
        "The worktree destination is already in use: {}",
        path.display()
    );
    let temporary = tempfile::Builder::new()
        .prefix(".zed-fork-")
        .tempdir_in(parent)?;
    let copy = File::open(temporary.path())?;
    for entry in &before {
        entry
            .copy(&root, &copy)
            .with_context(|| format!("Could not copy {}", entry.path.display()))?;
    }
    // Recheck membership (including ignore rules), index entries and file
    // identities after the entire copy, before registering anything with Git.
    ensure!(
        files == listed_files(&git).await?
            && before == manifest(&root, &files)?
            && head == git.run(&["rev-parse", "--verify", "HEAD"]).await?,
        "The working tree changed during the copy. Try forking again."
    );

    let args: &[&OsStr] = &[
        "worktree".as_ref(),
        "add".as_ref(),
        "--detach".as_ref(),
        "--no-checkout".as_ref(),
        "--".as_ref(),
        path.as_os_str(),
        head.as_ref(),
    ];
    git.run(args)
        .await
        .context("Could not create the detached worktree")?;
    // Once Git has registered the checkout, someone else could edit it.
    // Never force-remove it or replace files that appeared there.
    async {
        let target = directory(&parent_dir, Path::new(name), false)?;
        let metadata = linked_worktree_git_dir(&path)?.canonicalize()?;
        let pointer = fs::read_to_string(metadata.join("gitdir"))?;
        let linked_file = metadata.join(pointer.trim_end()).canonicalize()?;
        ensure!(
            metadata.parent() == Some(common.canonicalize()?.join("worktrees").as_path())
                && metadata != git.git_directory.canonicalize()?
                && linked_file == path.join(".git").canonicalize()?,
            "Could not verify the new worktree index"
        );
        let index = tempfile::tempdir_in(&metadata)?;
        let output = git
            .build_command_with_config(
                &[
                    ("core.hooksPath", "/dev/null"),
                    ("core.splitIndex", "false"),
                ],
                &["read-tree", &head],
            )
            .current_dir(&path)
            .env("GIT_DIR", &metadata)
            .env("GIT_WORK_TREE", &path)
            .env("GIT_INDEX_FILE", index.path().join("index"))
            .output()
            .await?;
        ensure!(
            output.status.success(),
            "Could not initialize the worktree index: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        renameat_with(
            File::open(index.path())?,
            "index",
            File::open(&metadata)?,
            "index",
            RenameFlags::NOREPLACE,
        )?;
        for entry in fs::read_dir(temporary.path())? {
            let name = entry?.file_name();
            renameat_with(&copy, &name, &target, &name, RenameFlags::NOREPLACE)?;
        }
        anyhow::Ok(())
    }
    .await
    .with_context(|| {
        format!(
            "Could not finish the copy. Kept the new worktree at {}",
            path.display()
        )
    })
}

async fn listed_files(git: &GitBinary) -> Result<Vec<u8>> {
    let output = git
        .build_command(&[
            "ls-files",
            "-z",
            "-t",
            "--stage",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .await?;
    ensure!(
        // ls-files can exit successfully after skipping an unreadable
        // directory. A warning means we cannot guarantee a complete copy.
        output.status.success() && output.stderr.is_empty(),
        "Could not completely list working tree files: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

// Resolve each component relative to an open directory. Checking just the
// final component would follow a tracked directory replaced with a symlink.
fn directory(root: &File, path: &Path, create: bool) -> Result<File> {
    let mut current = root.try_clone()?;
    for part in path.components() {
        let Component::Normal(name) = part else {
            bail!("Invalid worktree path: {path:?}")
        };
        ensure!(
            !name.as_bytes().eq_ignore_ascii_case(b".git"),
            "Refusing a Git metadata path"
        );
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        current = match openat(&current, name, flags, Mode::empty()) {
            Err(Errno::NOENT) if create => {
                mkdirat(&current, name, Mode::RWXU)?;
                openat(&current, name, flags, Mode::empty())?
            }
            result => result?,
        }
        .into();
    }
    Ok(current)
}

#[derive(Debug, PartialEq)]
struct Entry<'a> {
    path: &'a Path,
    device: u64,
    inode: u64,
    size: i64,
    changed: (i64, i64),
    mode: Mode,
    kind: FileType,
}

impl<'a> Entry<'a> {
    fn new(path: &'a Path, stat: Stat) -> Self {
        Self {
            path,
            device: stat.st_dev as u64,
            inode: stat.st_ino as u64,
            size: stat.st_size as i64,
            changed: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
            mode: Mode::from_raw_mode(stat.st_mode) & Mode::from_bits_truncate(0o777),
            kind: FileType::from_raw_mode(stat.st_mode),
        }
    }

    fn copy(&self, root: &File, copy: &File) -> Result<()> {
        let parent = self.path.parent().context("Missing file parent")?;
        let name = self.path.file_name().context("Missing file name")?;
        let from = directory(root, parent, false)?;
        let into = directory(copy, parent, true)?;
        if self.kind == FileType::Symlink {
            let link = readlinkat(&from, name, Vec::new())?;
            symlinkat(link.as_c_str(), &into, name)?;
        } else {
            let mut input = File::from(openat(
                &from,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            ensure!(
                *self == Self::new(self.path, fstat(&input)?),
                "File changed before copy"
            );
            let mut output = File::from(openat(
                &into,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
                self.mode,
            )?);
            ensure!(
                std::io::copy(&mut input, &mut output)? == self.size as u64,
                "File changed during copy"
            );
        }
        Ok(())
    }
}

fn manifest<'a>(root: &File, files: &'a [u8]) -> Result<Vec<Entry<'a>>> {
    let mut entries = Vec::new();
    for record in files.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
        let bytes = if let Some(bytes) = record.strip_prefix(b"? ") {
            ensure!(
                !bytes.ends_with(b"/"),
                "Nested repositories cannot be copied"
            );
            bytes
        } else {
            ensure!(
                record.starts_with(b"H "),
                "Resolve conflicts or disable sparse checkout before forking"
            );
            ensure!(
                !record.starts_with(b"H 160000 "),
                "Repositories with submodules cannot be copied"
            );
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .context("Missing Git path")?;
            &record[tab + 1..]
        };
        let path = Path::new(OsStr::from_bytes(bytes));
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Invalid Git path"
        );
        let name = path.file_name().context("Invalid Git path")?;
        ensure!(
            !name.as_bytes().eq_ignore_ascii_case(b".git"),
            "Refusing a Git metadata path"
        );
        let parent = match directory(root, path.parent().context("Missing file parent")?, false) {
            Ok(dir) => dir,
            // A tracked path may have been deleted or its parent replaced.
            Err(err)
                if matches!(
                    err.downcast_ref::<Errno>(),
                    Some(&Errno::NOENT | &Errno::NOTDIR | &Errno::LOOP)
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        };
        let stat = match statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => continue,
            result => result?,
        };
        let entry = Entry::new(path, stat);
        match entry.kind {
            FileType::Directory => continue,
            FileType::RegularFile | FileType::Symlink => entries.push(entry),
            _ => bail!("Cannot copy special file {}", path.display()),
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_tree_fork_rejects_unsafe_paths_and_detects_concurrent_edits() {
        let source = tempfile::tempdir().expect("source");
        let destination = tempfile::tempdir().expect("copy");
        let root = File::open(source.path()).expect("root");
        let copy = File::open(destination.path()).expect("copy");
        for path in [
            "../outside",
            "/absolute",
            ".Git/config",
            "a/../outside",
            ".git",
        ] {
            let record = format!("? {path}\0");
            assert!(manifest(&root, record.as_bytes()).is_err(), "{path}");
        }
        let path = source.path().join("file");
        fs::write(&path, "before").expect("source");
        let files = b"? file\0";
        let before = manifest(&root, files).expect("manifest");
        fs::write(&path, "after edit").expect("concurrent edit");
        assert_ne!(before, manifest(&root, files).expect("manifest"));
        assert!(before.first().expect("file").copy(&root, &copy).is_err());
        fs::write(destination.path().join("file"), "do not overwrite").expect("existing");
        let updated = manifest(&root, files).expect("manifest");
        assert!(updated.first().expect("file").copy(&root, &copy).is_err());
        assert_eq!(
            fs::read(destination.path().join("file")).expect("existing"),
            b"do not overwrite"
        );
    }
}
