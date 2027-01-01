# <img src="ui/SkillDeck-Cat.png" width="42" alt="技能喵"> SkillDeck

[下载最新版本（Apple Silicon、Intel Mac、Windows x64）](https://github.com/xue-chao/SkillDeck/releases/latest)

用一个本地桌面窗口管理多个 Agent 的技能。Rust 负责扫描与文件操作，Slint 绘制界面，SQLite 保存本地设置、回收站索引和已导入的统计数据。

![SkillDeck 深色列表，使用隔离测试数据](docs/library.png)

截图中的 35 份技能与会话均为测试样本。首次启动不会自动读取会话日志。

## 使用

- 选择左侧来源，或搜索技能名、Agent 名。支持千问办公、WorkBuddy、豆包工作、QoderWork、QClaw、Codex、Qoder、Claude Code、Cursor、TRAE 等。完整目录规则见 [catalog.rs](src/catalog.rs)。
- 点击「添加目录」关联任意技能根目录，例如项目的 `.agents/skills`。目录内的每个技能应为 `名称/SKILL.md`。未发现豆包工作安装目录时，可手动关联本地配置中的 `.user_skills`。
- 「关系图谱」默认在一张图上显示扫描到的全部安装和技能引用。绿色圆点代表技能，金色菱形代表来源或实体目录。同一路径兼作来源和存储目录时合并为一个菱形。绿线表示直接安装，蓝色虚线表示软链接，金线补充标出另一个存储目录，紫色箭头从引用者指向被引用的技能。未找到跨目录关系的节点群会独立显示。
- 滚轮在指针位置缩放，放大后拖动画布。搜索会在当前图中定位节点，点击「下一处」切换匹配项。悬停可查看名称，点击节点会自动缩放到全部相邻节点并列出连线。点击右侧列表继续追踪，点击「回到全图」取消聚焦。全景缩小时只显示部分名称，所有连线和节点仍保留。多条同起点、同终点的安装线可能重叠，点选技能后可查看各安装路径。
- 在图谱左侧选择 Agent，可在安装图连续滚动查看此来源的全部技能。左侧蓝色虚线代表软链接，绿色实线代表直接安装。每份技能只在中间出现一次，右边对应实体目录。连接集合完全相同的多个来源可能合并显示，点击可展开。点击技能可追溯全部入口并跳转至引用它的技能。多处安装按全库统计，底部入口数按当前筛选统计。不同路径的硬链接不合并。
- 技能引用依据每份 SKILL.md 前 256 KiB 内的明确路径、同级资源路径、可唯一匹配的 $名称和行内代码中的 /技能命令。文本中的示例也可能被识别，动态调用可能缺失。此图不代表运行记录。
- 自动检查常见 Agent 目录、Codex 内置、Codex 和 Claude 插件缓存、用户目录下的 skills、.skills、agent-skills、AgentSkills、.config/skills 以及 code、Projects、Developer、workspace、repos、Documents/GitHub、Documents/Projects、src、dev。项目发现最多 7 层、8000 个目录，跳过构建目录及无关隐藏目录。可用「添加目录」指定额外仓库或单个技能，递归检查最多 16 层、每个根目录最多 12000 个目录。扫描提示见设置。
- 用 `--map` 直接打开全景图，`--map --locate=Cursor` 在图中定位节点，`--map --source=Cursor` 查看 Cursor 安装图，也可追加 `--skill=general-video` 查看全部关联。
- 「能力分布」按名称和 SKILL.md 前 4 KiB 中的 description 推断一个主类别，结果供筛选参考。默认不调用在线模型。
- 「接入统计」可以选择 [Codex 原生触发](docs/skill-meter.md) 或 [历史日志估算](docs/usage.md)，两者单独查看。启动采集入口后在应用中扫描同步。原生模式只统计可匹配的用户技能，项目、插件和同名歧义保持未知。
- 选中技能后点击「标注任务」可记录每次独立判断，计算累计自动召回率、精确率并撤销上一项。标注按实体路径累计，不随时间范围切换。日志估算中的会话覆盖率仅表示用过该技能的会话占比。

![关系图谱样例](docs/map.png)

## 移除技能、修复链接和清理项目

- 在技能库的列表或卡片上直接点「移除链接」或「删除技能」。前者保留源文件，后者会将整个技能目录移入回收站。多条链接可点「选择移除」，再指定安装位置。仍被其他已发现入口引用的原件受保护。点击技能详情中的安装位置可定位目录或更新。
- 「链接与清理」旁的数字是扫描到的失效链接数。点记录可查看链接路径与原目标。修复会查找本地同名技能目录，包括 `<技能包>/skills/<名称>/SKILL.md`。多个候选需要手动选择，批量修复仅处理唯一匹配项。确认前请核对新目标，同名并不保证内容相同。
- 从「来源管理 → 查找清理」或「链接与清理 → 按 Agent 查找」选择软件。「全部链接」可批量移除该 Agent 在用户目录和项目中的技能链接。「项目痕迹」只处理项目内的技能链接及已识别的专属规则和配置，例如 Cursor 的 `.cursor/rules/*.mdc` 和 `.cursor/settings.json`。各软件支持的路径见 [项目扫描规则](src/project_traces.rs)。没有专属规则匹配的 Agent 只查找技能链接。
- 默认搜索 `~/code`、`~/Projects`、`~/Developer` 等 [常用目录](src/catalog.rs)，最多遍历 7 层、8,000 个目录。可用「选择项目」限定到含 `.git` 的单个目录及其子目录。项目清理不会改写业务源码、共享的 `AGENTS.md` 或 Git 历史。专属配置和规则可能受 Git 跟踪，移走后可通过 `git status` 检查变更。
- 搜索可缩小处理范围。批量操作涵盖当前筛选的所有页，确认前显示路径清单。点击取消不执行。若部分操作失败，会列出失败路径。可在「回收站」逐项还原，撤销修复会恢复原来的链接。若原位置已被其他文件占用，或回收站和文件不在同一磁盘，则停止该项操作。
- 可用 `skilldeck --cleanup` 打开失效链接列表，或用 `skilldeck --cleanup --source=Cursor` 查看指定 Agent。这些命令只打开界面。
- 在「设置与数据」选择本地更新库。更新库与安装目录分开存放，保持相同的技能子目录名。两个 `SKILL.md` 文件都需在开头的 `---` 区块内声明数字版本（如 `version: 1.2.3`）。其他版本可手动更新。
- 「回收站」保留更新前的版本和已移除技能。还原不会覆盖现有文件。要回退版本，请先将当前版本移入回收站，再还原旧版。

## 更新 SkillDeck

打开「设置与数据」，选择「检查 SkillDeck 更新」。也可以用 `skilldeck --updates` 直接打开更新面板，或用 `skilldeck --version` 查看版本号。这里更新的是桌面应用，技能文件仍由本地更新库管理。

- 检查使用 [GitHub 最新正式版](https://github.com/xue-chao/SkillDeck/releases/latest)，跳过草稿、预发布和低版本。可选的自动检查默认关闭，开启后应用运行期间每 24 小时最多自动检查一次。有新版时侧栏显示提示，不会自动下载或重启。
- 手动下载会在浏览器中打开匹配当前运行架构的安装包。Mac 退出应用后从 DMG 拖入「应用程序」。Windows 退出后完整解压 ZIP。切换架构请到发布页自行选包。
- 已内置发布公钥的正式构建遇到适用的签名更新时，可选「下载并验证新版」，通过验证后再选「升级并重启」。下载时可取消。若新版未能启动，升级器会尝试恢复原应用。请先关闭其他实例。只读卷、非标准安装位置和未配置公钥的构建请手动升级。
- v0.3.1 和更早版本需先手动安装带升级功能的版本。构建及签名见 [发布指南](docs/releasing.md)。

## 本地构建

安装稳定版 Rust 与系统构建工具。macOS 需 Xcode Command Line Tools，Windows 使用 MSVC 工具链和 Windows SDK，请从 Developer PowerShell 构建，确保 rc.exe 在 PATH 中或设置 RC 指向它，Linux 需原生窗口、图形及字体库。不同系统请参照 [Slint 平台依赖](https://docs.slint.dev/latest/docs/slint/guide/platforms/desktop/)。

```sh
cargo test --locked
cargo run --locked --release
```

macOS 在 `cargo build --release --locked` 后运行 `bash scripts/bundle-macos.sh`，生成 `dist/SkillDeck.app` 和 `dist/SkillDeck-macOS.zip`。脚本采用本机临时签名，不包含 Apple 开发者签名或公证。

## 数据范围

`skilldeck --scan` 输出目录统计。显式执行 `skilldeck --sync` 会启用统计并导入本机日志。默认数据库在系统本地应用数据目录下的 `SkillDeck/skilldeck.sqlite3`。可用 `SKILLDECK_HOME` 指定隔离的测试主目录，同时重定向扫描、日志读取和数据库。

技能管理和统计可离线使用。检查更新时应用访问 GitHub 的公开 Release 接口，下载时访问 GitHub 发布文件服务。请求包含应用版本，不附带技能、目录或使用记录。移除、清理和修复产生的备份保存在数据库同级的 `.trash` 内，技能更新和旧版本备份仍位于原目录旁的隐藏路径 `.skilldeck-backup-*`。请保留这些备份和数据库。来源目录存在只说明发现了对应文件夹，不代表已安装对应软件。
