//! Move entries without dereferencing links. Cross-volume moves fail closed.
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone)]
pub struct Backup {
    pub id: i64,
    pub original: PathBuf,
    pub updated: bool,
    pub timestamp: i64,
    /// For exact moves, original is the entry itself, not its manifest.
    pub exact: bool,
}

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS skill_backups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            original TEXT NOT NULL,
            updated INTEGER NOT NULL,
            timestamp INTEGER NOT NULL DEFAULT (unixepoch()),
            file_only INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS path_backups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            original TEXT NOT NULL,
            slot TEXT NOT NULL UNIQUE,
            journal TEXT NOT NULL,
            updated INTEGER NOT NULL,
            timestamp INTEGER NOT NULL DEFAULT (unixepoch())
        );",
    )?;
    Ok(())
}

fn skill_dir(manifest: &Path) -> Result<&Path> {
    ensure!(
        manifest.is_absolute()
            && manifest.file_name().is_some_and(|s| s == "SKILL.md")
            && !manifest.components().any(|c| c == Component::ParentDir),
        "请选择技能目录中的 SKILL.md"
    );
    let dir = manifest.parent().context("无效的技能路径")?;
    ensure!(
        dir.parent().and_then(Path::parent).is_some()
            && !dir
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.')),
        "不能管理根目录或隐藏的技能目录"
    );
    Ok(dir)
}

struct Move {
    item: Backup,
    file_only: bool,
}

impl Move {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            item: Backup {
                id: row.get(0)?,
                original: PathBuf::from(row.get::<_, String>(1)?),
                updated: row.get(2)?,
                timestamp: row.get(3)?,
                exact: false,
            },
            file_only: row.get(4)?,
        })
    }

    fn paths(&self) -> Result<(&Path, PathBuf)> {
        let dir = skill_dir(&self.item.original)?;
        let active = if self.file_only {
            &self.item.original
        } else {
            dir
        };
        let saved = active.with_file_name(format!(
            ".skilldeck-backup-{}-{}",
            self.item.timestamp, self.item.id
        ));
        Ok((active, saved))
    }
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn move_new(from: &Path, to: &Path) -> Result<()> {
    ensure!(
        !present(to)?,
        "位置已被占用，请先移走当前版本：{}",
        to.display()
    );
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(io::Error::from)?;
    }
    #[cfg(windows)]
    {
        // std::fs::rename can replace a destination created after present().
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        let encode = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let (from, to) = (encode(from), encode(to));
        // Safety: both buffers are NUL-terminated and live across the call.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    #[cfg(not(any(
        windows,
        target_vendor = "apple",
        target_os = "linux",
        target_os = "android"
    )))]
    fs::rename(from, to)?;
    Ok(())
}

// Parent timestamps change when a sibling is moved in the same batch. Bind
// the preview to the directory identity, independently of its contents.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Identity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<SystemTime>,
}

impl Identity {
    fn of(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            #[cfg(unix)]
            device: meta.dev(),
            #[cfg(unix)]
            inode: meta.ino(),
            created: meta.created().ok(),
        }
    }
}

fn directory(path: &Path) -> Result<Identity> {
    for ancestor in path.ancestors() {
        #[cfg(target_vendor = "apple")]
        if ["/var", "/tmp", "/etc"]
            .iter()
            .any(|p| ancestor == Path::new(p))
        {
            continue;
        }
        let meta = ancestor.symlink_metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(meta.file_attributes() & 0x400 == 0, "不能穿过目录联接");
        }
        ensure!(meta.is_dir(), "不能穿过链接或文件：{}", ancestor.display());
    }
    Ok(Identity::of(&path.metadata()?))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub path: PathBuf,
    pub link: Option<PathBuf>,
    parent: Identity,
    object: Identity,
    folder: bool,
    modified: SystemTime,
    len: u64,
}

impl Snapshot {
    pub fn capture(path: &Path) -> Result<Self> {
        let name = path.file_name().context("不能管理根目录")?;
        let parent = path.parent().context("缺少上级目录")?;
        ensure!(
            path.is_absolute()
                && !path.components().any(|c| c == Component::ParentDir)
                && path
                    .as_os_str()
                    .as_encoded_bytes()
                    .ends_with(name.as_encoded_bytes()),
            "需要明确的绝对路径"
        );
        let parent = directory(parent)?;
        let meta = path.symlink_metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                meta.is_symlink() || meta.file_attributes() & 0x400 == 0,
                "不能管理目录联接"
            );
        }
        ensure!(
            meta.is_symlink() || meta.is_dir() || meta.is_file(),
            "不能管理特殊文件"
        );
        Ok(Self {
            path: path.to_owned(),
            link: meta.is_symlink().then(|| fs::read_link(path)).transpose()?,
            parent,
            object: Identity::of(&meta),
            folder: meta.is_dir(),
            modified: meta.modified()?,
            len: meta.len(),
        })
    }

    fn check(&self) -> Result<()> {
        ensure!(
            Self::capture(&self.path)? == *self,
            "路径已变化，请重新扫描：{}",
            self.path.display()
        );
        Ok(())
    }

    fn at(&self, path: PathBuf, parent: &Identity) -> Self {
        Self {
            path,
            parent: parent.clone(),
            ..self.clone()
        }
    }

    fn move_to(&self, dest: &Self) -> Result<()> {
        self.check()?;
        ensure!(
            directory(dest.path.parent().context("缺少上级目录")?)? == dest.parent,
            "目标目录已变化"
        );
        #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
        {
            // Pin both parents before the rename, even if a project directory
            // is replaced by a symlink while a batch is running.
            use rustix::fs::{RenameFlags, renameat_with};
            let pin = |s: &Self| -> Result<File> {
                let dir = File::open(s.path.parent().context("缺少上级目录")?)?;
                ensure!(Identity::of(&dir.metadata()?) == s.parent, "上级目录已变化");
                Ok(dir)
            };
            renameat_with(
                pin(self)?,
                self.path.file_name().context("无效的原路径")?,
                pin(dest)?,
                dest.path.file_name().context("无效的目标路径")?,
                RenameFlags::NOREPLACE,
            )
            .map_err(io::Error::from)?;
            Ok(())
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
        move_new(&self.path, &dest.path)
    }

    fn move_aside(&self, saved: &Self, install: impl FnOnce() -> Result<()>) -> Result<()> {
        self.move_to(saved)?;
        // Check the actual entry after the rename too. If someone changed
        // it at the last moment, put that entry back without overwriting.
        if let Err(e) = saved.check().and_then(|()| install()) {
            Self::capture(&saved.path)?
                .move_to(self)
                .with_context(|| format!("操作失败（{e}），原件保存在 {}", saved.path.display()))?;
            return Err(e);
        }
        Ok(())
    }
}

// Keep exact moves in a separate journal so older versions never interpret
// a project file or a dangling link as a whole skill directory.
#[derive(Serialize, Deserialize)]
struct Journal {
    original: Snapshot,
    slot: Identity,
    replacement: Option<Snapshot>,
}

fn trash(db: &Connection, path: &Path) -> Result<PathBuf> {
    let base = db
        .path()
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .unwrap_or(path);
    Ok(base.parent().context("找不到备份目录")?.join(".trash"))
}

fn slot_path(db: &Connection, path: &Path, slot: &str) -> Result<PathBuf> {
    ensure!(
        Path::new(slot).file_name() == Some(slot.as_ref()),
        "备份位置无效"
    );
    Ok(trash(db, path)?.join(slot))
}

fn stage_link(expected: &Snapshot, target: &Path, stage: &Path) -> Result<Snapshot> {
    ensure!(
        expected.link.is_some() && target.is_absolute(),
        "只能将链接修复到绝对路径"
    );
    let source = Snapshot::capture(target).context("修复目标不可用")?;
    ensure!(source.link.is_none(), "请选择链接的实际来源");
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, stage)?;
    #[cfg(windows)]
    if source.folder {
        std::os::windows::fs::symlink_dir(target, stage)?;
    } else {
        std::os::windows::fs::symlink_file(target, stage)?;
    }
    Ok(Snapshot::capture(stage)?.at(expected.path.clone(), &expected.parent))
}

pub fn detach(db: &Connection, expected: &Snapshot, replacement: Option<&Path>) -> Result<()> {
    ensure!(db.is_autocommit(), "请在数据库事务结束后重试");
    expected.check()?;
    let active = &expected.path;
    let root = trash(db, active)?;
    ensure!(
        !root.starts_with(active) && !active.starts_with(&root),
        "不能移动回收站或其上级目录"
    );
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if !present(&root)? {
        builder.create(&root)?;
    }
    let _storage = directory(&root)?;
    let mut slots = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            _storage.device == expected.object.device,
            "回收站与原件不在同一磁盘，已跳过"
        );
        slots.permissions(fs::Permissions::from_mode(0o700));
    }
    let slot = slots.prefix("skilldeck-").tempdir_in(&root)?;
    let stage = slot.path().join("repair");
    let journal = Journal {
        original: expected.clone(),
        slot: directory(slot.path())?,
        replacement: replacement
            .map(|target| stage_link(expected, target, &stage))
            .transpose()?,
    };
    db.execute(
        "INSERT INTO path_backups(original,slot,journal,updated) VALUES (?1,?2,?3,?4)",
        params![
            active.to_str().context("无法保存非 UTF-8 路径")?,
            slot.path()
                .file_name()
                .and_then(|n| n.to_str())
                .context("无效的备份目录")?,
            serde_json::to_string(&journal)?,
            replacement.is_some()
        ],
    )?;
    let id = db.last_insert_rowid();
    // Disable recursive tempdir cleanup before the first user file is moved.
    let slot = slot.keep();
    let saved = expected.at(slot.join("original"), &journal.slot);
    let result = expected.move_aside(&saved, || {
        if let Some(repaired) = &journal.replacement {
            let staged = repaired.at(stage, &journal.slot);
            ensure!(staged.path.try_exists()?, "修复目标不存在");
            staged.move_to(repaired)?;
        }
        Ok(())
    });
    if let Err(e) = result {
        if present(&saved.path)? {
            return Err(e);
        }
        db.execute("DELETE FROM path_backups WHERE id=?1", [id])?;
        discard_stage(&slot);
        return Err(e);
    }
    Ok(())
}

fn discard_stage(slot: &Path) {
    let stage = slot.join("repair");
    if stage.is_symlink() {
        #[cfg(windows)]
        if stage.symlink_metadata().is_ok_and(|m| {
            use std::os::windows::fs::FileTypeExt;
            m.file_type().is_symlink_dir()
        }) {
            let _ = fs::remove_dir(&stage);
        }
        let _ = fs::remove_file(stage);
    }
    let _ = fs::remove_dir(slot);
}

fn restore_exact(db: &Connection, id: i64) -> Result<()> {
    let (original, slot, data): (String, String, String) = db
        .query_row(
            "SELECT original,slot,journal FROM path_backups WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .context("备份记录不存在")?;
    let active = Path::new(&original);
    let slot = slot_path(db, active, &slot)?;
    let journal: Journal = serde_json::from_str(&data)?;
    ensure!(active == journal.original.path, "备份路径已变化");
    let saved = journal.original.at(slot.join("original"), &journal.slot);
    saved.check()?;
    if present(active)? {
        let repaired = journal.replacement.as_ref().context("原位置已被占用")?;
        ensure!(active == repaired.path, "原路径已变化");
        let stage = repaired.at(slot.join("repair"), &journal.slot);
        repaired.move_aside(&stage, || saved.move_to(&journal.original))?;
    } else {
        saved.move_to(&journal.original)?;
    }
    db.execute("DELETE FROM path_backups WHERE id=?1", [id])?;
    discard_stage(&slot);
    Ok(())
}

pub fn history(db: &Connection) -> Result<Vec<Backup>> {
    let mut stmt = db.prepare(
        "SELECT id, original, updated, timestamp, file_only FROM skill_backups ORDER BY id DESC",
    )?;
    let mut entries = Vec::new();
    for row in stmt.query_map([], Move::read)? {
        let op = row?;
        // A process can stop after journalling but before the move, or after a restore.
        if present(&op.paths()?.1)? {
            entries.push(op.item);
        }
    }
    let mut stmt = db.prepare("SELECT id,original,updated,timestamp,slot FROM path_backups")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let original = PathBuf::from(row.get::<_, String>(1)?);
        let slot = slot_path(db, &original, &row.get::<_, String>(4)?)?;
        if present(&slot.join("original"))? {
            entries.push(Backup {
                id: -row.get::<_, i64>(0)?,
                original,
                updated: row.get(2)?,
                timestamp: row.get(3)?,
                exact: true,
            });
        }
    }
    entries.sort_by_key(|b| std::cmp::Reverse((b.timestamp, b.id.unsigned_abs())));
    Ok(entries)
}

pub fn restore(db: &Connection, id: i64) -> Result<()> {
    if id < 0 {
        return restore_exact(db, id.checked_neg().context("无效的备份编号")?);
    }
    let op = db
        .query_row(
            "SELECT id, original, updated, timestamp, file_only FROM skill_backups WHERE id=?1",
            [id],
            Move::read,
        )
        .context("备份记录不存在")?;
    let (active, saved) = op.paths()?;
    if op.file_only {
        ensure!(
            !active.parent().unwrap().is_symlink(),
            "原目录已被替换为链接"
        );
    }
    move_new(&saved, active)?;
    db.execute("DELETE FROM skill_backups WHERE id=?1", [id])?;
    Ok(())
}

pub fn remove(db: &Connection, manifest: &Path) -> Result<()> {
    change(db, manifest, None)
}

pub fn update(db: &Connection, manifest: &Path, replacement_dir: &Path) -> Result<()> {
    change(db, manifest, Some(replacement_dir))
}

fn change(db: &Connection, manifest: &Path, replacement: Option<&Path>) -> Result<()> {
    let dir = skill_dir(manifest)?;
    ensure!(manifest.is_file(), "找不到要管理的 SKILL.md，请重新扫描");
    let dir_link = dir.symlink_metadata()?.is_symlink();
    let file_link = manifest.symlink_metadata()?.is_symlink();
    if let Some(src) = replacement {
        ensure!(!dir_link && !file_link, "请在链接的实际来源更新技能");
        ensure!(
            src.is_absolute() && src.symlink_metadata()?.is_dir(),
            "请选择本地技能目录"
        );
        let new = src.canonicalize()?;
        let old = dir.canonicalize()?;
        ensure!(
            !new.starts_with(&old) && !old.starts_with(&new),
            "新旧技能目录不能相同或相互包含"
        );
        let meta = src
            .join("SKILL.md")
            .symlink_metadata()
            .context("新目录缺少 SKILL.md")?;
        ensure!(
            meta.is_file() && meta.len() > 0,
            "新目录需要非空的常规 SKILL.md 文件"
        );
    }

    // Persist intent first. An unexpected stop after detaching the original still
    // leaves a recoverable entry, even if promotion of the replacement never ran.
    ensure!(db.is_autocommit(), "请在数据库事务结束后重试");
    let op = db.query_row(
        "INSERT INTO skill_backups(original,updated,file_only) VALUES (?1,?2,?3)
         RETURNING id, original, updated, timestamp, file_only",
        params![
            manifest.to_str().context("无法保存非 UTF-8 路径")?,
            replacement.is_some(),
            file_link && !dir_link
        ],
        Move::read,
    )?;
    let (active, saved) = op.paths()?;
    let stage = saved.with_extension("staging");
    let mut created = Staging::default();
    let detached = (|| {
        if let Some(src) = replacement {
            created.copy_tree(src, &stage)?;
            let copy = stage.join("SKILL.md").symlink_metadata()?;
            ensure!(copy.is_file() && copy.len() > 0, "复制后无法验证 SKILL.md");
        }
        move_new(active, &saved)
    })();
    if let Err(e) = detached {
        db.execute("DELETE FROM skill_backups WHERE id=?1", [op.item.id])?;
        return Err(e);
    }
    if replacement.is_some() {
        if let Err(e) = move_new(&stage, active) {
            restore(db, op.item.id)
                .with_context(|| format!("更新失败（{e}），旧版保存在 {}", saved.display()))?;
            return Err(e.context("更新失败，已还原原目录"));
        }
        created.0.clear();
    }
    Ok(())
}

// Track only paths created by this copy. Never recurse through a backup to clean it.
#[derive(Default)]
struct Staging(Vec<PathBuf>);

impl Staging {
    fn copy_tree(&mut self, src: &Path, dst: &Path) -> Result<()> {
        fs::create_dir(dst)?;
        self.0.push(dst.to_owned());
        for item in fs::read_dir(src)? {
            let entry = item?;
            let path = dst.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.copy_tree(&entry.path(), &path)?;
            } else if kind.is_file() {
                let mut input = File::open(entry.path())?;
                let mut output = File::create_new(&path)?;
                self.0.push(path);
                io::copy(&mut input, &mut output)?;
                output.set_permissions(input.metadata()?.permissions())?;
            } else {
                bail!("更新目录不能含链接或特殊文件：{}", entry.path().display());
            }
        }
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        for p in self.0.iter().rev() {
            if p.is_dir() {
                let _ = fs::remove_dir(p);
            } else {
                let _ = fs::remove_file(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        Ok(db)
    }

    fn install(root: &Path, name: &str, version: &str) -> Result<PathBuf> {
        let skill = root.join(name);
        fs::create_dir(&skill)?;
        let file = skill.join("SKILL.md");
        fs::write(&file, version)?;
        Ok(file)
    }

    #[test]
    fn project_entries_use_private_storage_and_survive_upgrading_the_database() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db_file = temp.path().join("old.sqlite");
        let db = Connection::open(&db_file)?;
        db.execute_batch(
            "CREATE TABLE skill_backups (id INTEGER PRIMARY KEY AUTOINCREMENT,
             original TEXT NOT NULL, updated INTEGER NOT NULL,
             timestamp INTEGER NOT NULL DEFAULT (unixepoch()), file_only INTEGER NOT NULL);",
        )?;
        let old = install(temp.path(), "legacy", "previous")?;
        remove(&db, &old)?;
        init(&db)?;
        init(&db)?;
        let repo = temp.path().join("repo");
        let dir = repo.join(".cursor");
        let file = repo.join(".cursorrules");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("rules"), "original")?;
        fs::write(&file, "notes")?;
        let first = Snapshot::capture(&dir)?;
        let second = Snapshot::capture(&file)?;
        detach(&db, &first, None)?;
        detach(&db, &second, None)?;
        assert_eq!(fs::read_dir(&repo)?.count(), 0);
        drop(db);
        let db = Connection::open(db_file)?;
        let items = history(&db)?;
        assert_eq!(items.len(), 3);
        assert_eq!(items.iter().filter(|b| b.exact).count(), 2);
        for item in items {
            if item.original == file {
                fs::write(&file, "mine")?;
                assert!(restore(&db, item.id).is_err());
                assert_eq!(fs::read_to_string(&file)?, "mine");
                fs::remove_file(&file)?;
            }
            restore(&db, item.id)?;
        }
        assert_eq!(fs::read_to_string(old)?, "previous");
        assert_eq!(fs::read_to_string(dir.join("rules"))?, "original");
        assert_eq!(fs::read_to_string(file)?, "notes");
        assert!(history(&db)?.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn broken_relative_manifest_link_can_be_removed_repaired_and_undone() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let source = install(temp.path(), "source", "kept")?;
        let folder = temp.path().join("alias");
        fs::create_dir(&folder)?;
        let file = folder.join("SKILL.md");
        let old = Path::new("../missing/SKILL.md");
        symlink(old, &file)?;
        fs::write(folder.join("note"), "untouched")?;
        detach(&db, &Snapshot::capture(&file)?, None)?;
        assert!(!present(&file)?);
        restore(&db, history(&db)?[0].id)?;
        assert_eq!(fs::read_link(&file)?, old);
        let entry = Snapshot::capture(&file)?;
        assert!(detach(&db, &entry, Some(old)).is_err());
        assert!(detach(&db, &entry, Some(&temp.path().join("absent"))).is_err());
        assert_eq!(fs::read_link(&file)?, old);
        detach(&db, &entry, Some(&source))?;
        assert_eq!(fs::read_to_string(&file)?, "kept");
        let repaired = history(&db)?.pop().unwrap();
        assert!(repaired.updated && repaired.exact);
        restore(&db, repaired.id)?;
        assert_eq!(fs::read_link(&file)?, old);
        assert_eq!(fs::read_to_string(folder.join("note"))?, "untouched");
        assert_eq!(fs::read_to_string(source)?, "kept");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn failed_repair_rolls_back_without_clobbering_concurrent_changes() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let alias = temp.path().join("alias");
        let old = Path::new("../missing");
        symlink(old, &alias)?;
        let snapshot = Snapshot::capture(&alias)?;
        let saved = snapshot.at(temp.path().join("backup"), &snapshot.parent);
        let result = snapshot.move_aside(&saved, || bail!("promotion failed"));
        assert!(result.is_err());
        assert_eq!(fs::read_link(&alias)?, old);
        assert!(!present(&saved.path)?);
        let result = snapshot.move_aside(&saved, || {
            fs::write(&alias, "other")?;
            bail!("destination occupied")
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&alias)?, "other");
        assert_eq!(fs::read_link(saved.path)?, old);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trash_symlink_cannot_redirect_a_backup() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = Connection::open(temp.path().join("history.sqlite"))?;
        init(&db)?;
        let other = temp.path().join("other");
        fs::create_dir(&other)?;
        symlink(&other, temp.path().join(".trash"))?;
        let file = temp.path().join("CLAUDE.md");
        fs::write(&file, "keep")?;
        assert!(detach(&db, &Snapshot::capture(&file)?, None).is_err());
        assert_eq!(fs::read_to_string(&file)?, "keep");
        assert_eq!(fs::read_dir(other)?.count(), 0);
        assert!(history(&db)?.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn stale_preview_and_user_replacement_of_a_repaired_link_are_protected() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let source = install(temp.path(), "source", "real")?;
        let alias = temp.path().join("alias");
        symlink("missing", &alias)?;
        let entry = Snapshot::capture(&alias)?;
        fs::remove_file(&alias)?;
        symlink("changed", &alias)?;
        assert!(detach(&db, &entry, None).is_err());
        let changed = Snapshot::capture(&alias)?;
        fs::remove_file(&alias)?;
        fs::create_dir(&alias)?;
        assert!(detach(&db, &changed, None).is_err());
        fs::remove_dir(&alias)?;
        symlink("old", &alias)?;
        let target = source.parent().unwrap();
        detach(&db, &Snapshot::capture(&alias)?, Some(target))?;
        let id = history(&db)?[0].id;
        fs::rename(&alias, temp.path().join("mine"))?;
        symlink(target, &alias)?;
        assert!(restore(&db, id).is_err());
        assert_eq!(fs::read_link(&alias)?, target);
        fs::remove_file(&alias)?;
        restore(&db, id)?;
        assert_eq!(fs::read_link(&alias)?, Path::new("old"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn replacing_an_ancestor_with_a_link_blocks_both_moves() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let repo = temp.path().join("repo");
        let other = temp.path().join("other");
        let file = repo.join(".cursor/settings");
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, "keep")?;
        let entry = Snapshot::capture(&file)?;
        fs::rename(&repo, &other)?;
        symlink(&other, &repo)?;
        assert!(detach(&db, &entry, None).is_err());
        assert_eq!(fs::read_to_string(&file)?, "keep");
        fs::remove_file(&repo)?;
        fs::rename(&other, &repo)?;
        detach(&db, &entry, None)?;
        let id = history(&db)?[0].id;
        fs::rename(&repo, &other)?;
        symlink(&other, &repo)?;
        assert!(restore(&db, id).is_err());
        assert!(!present(&file)?);
        fs::remove_file(&repo)?;
        fs::rename(&other, &repo)?;
        restore(&db, id)?;
        assert_eq!(fs::read_to_string(&file)?, "keep");
        Ok(())
    }

    #[test]
    fn restore_refuses_to_overwrite_a_new_installation() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db_path = temp.path().join("history.sqlite");
        let file = install(temp.path(), "paint", "original")?;
        let db = Connection::open(&db_path)?;
        init(&db)?;
        remove(&db, &file)?;
        assert!(!file.exists());
        assert!(remove(&db, &file).is_err());
        drop(db);
        let db = Connection::open(db_path)?;
        let item = history(&db)?.pop().unwrap();
        assert!(!item.updated);
        assert_eq!(item.original, file);
        install(temp.path(), "paint", "other")?;
        assert!(restore(&db, item.id).is_err());
        assert_eq!(fs::read_to_string(&file)?, "other");
        remove(&db, &file)?;
        restore(&db, item.id)?;
        assert_eq!(fs::read_to_string(&file)?, "original");
        assert_eq!(history(&db)?.len(), 1);
        Ok(())
    }

    #[test]
    fn local_update_keeps_both_versions_and_original_inputs() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let old = install(temp.path(), "installed", "one")?;
        let new = install(temp.path(), "new", "two")?;
        let root = new.parent().unwrap();
        fs::create_dir(root.join("scripts"))?;
        fs::write(root.join("scripts/run"), "example")?;
        assert!(update(&db, &old, temp.path()).is_err());
        update(&db, &old, root)?;
        assert_eq!(fs::read_to_string(&old)?, "two");
        assert_eq!(
            fs::read_to_string(old.parent().unwrap().join("scripts/run"))?,
            "example"
        );
        assert_eq!(fs::read_to_string(&new)?, "two");
        let first = history(&db)?.pop().unwrap();
        assert!(first.updated);
        remove(&db, &old)?;
        restore(&db, first.id)?;
        assert_eq!(fs::read_to_string(&old)?, "one");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unlinking_a_relative_link_never_moves_its_target() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let real = install(temp.path(), "real", "kept")?;
        let alias = temp.path().join("alias");
        symlink("real", &alias)?;
        let file = alias.join("SKILL.md");
        remove(&db, &file)?;
        assert!(!alias.is_symlink());
        assert_eq!(fs::read_to_string(&real)?, "kept");
        restore(&db, history(&db)?[0].id)?;
        assert_eq!(fs::read_link(&alias)?, Path::new("real"));
        assert_eq!(fs::read_to_string(file)?, "kept");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn manifest_link_leaves_the_rest_of_its_folder_alone() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let target = install(temp.path(), "other", "shared")?;
        let dir = temp.path().join("pinned");
        fs::create_dir(&dir)?;
        fs::write(dir.join("note"), "untouched")?;
        let file = dir.join("SKILL.md");
        symlink("../other/SKILL.md", &file)?;
        assert!(update(&db, &file, target.parent().unwrap()).is_err());
        remove(&db, &file)?;
        assert!(!file.is_symlink());
        assert_eq!(fs::read_to_string(dir.join("note"))?, "untouched");
        restore(&db, history(&db)?[0].id)?;
        assert_eq!(file.canonicalize()?, target.canonicalize()?);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn invalid_replacement_does_not_touch_the_installed_skill() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let db = database()?;
        let old = install(temp.path(), "installed", "one")?;
        let new = install(temp.path(), "new", "two")?;
        let root = new.parent().unwrap();
        symlink(&old, root.join("unexpected"))?;
        assert!(update(&db, &old, root).is_err());
        assert!(history(&db)?.is_empty());
        assert_eq!(fs::read_to_string(&old)?, "one");
        assert_eq!(fs::read_dir(temp.path())?.count(), 2);
        Ok(())
    }
}
