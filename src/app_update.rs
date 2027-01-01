mod desktop;
pub(crate) use desktop::{TITLE, Updater};
pub(crate) mod install;
mod network;
mod package;

use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::env::consts::{ARCH, OS};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const PAGE: &str = "https://github.com/xue-chao/SkillDeck/releases/latest";
const API: &str = "https://api.github.com/repos/xue-chao/SkillDeck/releases/latest";

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    auto: bool,
    attempted: Option<i64>,
    retry_at: i64,
    available: Option<String>,
}

impl Preferences {
    fn due(&self, now: i64) -> bool {
        self.auto
            && now >= self.retry_at
            && self
                .attempted
                .is_none_or(|last| last > now || now.saturating_sub(last) >= 86400)
    }

    fn has_update(&self) -> bool {
        self.available
            .as_deref()
            .and_then(|v| Version::parse(v).ok())
            .is_some_and(|v| {
                v.pre.is_empty() && v.cmp_precedence(&Version::parse(CURRENT).unwrap()).is_gt()
            })
    }
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize, Debug, PartialEq, Eq)]
struct Asset {
    id: u64,
    name: String,
    browser_download_url: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SignedPackage {
    archive: Asset,
    sums: Asset,
    signature: Asset,
}

#[derive(Clone, Debug)]
struct Offer {
    release_id: u64,
    version: String,
    notes: String,
    manual: Option<Asset>,
    signed: Option<SignedPackage>,
}

#[derive(Debug)]
enum Check {
    Current,
    Ahead(String),
    Available(Box<Offer>),
}

fn platform(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("macOS-Apple-Silicon-arm64"),
        ("macos", "x86_64") => Some("macOS-Intel-x64"),
        ("windows", "x86_64") => Some("Windows-x64"),
        _ => None,
    }
}

impl Release {
    fn asset(&self, name: &str) -> Option<Asset> {
        let mut matches = self.assets.iter().filter(|a| a.name == name);
        let a = matches.next()?;
        let expected = format!(
            "https://github.com/xue-chao/SkillDeck/releases/download/{}/{name}",
            self.tag_name
        );
        (matches.next().is_none()
            && a.state == "uploaded"
            && a.size > 0
            && a.browser_download_url == expected)
            .then(|| a.clone())
    }

    fn evaluate(self, current: &str, target: Option<&str>) -> Result<Check> {
        let tag = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        let version = Version::parse(tag).context("无法判断 GitHub 版本")?;
        ensure!(
            !self.draft && !self.prerelease && version.pre.is_empty(),
            "当前没有可用的正式版"
        );
        match version.cmp_precedence(&Version::parse(current)?) {
            Ordering::Equal => return Ok(Check::Current),
            Ordering::Less => return Ok(Check::Ahead(tag.to_owned())),
            Ordering::Greater => {}
        }
        let find = |ext: &str| self.asset(&format!("SkillDeck-{tag}-{}.{ext}", target?));
        let manual = find(if target == Some("Windows-x64") {
            "zip"
        } else {
            "dmg"
        });
        let signed = (|| {
            Some(SignedPackage {
                archive: find("zip")?,
                sums: self.asset("SHA256SUMS.txt")?,
                signature: self.asset("SHA256SUMS.txt.sig")?,
            })
        })();
        let notes = self
            .body
            .as_deref()
            .unwrap_or_default()
            .lines()
            .map(|line| line.trim().trim_start_matches('#').trim())
            .filter(|line| !line.is_empty() && !line.contains("://") && !line.starts_with('|'))
            .take(5)
            .collect::<Vec<_>>()
            .join("\n");
        let mut summary: String = notes.chars().take(280).collect();
        if summary.len() < notes.len() {
            summary.push('…');
        }
        Ok(Check::Available(Box::new(Offer {
            release_id: self.id,
            version: tag.to_owned(),
            notes: summary,
            manual,
            signed,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(tag: &str) -> Release {
        Release {
            id: 1,
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            body: None,
            assets: vec![],
        }
    }
    fn asset(r: &Release, name: &str) -> Asset {
        Asset {
            id: 2,
            name: name.into(),
            state: "uploaded".into(),
            size: 10,
            digest: None,
            browser_download_url: format!(
                "https://github.com/xue-chao/SkillDeck/releases/download/{}/{name}",
                r.tag_name
            ),
        }
    }
    fn offer(r: Release, target: Option<&str>) -> Box<Offer> {
        let Check::Available(o) = r.evaluate("0.9.9", target).unwrap() else {
            panic!()
        };
        o
    }
    #[test]
    fn stable_newer_only() {
        assert!(matches!(
            sample("v0.10.0").evaluate("0.9.9", None).unwrap(),
            Check::Available(_)
        ));
        assert!(matches!(
            sample("0.9.9+rev.2").evaluate("0.9.9", None).unwrap(),
            Check::Current
        ));
        assert!(matches!(
            sample("0.9.9").evaluate("0.10.0", None).unwrap(),
            Check::Ahead(_)
        ));
        for tag in ["v1.2", "bad", "vv1.0.0", "v1.0.0-alpha.2"] {
            assert!(sample(tag).evaluate(CURRENT, None).is_err());
        }
        let mut r = sample("v1.0.0");
        r.draft = true;
        assert!(r.evaluate(CURRENT, None).is_err());
        let mut r = sample("v1.0.0");
        r.prerelease = true;
        assert!(r.evaluate(CURRENT, None).is_err());
    }
    #[test]
    fn manual_and_signed_assets_are_distinct() {
        for (os, arch, package, ext) in [
            ("macos", "aarch64", "macOS-Apple-Silicon-arm64", "dmg"),
            ("macos", "x86_64", "macOS-Intel-x64", "dmg"),
            ("windows", "x86_64", "Windows-x64", "zip"),
        ] {
            let mut r = sample("v1.0.0");
            let stem = format!("SkillDeck-1.0.0-{package}");
            let manual = format!("{stem}.{ext}");
            r.assets.push(asset(&r, &manual));
            if ext != "zip" {
                r.assets.push(asset(&r, &format!("{stem}.zip")));
            }
            for a in ["SHA256SUMS.txt", "SHA256SUMS.txt.sig"] {
                r.assets.push(asset(&r, a));
            }
            let o = offer(r, platform(os, arch));
            assert_eq!(o.manual.unwrap().name, manual);
            assert_eq!(o.signed.unwrap().archive.name, format!("{stem}.zip"));
        }
        assert_eq!(platform("linux", "x86_64"), None);
        assert_eq!(platform("windows", "aarch64"), None);
    }
    #[test]
    fn no_guessing_urls_or_duplicates() {
        for case in [
            "missing",
            "wrong_repo",
            "duplicate",
            "zero",
            "uploading",
            "http",
        ] {
            let mut r = sample("v1.0.0");
            let mut a = asset(&r, "SkillDeck-1.0.0-Windows-x64.zip");
            match case {
                "missing" => a.name = "some_other_file.zip".into(),
                "wrong_repo" => {
                    a.browser_download_url = a.browser_download_url.replace("xue-chao", "elsewhere")
                }
                "duplicate" => r.assets.push(a.clone()),
                "zero" => a.size = 0,
                "uploading" => a.state = "new".into(),
                _ => a.browser_download_url = a.browser_download_url.replace("https:", "http:"),
            }
            r.assets.push(a);
            let o = offer(r, Some("Windows-x64"));
            assert!(o.manual.is_none() && o.signed.is_none());
        }
    }
    #[test]
    fn existing_settings_stay_offline_and_preserve_local_library() {
        let s: crate::Settings =
            serde_json::from_str(r#"{"updates":"custom","favorites":["one"],"enabled":true}"#)
                .unwrap();
        assert!(!s.app_update.due(100));
        assert!(s.enabled && s.favorites.contains(std::path::Path::new("one")));
        assert_eq!(s.updates.unwrap(), std::path::Path::new("custom"));
    }
    #[test]
    fn check_interval_rate_limit_and_clock_reset() {
        let mut p = Preferences {
            auto: true,
            attempted: Some(100),
            ..Default::default()
        };
        assert!(!p.due(100 + 86399));
        assert!(p.due(100 + 86400));
        assert!(p.due(50));
        p.retry_at = 90000;
        assert!(!p.due(89999));
        assert!(p.due(90000));
        p.available = Some(CURRENT.to_string());
        assert!(!p.has_update());
        p.available = Some("100.0.0".into());
        assert!(p.has_update());
    }
}
