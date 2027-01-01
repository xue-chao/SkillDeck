# 发布带应用内升级功能的 SkillDeck

`Cargo.toml` 中的稳定版号决定标签和文件名。使用同一提交构建 Apple Silicon、Intel Mac 和 Windows x64。每次发布包含两份 DMG、三份 ZIP、`SHA256SUMS.txt` 和原始 Ed25519 签名 `SHA256SUMS.txt.sig`。保留 ZIP 中原有的应用目录名和资源文件。升级器使用 ZIP，浏览器下载优先提供 Mac DMG 或 Windows ZIP。

## 发布凭据

v0.4.0 起使用仓库中 `scripts/release/update-public-key.hex` 固定的升级公钥。发布负责人应离线备份对应的私钥。勿将私钥提交到 Git。可在本地签署清单，再由 GitHub Actions 校验和发布，整个过程无需上传私钥。仅当另行启用托管签名时，才需要配置 GitHub 环境中的 Secret。

## 首次配置

1. 在发布负责人控制的安全环境中准备 OpenSSL 3 和 Python 3.11 以上版本。密钥应保存在仓库外。已有发布密钥时继续使用，切勿为每次构建重新生成。
2. 如需首次创建密钥，选一个全新、受限的持久目录。以下命令拒绝覆盖已有目录。公钥为 32 字节的十六进制表示。

```sh
umask 077
keydir="$HOME/.skilldeck-release"
mkdir "$keydir" &&
    openssl genpkey -algorithm ED25519 -out "$keydir/signing.pem" &&
    python3 scripts/release/release.py public "$keydir/signing.pem"
```

3. 将公钥写入 `scripts/release/update-public-key.hex`。Rust 在编译时读取它，测试构建也可通过环境变量 `SKILLDECK_UPDATE_PUBLIC_KEY` 覆盖。
4. 如选择托管签名，建立 GitHub 环境 `skilldeck-release`，限制为受保护的 main，并配置发布审批人。将私钥 PEM 全文作为该环境的 Secret `SKILLDECK_UPDATE_PRIVATE_KEY`。请勿将私钥放入仓库变量、日志或构建产物。限制工作流修改权限。

## 演练与发布

1. 更新 Cargo.toml 和 Cargo.lock。运行下列测试。联网测试会请求公开 Release 和校验清单，适用于已发布对应安装包的平台。

```sh
cargo test --locked
cargo test --locked live_github_release -- --ignored --nocapture
python3 -B scripts/release/test_release.py
```

2. 推送候选提交到 `package-vX.Y.Z` 分支，或在 GitHub Actions 手动运行 `SkillDeck release`，保持 `publish` 关闭。工作流构建三个平台，运行包内版本、扫描、界面预览及签名测试。试签只使用一次性密钥。不要分发试签结果。
3. 检查候选提交、变更记录、各平台 ZIP 和 DMG。使用隔离的 `SKILLDECK_HOME` 在真实系统上演练升级与故障恢复。首次从没有升级器的版本迁移时，先手动安装已嵌入正式公钥的版本。
4. 采用托管签名并确认发布后，在 main 上选择 `publish` 并审核签名任务。发布任务先核对本地签名及目标提交，创建草稿并核对远端七个资产及其摘要，再转为最新正式版。如中断，先检查原草稿与标签，避免重复发布。不要推送旧的 `package-windows-020` 发布分支。
5. 在 [最新正式版接口](https://api.github.com/repos/xue-chao/SkillDeck/releases/latest) 核对标签、文件名和 digest。用上个带可信公钥的版本实测升级并确认重启后的版本号和本地数据。

## 本地构建与验签

在干净的工作目录运行。构建时使用仓库中固定的公钥。版本目录已存在时先另行保留。Windows 需要 Developer PowerShell 和 rc.exe，Mac 需要 Xcode Command Line Tools。

```sh
rustup component add rust-docs
cargo build --release --locked --features slint/renderer-software
python3 -B scripts/release/package.py
```

在已安装 Rosetta 的 Apple Silicon Mac 上，也可以先运行 `cargo build --locked --release --target x86_64-apple-darwin --features slint/renderer-software`，再用 `python3 -B scripts/release/package.py --intel` 打包并试运行 Intel 版。

把同一版的五个安装包放入独立目录。下列命令只用于负责人本地签名和复核。签名会重写该目录的清单和签名文件。

```sh
export SKILLDECK_UPDATE_PUBLIC_KEY="$(cat scripts/release/update-public-key.hex)"
keydir="$HOME/.skilldeck-release"
folder="dist/v$(python3 scripts/release/release.py version)"
python3 scripts/release/release.py sign "$folder" --key "$keydir/signing.pem"
python3 scripts/release/release.py verify "$folder"
```

清单使用 UTF-8、LF 换行、每行 64 位十六进制 SHA-256 加两个空格和文件名。客户端先验证清单原始字节的 64 字节分离签名，再校验对应 ZIP。此签名不代替 Apple Developer ID、公证或 Windows 代码签名。

## 恢复与密钥轮换

- 安装前先关闭其他 SkillDeck 实例。无法写入、包验证失败或没有匹配包时，使用手动下载。不要绕过系统安全检查。
- 升级器在安装位置旁建立临时目录，安装记录位于应用数据目录的 `SkillDeck/updates` 下。新窗口未能确认启动时，辅助进程尝试恢复旧版。升级中断后重新打开程序可触发恢复。若仍失败，请保留记录和备份，先核对安装目录和数据，再人工处理。
- 单个客户端只信任一个公钥。更换公钥后，旧客户端需手动安装通过独立渠道核验的新构建。若私钥泄露，立即撤销发布权限并停用密钥。不能依赖已泄露的密钥授权新公钥。
