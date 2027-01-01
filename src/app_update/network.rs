use super::{API, ARCH, Asset, CURRENT, Check, OS, Offer, Release, package, platform};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use ureq::http::HeaderMap;

#[derive(Debug)]
pub(super) struct RetryAt(pub i64);

impl std::fmt::Display for RetryAt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mins = ((self.0 - chrono::Utc::now().timestamp()).max(1) as u64).div_ceil(60);
        write!(f, "GitHub 暂时限制了请求，请在 {mins} 分钟后重试。")
    }
}
impl std::error::Error for RetryAt {}

fn status(code: u16, headers: &HeaderMap, now: i64) -> Result<()> {
    let value = |name: &str| headers.get(name)?.to_str().ok()?.parse::<i64>().ok();
    match code {
        200 => Ok(()),
        403 | 429 => {
            let retry = value("retry-after")
                .map(|s| now.saturating_add(s))
                .or_else(|| value("x-ratelimit-reset"))
                .unwrap_or(now + 60);
            Err(RetryAt(retry.max(now + 1)).into())
        }
        404 => bail!("GitHub 未找到该正式版或安装包。"),
        _ => bail!("GitHub 请求失败，HTTP {code}。"),
    }
}

fn allowed_redirect(s: &str) -> bool {
    url::Url::parse(s).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.fragment().is_none()
            && matches!(
                url.host_str(),
                Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            )
    })
}

fn get(url: &str, seconds: u64) -> Result<ureq::Body> {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(concat!("SkillDeck/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let mut next = url.to_owned();
    for _ in 0..=3 {
        let resp = agent
            .get(&next)
            .header(
                "Accept",
                if url == API {
                    "application/vnd.github+json"
                } else {
                    "application/octet-stream"
                },
            )
            .call()
            .map_err(|e| match e {
                ureq::Error::Timeout(_) => anyhow::anyhow!("连接 GitHub 超时，请稍后重试。"),
                _ => anyhow::anyhow!("无法连接 GitHub，请检查网络或代理设置。"),
            })?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get("location")
                .and_then(|h| h.to_str().ok())
                .context("下载链接失效")?;
            ensure!(
                url != API && allowed_redirect(location),
                "下载地址不属于 GitHub 发布服务"
            );
            next = location.to_owned();
            continue;
        }
        status(
            resp.status().as_u16(),
            resp.headers(),
            chrono::Utc::now().timestamp(),
        )?;
        return Ok(resp.into_body());
    }
    bail!("GitHub 下载重定向次数过多")
}

fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "服务器返回的数据过大");
    Ok(bytes)
}

fn latest() -> Result<Release> {
    let data = read_limited(get(API, 10)?.into_reader(), 1 << 20)?;
    serde_json::from_slice(&data).context("GitHub 返回的版本信息格式有误")
}

pub(super) fn check() -> Result<Check> {
    latest()?.evaluate(CURRENT, platform(OS, ARCH))
}

fn small_asset(asset: &Asset, limit: u64) -> Result<Vec<u8>> {
    ensure!(asset.size <= limit, "签名或清单超出大小限制");
    let data = read_limited(
        get(&asset.browser_download_url, 20)?.into_reader(),
        asset.size,
    )?;
    ensure!(data.len() as u64 == asset.size, "校验文件下载不完整");
    Ok(data)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Progress {
    Preparing,
    Downloading(u8),
    Verifying,
}

fn transfer(
    mut reader: impl Read,
    mut out: impl Write,
    size: u64,
    cancel: &AtomicBool,
    mut notify: impl FnMut(Progress),
) -> Result<()> {
    ensure!(size > 0 && size <= 128 << 20, "安装包大小异常");
    let mut buf = [0; 65536];
    let mut written = 0;
    let mut percent = None;
    loop {
        ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= size, "安装包超出声明大小");
        out.write_all(&buf[..n])?;
        let p = (written * 100 / size) as u8;
        if percent != Some(p) {
            notify(Progress::Downloading(p));
            percent = Some(p);
        }
    }
    ensure!(written == size, "安装包下载不完整");
    out.flush()?;
    Ok(())
}

pub(super) fn stage(
    offer: &Offer,
    cancel: &AtomicBool,
    mut notify: impl FnMut(Progress),
) -> Result<tempfile::TempDir> {
    let key = package::public_key().context("此构建未配置升级公钥")?;
    let signed = offer.signed.as_ref().context("新版缺少签名或安装包")?;
    ensure!(
        matches!(check()?,Check::Available(ref current)
        if current.release_id == offer.release_id && current.version==offer.version && current.signed==offer.signed),
        "发布内容已变更，请重新检查更新。"
    );
    ensure_active(cancel)?;
    let sums = small_asset(&signed.sums, 65536)?;
    ensure_active(cancel)?;
    let signature = small_asset(&signed.signature, 64)?;
    let archive = &signed.archive;
    let expected = package::verify_manifest(&key, &sums, &signature, &archive.name)?;
    if let Some(digest) = &archive.digest {
        let hash = expected
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        ensure!(
            digest == &format!("sha256:{hash}"),
            "GitHub 摘要与发布签名不匹配"
        );
    }
    ensure_active(cancel)?;
    ensure!(archive.size <= 128 << 20, "安装包超出大小限制");
    let mut file = tempfile::NamedTempFile::new()?;
    transfer(
        get(&archive.browser_download_url, 180)?.into_reader(),
        &mut file,
        archive.size,
        cancel,
        &mut notify,
    )?;
    ensure_active(cancel)?;
    notify(Progress::Verifying);
    package::extract(file.path(), &expected, &offer.version)
}

fn ensure_active(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_and_limits() {
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-reset", "999".parse().unwrap());
        assert_eq!(
            status(403, &headers, 200)
                .unwrap_err()
                .downcast::<RetryAt>()
                .unwrap()
                .0,
            999
        );
        headers.insert("retry-after", "120".parse().unwrap());
        assert_eq!(
            status(429, &headers, 200)
                .unwrap_err()
                .downcast::<RetryAt>()
                .unwrap()
                .0,
            320
        );
        for code in [404, 500, 204] {
            assert!(status(code, &headers, 200).is_err());
        }
        assert!(read_limited(&b"abc"[..], 2).is_err());
        assert!(serde_json::from_slice::<Release>(br#"{"tag_name":"v1.0.0"}"#).is_err());
    }
    #[test]
    fn only_github_asset_hosts() {
        assert!(allowed_redirect(
            "https://release-assets.githubusercontent.com/file?token=example"
        ));
        for link in [
            "http://objects.githubusercontent.com/",
            "https://objects.githubusercontent.com.evil.test/",
            "https://user@release-assets.githubusercontent.com/",
            "https://github.com:1111/a",
        ] {
            assert!(!allowed_redirect(link));
        }
    }
    #[test]
    fn size_progress_and_cancellation() {
        let cancel = AtomicBool::new(false);
        let mut out = Vec::new();
        let mut progress = Vec::new();
        transfer(&b"abc"[..], &mut out, 3, &cancel, |p| progress.push(p)).unwrap();
        assert_eq!(out, b"abc");
        assert_eq!(progress, [Progress::Downloading(100)]);
        for n in [0, 2, 4, 129 << 20] {
            assert!(transfer(&b"abc"[..], Vec::new(), n, &cancel, |_| {}).is_err());
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(transfer(&b"abc"[..], Vec::new(), 3, &cancel, |_| {}).is_err());
    }
    #[test]
    #[ignore = "reads the public GitHub release and checksum file"]
    fn live_github_release() -> Result<()> {
        let r = latest()?;
        let sums = r.asset("SHA256SUMS.txt").context("缺少清单")?;
        let contents = String::from_utf8(small_asset(&sums, 65536)?)?;
        let Check::Available(o) = r.evaluate("0.0.1", platform(OS, ARCH))? else {
            bail!("缺少新版本")
        };
        let a = o.manual.context("缺少本平台安装包")?;
        assert!(contents.contains(&a.name));
        println!("v{} {}", o.version, a.name);
        Ok(())
    }
}
