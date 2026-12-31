//! Backups stay on the original volume, so relative symlinks keep their meaning.
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, Row, params};
use std::{
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Backup {
    pub id: i64,
    pub original: PathBuf,
    pub updated: bool,
    pub timestamp: i64,
}

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS skill_backups (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            original TEXT NOT NULL,
            updated INTEGER NOT NULL,
            timestamp INTEGER NOT NULL DEFAULT (unixepoch()),
            file_only INTEGER NOT NULL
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
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    fs::rename(from, to)?;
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
    Ok(entries)
}

pub fn restore(db: &Connection, id: i64) -> Result<()> {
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
