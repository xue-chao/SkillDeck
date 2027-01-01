use anyhow::{Context, Result, ensure};
use ring::{digest, signature};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Cursor, Read},
    path::Path,
};
use tempfile::TempDir;
use zip::ZipArchive;

pub(super) const WINDOWS_FILES: [&str; 6] = [
    "skill_meter.py",
    "skill-cases.example.csv",
    "skill-meter.md",
    "Rust-COPYRIGHT.html",
    "Third-Party-Notices.txt",
    "SkillDeck.exe",
];

fn hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..][..2], 16).ok()?;
    }
    Some(bytes)
}

pub fn public_key() -> Option<[u8; 32]> {
    let configured = option_env!("SKILLDECK_UPDATE_PUBLIC_KEY").filter(|key| !key.is_empty());
    hex32(configured.unwrap_or(include_str!("../../scripts/release/update-public-key.hex").trim()))
}

pub fn verify_manifest(
    key: &[u8; 32],
    manifest: &[u8],
    signature: &[u8],
    filename: &str,
) -> Result<[u8; 32]> {
    ensure!(manifest.len() <= 65536, "更新清单过大");
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(manifest, signature)
        .map_err(|_| anyhow::anyhow!("更新清单签名无效"))?;
    let mut seen = HashSet::new();
    let mut expected = None;
    for line in std::str::from_utf8(manifest)?.lines() {
        let (hash, name) = line.split_once("  ").context("更新清单格式错误")?;
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
                && seen.insert(name),
            "更新清单含无效或重复文件名"
        );
        let hash = hex32(hash).context("清单中的 SHA-256 格式错误")?;
        if name == filename {
            expected = Some(hash);
        }
    }
    expected.context("签名清单中没有此安装包")
}

pub fn extract(zip_path: &Path, expected: &[u8; 32], version: &str) -> Result<TempDir> {
    const MAX_ZIP: u64 = 128 << 20;
    let mut data = Vec::new();
    File::open(zip_path)?
        .take(MAX_ZIP + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_ZIP, "安装包过大");
    ensure!(
        digest::digest(&digest::SHA256, &data).as_ref() == expected,
        "安装包 SHA-256 与签名清单不符"
    );
    let dir = unpack(&data, cfg!(windows))?;
    validate_program(dir.path(), version)?;

    Ok(dir)
}

fn valid_path(name: &str, windows: bool) -> bool {
    if windows {
        return name == "SkillDeck/"
            || name
                .strip_prefix("SkillDeck/")
                .is_some_and(|s| WINDOWS_FILES.contains(&s));
    }
    let path = name.strip_suffix('/').unwrap_or(name);
    (path == "SkillDeck.app"
        || path.starts_with("SkillDeck.app/Contents/")
        || path == "SkillDeck.app/Contents")
        && path.len() <= 512
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}

fn unpack(data: &[u8], windows: bool) -> Result<TempDir> {
    // zip indexes names in a map. Compare with our comment-free ZIP32 footer to catch overwritten entries.
    let end = data.last_chunk::<22>().context("ZIP 文件不完整")?;
    ensure!(
        &end[..4] == b"PK\x05\x06" && end[20..] == [0, 0],
        "ZIP 结尾无效"
    );
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    ensure!((1..=1024).contains(&count), "ZIP 条目数量异常");
    let mut archive = ZipArchive::new(Cursor::new(data))?;
    ensure!(
        archive.len() == count && !archive.has_overlapping_files()?,
        "ZIP 条目重复或重叠"
    );

    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.prefix("skilldeck-update-").tempdir()?;
    let mut remaining = 512_u64 << 20;
    let mut seen = HashSet::new();
    for i in 0..count {
        let file = archive.by_index(i)?;
        let name = file.name();
        ensure!(
            valid_path(name, windows)
                && name.as_bytes() == file.name_raw()
                && seen.insert(name.trim_end_matches('/').to_ascii_lowercase()),
            "安装包中存在无效或重复路径"
        );
        let kind = file.unix_mode().unwrap_or(0) & 0o170000;
        ensure!(
            kind == 0 || kind == if file.is_dir() { 0o040000 } else { 0o100000 },
            "安装包中存在链接或特殊文件"
        );
        let target = dir.path().join(name);
        let size = file.size();
        if file.is_dir() {
            ensure!(size == 0, "ZIP 目录内容无效");
            fs::create_dir_all(target)?;
            continue;
        }
        remaining = remaining.checked_sub(size).context("解压体积超出限制")?;
        fs::create_dir_all(target.parent().context("安装文件路径无效")?)?;
        let mut output = File::create_new(&target)?;
        ensure!(
            io::copy(&mut file.take(size + 1), &mut output)? == size,
            "解压文件长度不符"
        );
        #[cfg(unix)]
        if target.ends_with("Contents/MacOS/SkillDeck") {
            use std::os::unix::fs::PermissionsExt;
            output.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(dir)
}

#[cfg(target_os = "macos")]
fn validate_program(dir: &Path, version: &str) -> Result<()> {
    use std::process::Command;
    let app = dir.join("SkillDeck.app");
    let mut header = [0; 8];
    File::open(app.join("Contents/MacOS/SkillDeck"))?.read_exact(&mut header)?;
    let cpu = if cfg!(target_arch = "aarch64") { 12 } else { 7 };
    ensure!(
        header == [0xcf, 0xfa, 0xed, 0xfe, cpu, 0, 0, 1],
        "安装包与当前 Mac 架构不符"
    );
    for (key, expected) in [
        ("CFBundleIdentifier", "com.github.xue-chao.skilldeck"),
        ("CFBundleExecutable", "SkillDeck"),
        ("CFBundleShortVersionString", version),
    ] {
        let value = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(app.join("Contents/Info.plist"))
            .output()?;
        ensure!(
            value.status.success() && std::str::from_utf8(&value.stdout)?.trim() == expected,
            "应用标识或版本不符"
        );
    }
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app)
            .status()?
            .success(),
        "应用签名校验失败"
    );
    Ok(())
}

#[cfg(windows)]
fn validate_program(dir: &Path, _: &str) -> Result<()> {
    validate_windows(dir)
}

#[cfg(any(windows, test))]
fn validate_windows(dir: &Path) -> Result<()> {
    use std::io::{Seek, SeekFrom};
    let root = dir.join("SkillDeck");
    ensure!(
        WINDOWS_FILES.iter().all(|f| root.join(f).is_file()),
        "便携包文件不完整"
    );
    let mut file = File::open(root.join("SkillDeck.exe"))?;
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    ensure!(&header[..2] == b"MZ", "无效的 Windows 安装包");
    let offset = u32::from_le_bytes(header[60..].try_into()?) as u64;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut header)?;
    ensure!(&header[..6] == b"PE\0\0\x64\x86", "需要 Windows x64 安装包");
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn validate_program(_: &Path, _: &str) -> Result<()> {
    anyhow::bail!("当前平台不支持应用内升级")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn only_a_signed_unique_exact_filename_yields_a_digest() {
        let signer = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
        let key = signer.public_key().as_ref().try_into().unwrap();
        let name = "SkillDeck-1.0.1-Windows-x64.zip";
        let line = format!("{}  {name}\n", "ab".repeat(32));
        let sig = signer.sign(line.as_bytes());
        let verify = |data: &str, sig: &[u8]| verify_manifest(key, data.as_bytes(), sig, name);
        assert_eq!(verify(&line, sig.as_ref()).unwrap(), [0xab; 32]);
        assert!(verify(&line, &[0; 64]).is_err());
        assert!(verify(&line.to_uppercase(), sig.as_ref()).is_err());
        for bad in [
            line.repeat(2),
            line.replace(name, &format!("other-{name}")),
            line.replace("ab", "ZZ"),
            line.replace("  ", " "),
            line.replace("  ", "  ../"),
        ] {
            assert!(verify(&bad, signer.sign(bad.as_bytes()).as_ref()).is_err());
        }
    }

    fn zip_bytes(files: &[&str]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for name in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"data").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn reject_wrong_hash_before_unpacking() -> Result<()> {
        let mut download = tempfile::NamedTempFile::new()?;
        download.write_all(b"corrupt")?;
        let error = extract(download.path(), &[0; 32], "1.0.0").unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        Ok(())
    }

    #[test]
    fn reject_unsafe_archive_layouts_and_aliases() -> Result<()> {
        let main = "SkillDeck.app/Contents/MacOS/SkillDeck";
        let root = unpack(&zip_bytes(&[main]), false)?;
        assert_eq!(fs::read(root.path().join(main))?, b"data");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(
                root.path().join(main).metadata()?.permissions().mode() & 0o100,
                0
            );
        }
        let win = "SkillDeck/SkillDeck.exe";
        let root = unpack(&zip_bytes(&[win]), true)?;
        assert_eq!(fs::read(root.path().join(win))?, b"data");
        for bad in [
            "../bad",
            "/bad",
            "SkillDeck.app/Contents/../bad",
            "SkillDeck.app/Contents/./file",
            win,
        ] {
            assert!(unpack(&zip_bytes(&[bad]), false).is_err(), "{bad}");
        }
        for bad in [
            "SkillDeck/Other.exe",
            "SkillDeck/SkillDeck.exe:ads",
            "SkillDeck/../file",
            main,
        ] {
            assert!(unpack(&zip_bytes(&[bad]), true).is_err(), "{bad}");
        }
        let mut aliases = zip_bytes(&[main, "SkillDeck.app/Contents/MacOS/SkillDecK"]);
        assert!(unpack(&aliases, false).is_err());
        for idx in 0..=aliases.len() - main.len() {
            if aliases[idx..].starts_with(b"SkillDeck.app/Contents/MacOS/SkillDecK") {
                aliases[idx + main.len() - 1] = b'k';
            }
        }
        assert!(unpack(&aliases, false).is_err());
        Ok(())
    }

    #[test]
    fn windows_requires_complete_x64_package() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("SkillDeck");
        fs::create_dir(&root)?;
        let exe = root.join("SkillDeck.exe");
        let mut header = [0; 128];
        header[..2].copy_from_slice(b"MZ");
        header[60] = 64;
        header[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        fs::write(&exe, header)?;
        assert!(validate_windows(dir.path()).is_err());
        for resource in &WINDOWS_FILES[..5] {
            fs::write(root.join(resource), b"help")?;
        }
        validate_windows(dir.path())?;
        header[68] = 0x4c;
        header[69] = 0x01;
        fs::write(&exe, header)?;
        assert!(validate_windows(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn reject_links_and_oversized_output() -> Result<()> {
        let name = "SkillDeck.app/Contents/MacOS/SkillDeck";
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer.add_symlink(name, "../../outside", SimpleFileOptions::default())?;
        assert!(unpack(&writer.finish()?.into_inner(), false).is_err());
        let mut huge = zip_bytes(&[name]);
        let central = huge.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
        huge[central + 24..central + 28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(unpack(&huge, false).is_err());
        Ok(())
    }
}
