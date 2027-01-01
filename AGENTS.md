# SkillDeck 项目指引

本文件适用于整个 SkillDeck 仓库。以下版本规则针对 SkillDeck 应用，独立于用户安装的各个 Skill 的版本。

## 版本号规则

**默认只升小版本，即 `X.Y.Z` 的最后一位 `Z + 1`。** 即使增加功能，也不得自行升中号版本或大版本。此规则同样适用于 `0.x.y`。

| 用户用语 | 版本变化示例 | 处理方式 |
| --- | --- | --- |
| 小版本（patch） | `0.4.0 → 0.4.1`、`0.4.9 → 0.4.10` | 默认执行，无需再问版本级别 |
| 中号版本（minor） | `0.4.0 → 0.5.0` | 用户明确指定，或先说明原因和目标版本，得到同意后再改 |
| 大版本（major） | `0.4.0 → 1.0.0` | 同上 |

- 以 GitHub 最新正式发布的版本为基准。核对 Release、标签、草稿、当前提交和本地版本。未发布的候选包不构成新的基准，也不代表用户已同意跨版本。若正式版是 `0.4.0`，即使本地有未批准的 `0.5.0`，默认下一版仍为 `0.4.1`。
- 用户明确指定目标版本或级别时遵照执行，无需重复确认。仅说“升级”“发新版”或“增加功能”不表示同意升中号或大版本。若确需跨级，先询问，未获同意前不跨级改号、打包或发布。
- 同一候选版本修补、重试构建或中断续跑时沿用已确定的版本号。检查已有包、工作流和草稿，避免重复发布、覆盖产物或移动已发布标签。普通开发、测试或仅修改文档时无需改号。

## 升级与打包

从仓库根目录执行。先看 `git status -sb`，保留已有工作。发布流程以 [发布指南](docs/releasing.md)、[构建工作流](.github/workflows/release.yml) 和 [打包脚本](scripts/release/package.py) 为准。

1. 用 `gh release view --repo xue-chao/SkillDeck --json tagName,url` 核对最新正式版，用 `gh release list --repo xue-chao/SkillDeck` 检查草稿及其他版本。若无法联网，注明所用的已知基准和未核实项，正式发布前补查。
2. 确定版本后同步更新 `Cargo.toml` 的 `[package].version` 及 `Cargo.lock` 中 **仅 `skilldeck` 自身** 的版本，不批量升级依赖。清单用 `X.Y.Z`，标签和输出目录用 `vX.Y.Z`。必须重新编译，不能只改旧包文件名。
3. 准备稳定版 Rust、`rust-docs`、Python 3.11+ 和 OpenSSL 3。macOS 需要 Xcode Command Line Tools。Windows x64 使用 Developer PowerShell，确认 Windows SDK 的 `rc.exe` 可用。若本机使用仓库内的隔离 Rust 工具链，先在当前终端初始化环境。

```sh
if [ -x "$PWD/.local/cargo/bin/cargo" ] && [ -d "$PWD/.local/rustup" ]; then
    export CARGO_HOME="$PWD/.local/cargo"
    export RUSTUP_HOME="$PWD/.local/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
fi
```

4. 核对版号并运行测试。正式构建使用仓库内的 `scripts/release/update-public-key.hex`，避免继承临时测试公钥。以下为 macOS 命令，Windows 同平台构建按工作流使用 `python` 运行对应脚本。

```sh
unset SKILLDECK_UPDATE_PUBLIC_KEY
python3 -B scripts/release/release.py version
cargo fmt --all -- --check
cargo test --locked
python3 -B scripts/release/test_release.py
git diff --check
```

5. 测试通过后打包。缺少 Rust 标准库文档时执行 `rustup component add rust-docs`。输出到 `dist/vX.Y.Z/`。同名产物已存在时先核对并另行保留。依赖已缓存且需要离线构建时，可在当前终端设置 `CARGO_NET_OFFLINE=true`。

```sh
cargo build --release --locked --features slint/renderer-software
python3 -B scripts/release/package.py
```

6. 在 Apple Silicon Mac 上另打 Intel 包时，需要 Rosetta 和 Intel 目标。缺少目标时执行 `rustup target add x86_64-apple-darwin`。

```sh
cargo build --release --locked --target x86_64-apple-darwin --features slint/renderer-software
python3 -B scripts/release/package.py --intel
```

7. 打包脚本会解压核验版本、扫描和界面预览。涉及删除、修复、更新和回滚的测试使用临时 `SKILLDECK_HOME`、模拟项目及应用副本，保留真实技能和用户数据。记录测试结果、安装包路径及未验证的平台。

## 签名与 GitHub 发布

- **区分本地打包和对外发布。** 用户只要求打包时交付本地产物。用户已要求发布时，核对目标提交、版本和现有 Release 后继续，不重复请求同一授权。
- 三个平台使用同一提交。GitHub Actions 的 `SkillDeck release` 工作流在 `publish=false` 时只构建和试签，也可由 `package-vX.Y.Z` 分支触发。试签使用一次性密钥，不能分发。正式发布需备齐 Apple Silicon 和 Intel Mac 各一份 DMG 与 ZIP，以及一份 Windows x64 ZIP。
- 正式签名选用下列一种方式。托管方式仅在已配置 `skilldeck-release` 签名环境时使用，在已核对的 `main` 提交上运行工作流并开启 `publish`。本地方式将同一提交的五份最终安装包放入独立版本目录，沿用仓库外的原有 Ed25519 私钥。禁止把私钥写入仓库、日志或产物。缺少密钥时不得用新密钥或试签结果替代。

```sh
export SKILLDECK_UPDATE_PUBLIC_KEY="$(cat scripts/release/update-public-key.hex)"
folder="dist/v$(python3 -B scripts/release/release.py version)"
python3 -B scripts/release/release.py sign "$folder" --key "$HOME/.skilldeck-release/signing.pem"
python3 -B scripts/release/release.py verify "$folder"
```

- 本地签名后，将五份安装包、`SHA256SUMS.txt`、`SHA256SUMS.txt.sig` 上传到目标提交的 GitHub Release 草稿。用 [草稿检查脚本](scripts/release/check_draft.py) 对照目标提交、标签、七个文件名及每个文件的 SHA-256，通过后再设为最新正式版。中断时先检查原草稿及上传状态。不要混用重新构建的包和旧签名。
- 发布后复核 [最新正式版](https://github.com/xue-chao/SkillDeck/releases/latest) 的标签、下载地址和摘要。运行 `cargo test --locked live_github_release -- --ignored --nocapture`。用上一正式版的隔离副本测试「检查 SkillDeck 更新 → 下载并验证新版 → 升级并重启」，检查版本、数据保留及失败回滚。应用内升级使用对应平台的 ZIP，保留校验清单和签名验证。
