# SkillDeck

用一个本地桌面窗口管理多个 Agent 的技能。Rust 负责扫描与文件操作，Slint 绘制界面，SQLite 保存本地设置、回收站索引和已导入的统计数据。

![SkillDeck 深色列表，使用隔离测试数据](docs/library.png)

截图中的 35 份技能与会话均为测试样本。首次启动不会自动读取会话日志。

## 使用

- 选择左侧来源，或搜索技能名、Agent 名。支持千问办公、WorkBuddy、豆包工作、QoderWork、QClaw、Codex、Qoder、Claude Code、Cursor、TRAE 等。完整目录规则见 [catalog.rs](src/catalog.rs)。
- 点击「添加目录」关联任意技能根目录，例如项目的 `.agents/skills`。目录内的每个技能应为 `名称/SKILL.md`。未发现豆包工作安装目录时，可手动关联本地配置中的 `.user_skills`。
- 点击「接入统计」导入本地使用记录。之后使用「扫描目录」同步。内置导入器识别部分 Codex 和 Claude Code 日志，其他 Agent 可使用 [标准事件文件](docs/usage.md)。没有适用会话时显示「未知」。
- 按 7、30、90 天查看调用、会话召回率和趋势。一次会话调用三次，会累计三次调用、一次会话命中。共享技能按实际文件统计，切换来源只筛选安装位置。
- 点击技能，再选安装位置，可以定位目录、移除或选择本地新版。移除链接只断开该引用。更新共享源前请检查所有引用。
- 在「设置与数据」选择本地更新库。更新库与安装目录分开存放，保持相同的技能子目录名。两个 `SKILL.md` 文件都需在开头的 `---` 区块内声明数字版本（如 `version: 1.2.3`）。其他版本可手动更新。
- 「回收站」保留更新前的版本和已移除技能。还原不会覆盖现有文件。要回退版本，请先将当前版本移入回收站，再还原旧版。

## 本地构建

安装稳定版 Rust 与系统构建工具。macOS 需 Xcode Command Line Tools，Windows 使用 MSVC 工具链，Linux 需原生窗口、图形及字体库。不同系统请参照 [Slint 平台依赖](https://docs.slint.dev/latest/docs/slint/guide/platforms/desktop/)。

```sh
cargo test --locked
cargo run --locked --release
```

macOS 在 `cargo build --release --locked` 后运行 `bash scripts/bundle-macos.sh`，生成 `dist/SkillDeck.app` 和 `dist/SkillDeck-macOS.zip`。脚本采用本机临时签名，不包含 Apple 开发者签名或公证。

## 数据范围

`skilldeck --scan` 输出目录统计。显式执行 `skilldeck --sync` 会启用统计并导入本机日志。默认数据库在系统本地应用数据目录下的 `SkillDeck/skilldeck.sqlite3`。可用 `SKILLDECK_HOME` 指定隔离的测试主目录，同时重定向扫描、日志读取和数据库。

应用不依赖外部服务。文件操作的备份位于原目录旁的隐藏路径 `.skilldeck-backup-*`，请保留这些备份和数据库。来源目录存在只说明发现了对应文件夹，不代表已安装对应软件。
