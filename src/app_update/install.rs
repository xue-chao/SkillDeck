//! The installer accepts no path arguments. A helper can only operate on the
//! sibling installation for which the running app left a private receipt.
use super::package::WINDOWS_FILES;
use anyhow::{Context, Result, ensure};
use ring::digest::{self, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use tempfile::{Builder, TempDir};

const HELPER: &str = "SkillDeckUpdater.exe";
const UPDATE: &str = "--skilldeck-install";
const RESTORE: &str = "--skilldeck-restore";
const BOOT: &str = "--skilldeck-confirm";
const PREFIX: &str = ".skilldeck-stage-";
const WAIT: Duration = Duration::from_secs(45);

static RUNNING: OnceLock<(Installation, File)> = OnceLock::new();

struct Installation {
    parent: PathBuf,
    state: PathBuf,
    windows: bool,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    slot: String,
    version: String,
    helper_sha: Vec<u8>,
    old: Vec<u8>,
    new: Vec<u8>,
}

fn regular(path: &Path) -> Result<fs::Metadata> {
    let metadata = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(metadata.file_attributes() & 0x400 == 0, "不支持重解析点");
    }
    ensure!(
        metadata.is_dir() || metadata.is_file(),
        "升级路径包含链接或特殊文件"
    );
    Ok(metadata)
}

fn sha(path: &Path) -> Result<Vec<u8>> {
    ensure!(regular(path)?.is_file(), "安装文件异常");
    let mut file = File::open(path)?;
    let mut ctx = digest::Context::new(&SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(ctx.finish().as_ref().to_vec());
        }
        ctx.update(&buf[..n]);
    }
}

// Copy into a new, same-volume directory. Do not follow links from either
// installation or allow an archive to name a destination outside that tree.
fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if regular(src)?.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        let mut file = File::create_new(dst)?;
        io::copy(&mut File::open(src)?, &mut file)?;
        #[cfg(unix)]
        file.set_permissions(src.metadata()?.permissions())?;
        file.sync_all()?;
    }
    Ok(())
}

fn exchange(a: &Path, b: &Path) -> Result<()> {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?;
        Ok(())
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    {
        let _ = (a, b);
        anyhow::bail!("此平台不能交换应用包")
    }
}

impl Installation {
    fn locate(helper: bool) -> Result<Option<Self>> {
        if !cfg!(any(windows, target_os = "macos")) {
            return Ok(None);
        }
        let exe = env::current_exe()?.canonicalize()?;
        let windows = cfg!(windows);
        let suffix = if windows {
            "SkillDeck/SkillDeck.exe"
        } else {
            "SkillDeck.app/Contents/MacOS/SkillDeck"
        };
        let parent = if helper {
            ensure!(exe.ends_with(HELPER), "升级器位置异常");
            exe.ancestors().nth(2)
        } else {
            if !exe.ends_with(suffix) {
                return Ok(None);
            }
            exe.ancestors().nth(Path::new(suffix).components().count())
        }
        .context("找不到安装位置")?
        .to_owned();
        let id = digest::digest(&SHA256, parent.as_os_str().as_encoded_bytes());
        let key: String = id.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let state = env::var_os("SKILLDECK_HOME")
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)
            .context("找不到应用数据目录")?
            .join("SkillDeck/updates")
            .join(key);
        fs::create_dir_all(&state)?;
        Ok(Some(Self {
            parent,
            state,
            windows,
        }))
    }

    fn bundle(&self) -> &'static str {
        if self.windows {
            "SkillDeck"
        } else {
            "SkillDeck.app"
        }
    }

    fn exe(&self) -> PathBuf {
        self.parent.join(self.bundle()).join(if self.windows {
            "SkillDeck.exe"
        } else {
            "Contents/MacOS/SkillDeck"
        })
    }

    fn lock(&self) -> Result<File> {
        Ok(File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.state.join("lock"))?)
    }

    fn receipt(&self) -> Result<Receipt> {
        let r: Receipt = serde_json::from_slice(&fs::read(self.state.join("pending"))?)?;
        self.checked_slot(&r)?;
        Ok(r)
    }

    fn checked_slot(&self, r: &Receipt) -> Result<PathBuf> {
        let id = r.slot.strip_prefix(PREFIX).context("升级记录异常")?;
        ensure!(
            id.len() == 16 && id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "升级记录异常"
        );
        let slot = self.parent.join(&r.slot);
        ensure!(
            regular(&slot)?.is_dir() && fs::read(slot.join("owner"))? == r.helper_sha,
            "临时目录异常"
        );
        Ok(slot)
    }

    fn helper(&self, r: &Receipt) -> Result<PathBuf> {
        let helper = self.parent.join(&r.slot).join(HELPER);
        ensure!(sha(&helper)? == r.helper_sha, "升级器文件已改变");
        Ok(helper)
    }

    // Hash only shipped Windows files. The portable directory also belongs to
    // the user. Never move, back up or delete unknown entries there.
    fn fingerprint(&self, dir: &Path) -> Result<Vec<u8>> {
        ensure!(regular(dir)?.is_dir(), "应用目录异常");
        let mut ctx = digest::Context::new(&SHA256);
        if self.windows {
            for path in WINDOWS_FILES {
                ctx.update(&sha(&dir.join(path))?);
            }
        } else {
            fn walk(dir: &Path, ctx: &mut digest::Context) -> Result<()> {
                let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
                entries.sort_by_key(|e| e.file_name());
                for entry in entries {
                    ctx.update(entry.file_name().as_encoded_bytes());
                    ctx.update(&[0]);
                    if regular(&entry.path())?.is_dir() {
                        ctx.update(b"d");
                        walk(&entry.path(), ctx)?;
                    } else {
                        ctx.update(b"f");
                        ctx.update(&sha(&entry.path())?);
                    }
                }
                ctx.update(&[0]);
                Ok(())
            }
            walk(dir, &mut ctx)?;
        }
        Ok(ctx.finish().as_ref().to_vec())
    }

    fn prepare(&self, staged: &Path, version: &str) -> Result<(TempDir, Receipt)> {
        let mut builder = Builder::new();
        builder.prefix(PREFIX).rand_bytes(16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let tmp = builder.tempdir_in(&self.parent)?;
        let slot = tmp.path();
        let current = self.parent.join(self.bundle());
        let old = self.fingerprint(&current)?;
        let candidate = slot.join("candidate");
        copy_tree(&staged.join(self.bundle()), &candidate)?;
        let new = self.fingerprint(&candidate)?;
        ensure!(new != old, "安装包没有变化");
        if self.windows {
            let backup = slot.join("backup");
            fs::create_dir(&backup)?;
            for name in WINDOWS_FILES {
                copy_tree(&current.join(name), &backup.join(name))?;
            }
            ensure!(self.fingerprint(&backup)? == old, "备份不完整");
        }
        copy_tree(&self.exe(), &slot.join(HELPER))?;
        let receipt = Receipt {
            slot: slot.file_name().unwrap().to_string_lossy().into_owned(),
            version: version.to_owned(),
            helper_sha: sha(&self.exe())?,
            old,
            new,
        };
        fs::write(slot.join("owner"), &receipt.helper_sha)?;
        let mut journal = tempfile::NamedTempFile::new_in(&self.state)?;
        serde_json::to_writer(&mut journal, &receipt)?;
        journal.as_file().sync_all()?;
        journal.persist_noclobber(self.state.join("pending"))?;
        Ok((tmp, receipt))
    }

    fn apply(&self, r: &Receipt) -> Result<()> {
        let target = self.parent.join(self.bundle());
        let candidate = self.parent.join(&r.slot).join("candidate");
        ensure!(
            self.fingerprint(&target)? == r.old,
            "当前安装在升级期间被修改"
        );
        ensure!(self.fingerprint(&candidate)? == r.new, "待安装文件已改变");
        if self.windows {
            for name in WINDOWS_FILES {
                fs::rename(candidate.join(name), target.join(name))?;
            }
        } else {
            exchange(&target, &candidate)?;
        }
        Ok(())
    }

    fn rollback(&self, r: &Receipt) -> Result<()> {
        let target = self.parent.join(self.bundle());
        let slot = self.parent.join(&r.slot);
        let current = self.fingerprint(&target)?;
        if current == r.old {
            return Ok(());
        }
        if self.windows {
            let backup = slot.join("backup");
            ensure!(self.fingerprint(&backup)? == r.old, "原版备份已改变");
            for name in WINDOWS_FILES {
                let old = backup.join(name);
                let live = target.join(name);
                if !slot.join("candidate").join(name).try_exists()? && sha(&old)? != sha(&live)? {
                    let temp = slot.join("restore");
                    fs::copy(&old, &temp)?;
                    fs::rename(temp, live)?;
                }
            }
        } else {
            let backup = slot.join("candidate");
            ensure!(
                current == r.new && self.fingerprint(&backup)? == r.old,
                "应用包已改变，保留备份"
            );
            exchange(&target, &backup)?;
        }
        ensure!(
            self.fingerprint(&target)? == r.old,
            "恢复失败，保留原版备份"
        );
        Ok(())
    }

    fn finish(&self, r: &Receipt) -> Result<()> {
        fs::rename(self.state.join("pending"), self.state.join("finished"))?;
        self.cleanup(r);
        Ok(())
    }

    fn cleanup(&self, r: &Receipt) {
        // A running Windows helper is still mapped. Retry after it exits.
        let Ok(slot) = self.checked_slot(r) else {
            return;
        };
        for name in ["backup", "candidate"] {
            let _ = fs::remove_dir_all(slot.join(name));
        }
        for name in ["ready", "restore", HELPER] {
            let _ = fs::remove_file(slot.join(name));
        }
        if !slot.join(HELPER).exists() {
            let _ = fs::remove_file(slot.join("owner"));
            let _ = fs::remove_dir(slot);
            let _ = fs::remove_file(self.state.join("finished"));
        }
    }

    fn start_new(&self, r: &Receipt) -> Result<()> {
        self.apply(r)?;
        let mut child = Command::new(self.exe()).arg(BOOT).spawn()?;
        if let Err(err) = await_window(&mut child, &self.parent.join(&r.slot).join("ready"), WAIT) {
            let _ = child.kill();
            child.wait()?;
            return Err(err);
        }
        Ok(())
    }

    fn run_helper(&self, recover: bool) -> Result<()> {
        let lock = self.lock()?;
        let start = Instant::now();
        while lock.try_lock().is_err() {
            ensure!(start.elapsed() < WAIT, "旧版未退出，未安装更新");
            thread::sleep(Duration::from_millis(100));
        }
        let receipt = self.receipt()?;
        ensure!(
            self.helper(&receipt)? == env::current_exe()?.canonicalize()?,
            "升级器路径不匹配"
        );
        let result = if recover {
            Err(anyhow::anyhow!("上次升级中断"))
        } else {
            self.start_new(&receipt)
        };
        if let Err(err) = result {
            self.rollback(&receipt)?;
            fs::write(
                self.state.join("notice"),
                format!("升级失败，已恢复旧版。{err}"),
            )?;
            self.finish(&receipt)?;
            lock.unlock()?;
            Command::new(self.exe()).spawn()?;
        } else {
            self.finish(&receipt)?;
        }
        Ok(())
    }
}

fn await_window(child: &mut Child, ready: &Path, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        ensure!(child.try_wait()?.is_none(), "新版提前退出");
        if ready.try_exists()? {
            return Ok(());
        }
        ensure!(start.elapsed() < timeout, "新版启动超时");
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn handle_startup() -> Result<bool> {
    let arg = env::args_os().nth(1);
    let mode = arg.as_deref().and_then(|s| s.to_str()).unwrap_or("");
    if matches!(mode, UPDATE | RESTORE) {
        Installation::locate(true)?
            .context("不支持升级")?
            .run_helper(mode == RESTORE)?;
        return Ok(true);
    }
    let Some(app) = Installation::locate(false)? else {
        return Ok(false);
    };
    let lock = app.lock()?;
    if mode == BOOT {
        ensure!(
            app.receipt()?.version == env!("CARGO_PKG_VERSION"),
            "新版版本不匹配"
        );
    } else {
        lock.try_lock_shared().context("SkillDeck 正在升级")?;
        if app.state.join("pending").try_exists()? {
            lock.unlock()?;
            lock.try_lock().context("有其他实例正在运行")?;
            let receipt = app.receipt()?;
            Command::new(app.helper(&receipt)?).arg(RESTORE).spawn()?;
            return Ok(true);
        }
        if let Ok(data) = fs::read(app.state.join("finished"))
            && let Ok(receipt) = serde_json::from_slice(&data)
        {
            app.cleanup(&receipt);
        }
    }
    RUNNING
        .set((app, lock))
        .map_err(|_| anyhow::anyhow!("重复初始化"))?;
    Ok(false)
}

pub fn awaiting_confirmation() -> bool {
    env::args_os().nth(1).as_deref() == Some(BOOT.as_ref())
}

pub fn confirm_startup() -> Result<()> {
    if awaiting_confirmation() {
        let (app, lock) = RUNNING.get().context("升级确认位置异常")?;
        let r = app.receipt()?;
        ensure!(r.version == env!("CARGO_PKG_VERSION"), "升级版本不匹配");
        File::create_new(app.parent.join(&r.slot).join("ready"))?;
        lock.lock_shared()?;
    }
    Ok(())
}

pub fn take_notice() -> Option<String> {
    let (app, _) = RUNNING.get()?;
    let path = app.state.join("notice");
    let notice = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(path);
    Some(notice)
}

pub fn supported() -> bool {
    let Some((app, _)) = RUNNING.get() else {
        return false;
    };
    !app.parent.starts_with("/Volumes")
        && !app.state.join("pending").exists()
        && tempfile::tempdir_in(&app.parent).is_ok()
}

pub(super) struct Staged {
    dir: TempDir,
    fingerprint: Vec<u8>,
}

pub(super) fn seal(dir: TempDir) -> Result<Staged> {
    let (app, _) = RUNNING.get().context("请手动安装此版本")?;
    let fingerprint = app.fingerprint(&dir.path().join(app.bundle()))?;
    Ok(Staged { dir, fingerprint })
}

pub(super) fn launch(staged: Staged, version: &str) -> Result<()> {
    let (app, lock) = RUNNING.get().context("请手动安装此版本")?;
    ensure!(supported(), "安装位置不可写，请手动安装");
    let target = semver::Version::parse(version)?;
    ensure!(
        target.pre.is_empty()
            && target
                .cmp_precedence(&semver::Version::parse(env!("CARGO_PKG_VERSION"))?)
                .is_gt(),
        "目标版本无效"
    );
    lock.unlock()?;
    let launch_helper = || -> Result<()> {
        lock.try_lock().context("请先关闭其他 SkillDeck 实例")?;
        let (tmp, receipt) = app.prepare(staged.dir.path(), version)?;
        if receipt.new != staged.fingerprint {
            fs::remove_file(app.state.join("pending"))?;
            anyhow::bail!("暂存文件已更改，请重新下载");
        }
        if let Err(err) = Command::new(tmp.path().join(HELPER)).arg(UPDATE).spawn() {
            fs::remove_file(app.state.join("pending"))?;
            return Err(err.into());
        }
        let _ = tmp.keep();
        Ok(())
    };
    let result = launch_helper();
    if result.is_err() {
        let _ = lock.unlock();
        lock.try_lock_shared().context("无法锁定安装目录")?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(windows: bool) -> Result<(TempDir, Installation, TempDir)> {
        let home = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let app = Installation {
            parent: home.path().to_owned(),
            state: home.path().join("data"),
            windows,
        };
        fs::create_dir(&app.state)?;
        for (root, contents) in [(home.path(), "old"), (staged.path(), "new")] {
            let dir = root.join(app.bundle());
            if windows {
                fs::create_dir(&dir)?;
                for name in WINDOWS_FILES {
                    fs::write(dir.join(name), contents)?;
                }
            } else {
                fs::create_dir_all(dir.join("Contents/MacOS"))?;
                fs::write(dir.join("Contents/MacOS/SkillDeck"), contents)?;
                fs::write(dir.join("Contents/Info.plist"), contents)?;
            }
        }
        Ok((home, app, staged))
    }

    #[test]
    fn portable_update_preserves_user_files_even_after_interruption() -> Result<()> {
        let (_home, app, staged) = fixture(true)?;
        let live = app.parent.join(app.bundle());
        let user_file = live.join("personal.txt");
        fs::write(&user_file, "leave this alone")?;
        let (slot, _) = app.prepare(staged.path(), "0.4.1")?;
        let first = WINDOWS_FILES[0];
        fs::rename(slot.path().join("candidate").join(first), live.join(first))?;
        assert_eq!(fs::read(live.join(first))?, b"new");
        assert_eq!(fs::read(app.exe())?, b"old");
        let record = app.receipt()?;
        app.rollback(&record)?;
        app.rollback(&record)?;
        assert_eq!(fs::read(live.join(first))?, b"old");
        assert_eq!(fs::read(user_file)?, b"leave this alone");
        app.finish(&record)?;
        assert!(!app.state.join("pending").exists());
        Ok(())
    }

    #[test]
    fn portable_update_checks_backups_before_restoring() -> Result<()> {
        let (_home, app, staged) = fixture(true)?;
        let (slot, receipt) = app.prepare(staged.path(), "0.4.1")?;
        app.apply(&receipt)?;
        assert_eq!(fs::read(app.exe())?, b"new");
        fs::write(slot.path().join("backup/SkillDeck.exe"), "tampered")?;
        assert!(app.rollback(&receipt).is_err());
        assert_eq!(fs::read(app.exe())?, b"new");
        assert!(app.receipt().is_ok());
        Ok(())
    }

    #[test]
    fn invalid_staged_contents_and_unrelated_slots_are_not_used() -> Result<()> {
        let (_home, app, staged) = fixture(true)?;
        let (slot, mut receipt) = app.prepare(staged.path(), "0.4.1")?;
        fs::write(slot.path().join("candidate/SkillDeck.exe"), "tampered")?;
        assert!(app.apply(&receipt).is_err());
        assert_eq!(fs::read(app.exe())?, b"old");
        let unrelated = app.parent.join(format!("{PREFIX}abcdefghijklmnop"));
        fs::create_dir(&unrelated)?;
        fs::write(unrelated.join(HELPER), "unrelated")?;
        receipt.slot = unrelated
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        app.cleanup(&receipt);
        assert_eq!(fs::read(unrelated.join(HELPER))?, b"unrelated");
        receipt.slot = "../unrelated".into();
        assert!(app.checked_slot(&receipt).is_err());
        Ok(())
    }

    #[test]
    fn a_second_instance_blocks_replacement() -> Result<()> {
        let (_home, app, _staged) = fixture(true)?;
        let instance = app.lock()?;
        let helper = app.lock()?;
        instance.try_lock_shared()?;
        assert!(helper.try_lock().is_err());
        drop(instance);
        helper.try_lock()?;
        Ok(())
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn bundle_exchange_rolls_back_a_failed_launch() -> Result<()> {
        let (_home, app, staged) = fixture(false)?;
        let (_slot, receipt) = app.prepare(staged.path(), "0.4.1")?;
        assert!(app.start_new(&receipt).is_err());
        assert_eq!(fs::read(app.exe())?, b"new");
        app.rollback(&app.receipt()?)?;
        app.rollback(&receipt)?;
        assert_eq!(fs::read(app.exe())?, b"old");
        assert_eq!(
            fs::read(app.parent.join("SkillDeck.app/Contents/Info.plist"))?,
            b"old"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlink_rejected_before_writing_a_journal() -> Result<()> {
        let (_home, app, staged) = fixture(false)?;
        std::os::unix::fs::symlink(&app.state, staged.path().join("SkillDeck.app/link"))?;
        assert!(app.prepare(staged.path(), "0.4.1").is_err());
        assert!(!app.state.join("pending").exists());
        Ok(())
    }
}
