# SkillDeck 应用升级与版本检测计划

用户在「设置与数据」查看当前版本，手动检查 GitHub 最新正式版，也可开启后台检查。发现新版后，用户可以直接下载适配本机的安装包。支持应用内升级的版本还提供「升级并重启」，安装失败时恢复旧版。技能目录、本地更新库和回收站保持原样。

## v0.4.0 本地实施记录

U1 至 U4 的代码和发布脚本已落地。下文保留原规划与完整验收清单，未勾选的整项不能视为已验收。操作说明见 [README](../README.md) 和 [发布指南](releasing.md)。

| 验证范围 | 结果 |
| --- | --- |
| Rust | 43 项离线测试通过。联网测试另行运行，成功读取 v0.3.1 的 GitHub Release 和校验清单。 |
| 发布工具 | 7 项测试通过，包含篡改拒绝、平台检查、草稿摘要检查和试签隔离。 |
| Mac | 两种架构均生成 ZIP 和 DMG。Apple Silicon 本机与 Rosetta 下的 Intel 包均通过版本、扫描和图谱窗口预览。 |
| 升级和回滚 | Apple Silicon 上用隔离的 0.3.9 测试副本、模拟的 Release 响应与临时密钥验证。通过界面命令升级到本地 0.4.0，另一次故意让新版报告错误版本，成功恢复旧程序。两次均检查了窗口、数据库设置及样例技能。 |

待验证项包括 Windows 原生运行、Intel 真机升级、性能基线对比和两次正式发行之间的完整升级。早期本地预览包未内置生产公钥。正式构建从仓库中读取固定公钥。

## 实施顺序

以下编号用于规划，尚未创建 PR。建议按 U1、U2、U3、U4 的顺序合入。U3 可从 main 独立起步。U2 和 U4 顺序修改同一个窗口，避免同时改动。U1、U2、U4 的交互在合入前由产品负责人看过实机演示。U3 单独审核发布权限和密钥管理。

| 编号 | 前置 | 交付 | 允许修改的文件 |
| --- | --- | --- | --- |
| U1 | main | 手动检查和分平台直达下载 | Cargo.toml、Cargo.lock、src/app_update.rs、src/main.rs、README.md |
| U2 | U1 | 可选后台检测和轻提示 | src/main.rs、src/app_update.rs、ui/main.slint、README.md |
| U3 | main，可与 U1 并行 | 生成并验证签名的发布包 | scripts/bundle-macos.sh、新增 scripts/release/、docs/releasing.md、.github/workflows/release.yml |
| U4 | U2 和 U3 | 校验、替换、重启及回滚 | Cargo.toml、Cargo.lock、src/main.rs、src/app_update.rs、新增 src/app_update/、ui/main.slint、README.md、scripts/release/、.github/workflows/release.yml |

**发布安排**　U1 和 U2 可先发布，使用浏览器下载，由用户安装。U3 和 U4 完成后，首个带升级器和可信公钥的版本仍需手动安装一次。下一次发布签名新版，才能从已安装的升级器完成应用内升级。已发布的 v0.3.1 没有检查入口，无法自行发现后续版本。无需单独部署版本服务。

## 依据与选择

2027-01-01 核对 main 的 `9d22e7b`、[最新正式版接口](https://api.github.com/repos/xue-chao/SkillDeck/releases/latest) 和 [v0.3.1 发布页](https://github.com/xue-chao/SkillDeck/releases/tag/v0.3.1)。本地 Cargo 版本和线上版本均为 0.3.1。用本地 `dist/v0.3.1` 的文件比对 GitHub 返回的摘要，五个安装包和校验文件全部匹配。三个 ZIP 的 CRC 检查通过。Apple Silicon ZIP 的 HEAD 请求经 GitHub 资产域名跳转后返回 200。本次未从线上重新下载完整安装包，应用内升级器尚未实现。

按平台关键词筛选时，每种 Mac 都命中两个文件。按完整文件名筛选，每个平台只有一个适用 ZIP。以下文件名均以 `SkillDeck-{版本}-` 开头，版本不含标签前缀 v。只用文件名做匹配，下载地址取同一条资产的 `browser_download_url`。

| 当前运行目标 | 浏览器下载 | 应用内升级 | 校验解压结果 |
| --- | --- | --- | --- |
| macOS aarch64 | macOS-Apple-Silicon-arm64.dmg | macOS-Apple-Silicon-arm64.zip | SkillDeck.app/Contents/MacOS/SkillDeck |
| macOS x86_64 | macOS-Intel-x64.dmg | macOS-Intel-x64.zip | SkillDeck.app/Contents/MacOS/SkillDeck |
| Windows x86_64 | Windows-x64.zip | Windows-x64.zip | SkillDeck/SkillDeck.exe |

默认延续当前二进制的架构，Rosetta 下的 Intel 版继续取 Intel 包。切换架构由用户在[最新发布页](https://github.com/xue-chao/SkillDeck/releases/latest)手动选择。其他目标、缺包或重名时提示原因并提供发布页，禁止猜测地址或选择列表首项。

现有 `src/main.rs` 的 `Settings.updates`、`Desktop.upgrades` 和 `read_version` 处理本地 SKILL.md。保留这条路径和 `src/manage.rs` 的备份逻辑。应用升级独立放到 `app_update`，只复用窗口、设置存储和异步通知机制。浏览器方案可以直接使用现有发行包。直接替换程序还需要验证发布者、解决文件占用和恢复失败安装。两条路径共用一次检查结果。

## U1 手动检查与直达下载

- [ ] 从 main 开始，仅修改表中 U1 文件。先写离线用例，再添加实现。运行时依赖采用 SemVer 解析、带 TLS 的阻塞 HTTP 客户端和系统浏览器启动库。阻塞调用只在工作线程运行。
- [ ] 在 `Desktop::settings` 当前版本所在的弹窗中提供「检查 SkillDeck 更新」。沿用 `dialog` 和 `Action`，命令使用 `app-check`、`app-download`、`app-release`。保留原有「选择本地更新库」入口。
- [ ] 匿名 GET 固定的 [GitHub Releases Latest API](https://docs.github.com/en/rest/releases/releases#get-the-latest-release)。设置 User-Agent 和 JSON Accept，整体超时建议 10 秒，响应上限 1 MiB。只发送必要 HTTP 请求头，不附带扫描内容、技能名称、文件路径、日志或账号令牌。
- [ ] 在网络入口解析 `tag_name`、`draft`、`prerelease`、`body` 和 `assets`。纯函数 `evaluate(current, target, release)` 返回 `Current`、`LocalAhead` 或 `Available(Offer)`。Offer 保存版本、纯文本摘要、手动下载包和升级包的匹配结果。过滤草稿和预发布，去掉可选的前导 v，按 SemVer 优先级比较，忽略构建元数据。只允许升级到严格更高的稳定版。解析失败显示「无法判断版本」。
- [ ] 仅接受状态为 uploaded 且大小为正的唯一匹配项。按 URL 结构校验 HTTPS、github.com、仓库、标签和文件名。拒绝凭据、异常端口及路径。只展示截断的纯文本更新说明，忽略正文中的下载链接。按钮显示目标版本、平台和格式。用浏览器打开确认过的 URL，另提供「查看发布页」。手动安装说明明确写出 Mac 拖入应用程序、Windows 退出并完整解压。打开浏览器后不显示升级成功。
- [ ] `Desktop` 持有唯一的 `AppUpdateState`。检查期间从 Idle 进入 Checking，再进入 Ready 或 Failed。工作线程通过独立通道及 `upgrade_in_event_loop` 返回结果，沿用 `Desktop::import` 的模式。不要占用统计导入的 `result` 通道或技能操作的 `pending`。合并重复点击。关闭窗口后丢弃回调，关闭弹窗后仅更新状态，不覆盖其他弹窗。
- [ ] 网络失败、限流、无正式版和无适配包分别显示原因。提供重试和固定发布页。限流遵守服务端重试时间。README 说明只有检查和下载需要联网，核心功能可离线使用。

**验收**

- [ ] 单测覆盖 0.9.9 到 0.10.0、同版、本地更高、构建元数据、预发布、非法标签、错误来源、三种目标、缺包和重名。模拟超时、403、404、429、无效 JSON 和重复点击。
- [ ] 实机用隔离的 `SKILLDECK_HOME` 检查同版本，看到「已是最新版本」。用低版本测试构建访问同一真实接口，点击下载，核对浏览器收到的文件名、格式和摘要。断网仍能操作图谱、搜索和本地技能更新。提交演示供审核。
- [ ] 性能先在 main 使用相同测试数据录制搜索输入到列表重绘的延迟，再在检查请求延迟 10 秒时重复 30 次。用录屏逐帧统计，P95 比基线增加超过 50 毫秒即失败。一次连续点击只发一个检查请求。

## U2 可选后台检查

- [ ] 基于 U1，仅修改 U2 文件。给 `Settings` 增加自动检查开关、上次尝试时间、限流截止时间和最近发现的新版版本号。沿用 SQLite 的 `preferences` JSON 和 `serde(default)`，旧配置缺字段时关闭检查。首版建议默认关闭，保留现有用户的离线体验。
- [ ] 用户开启后执行一次检查。此后在图形窗口首帧显示后延迟检查，长期开启时用 Slint 定时器复用同一个入口。自动检查间隔至少 24 小时，记录尝试时间以免失败后反复请求。手动检查可跳过日间隔，仍遵守限流。关闭开关取消后续调度。排除 `--scan`、`--sync` 和 `SKILLDECK_PREVIEW`。
- [ ] 在 `ui/main.slint` 的「设置与数据」入口旁显示「有新版」。重启后可用缓存版本号恢复提示，已升级或复查无新版时清除提示。点击后显示当前版本、目标版本、更新摘要、下载和稍后操作。若只有缓存版本号，先复查再显示下载按钮。后台错误仅在设置中显示，不主动打开弹窗。保存配置时只写当前界面线程持有的设置。

**验收**

- [ ] 单测读取旧配置，验证收藏、统计和本地更新库不变。用可控时钟验证 24 小时边界、时间回拨、限流、手动与自动并发和关闭开关。
- [ ] 实机首次启动零请求。打开开关后收到新版提示，重开应用当天不重复请求。让检查在「移除技能」确认框显示期间完成，原确认框和待处理对象不变。演示深浅色、窄窗口和离线状态供审核。
- [ ] 性能用同一机器和隔离目录录制启动至首帧，先测 main，再测开启检查的构建，各运行 20 次。中位耗时增加超过 100 毫秒即失败。关闭检查时自动联网次数必须为零。

## U3 统一打包并签署校验文件

- [ ] 从 main 独立开始，仅修改 U3 文件。现有 `scripts/bundle-macos.sh` 生成通用名 ZIP，构建号固定为 5。另一个分支的 [Windows 发布工作流](https://github.com/xue-chao/SkillDeck/blob/c311f6e706666098344672cf075b0d57bbbfbf04/.github/workflows/windows.yml) 在 push 时发布，写死了标签、文件名和提交。以它为参考，在 main 建立显式触发的发布流程。不要直接推送旧打包分支。
- [ ] 从 Cargo.toml 获取版本，核对标签与目标提交。使用同一提交构建两个 Mac 架构和 Windows x64。保留现有图标、资源、许可说明和 Windows 冒烟检查。校验 Mac 包标识、短版本和递增构建号。分别核对压缩包根目录、二进制架构、五个文件名与摘要。
- [ ] 继续生成 `SHA256SUMS.txt`，使用成熟的签名工具对原始文件做分离签名，增加 `SHA256SUMS.txt.sig`。固定签名格式、验签库和公钥轮换步骤。私钥由发布负责人离线保管，或放在受保护且需批准的签名环境。客户端只内置公钥。明确区分升级签名和操作系统签名、公证。
- [ ] 默认运行仅构建和验签。正式发布时先上传到草稿，核验五个包、清单和签名齐全后再标为最新正式版。写权限仅给发布步骤。仅在新流程通过后停用旧路径。保留手动下载入口。

**验收**

- [ ] 单测模拟缺包、混入其他版本、重复清单条目、错架构、替换 ZIP 和修改清单。任一异常阻止发布。参考 [TUF 更新安全风险](https://theupdateframework.io/docs/security/) 设计篡改、混包和降级用例。
- [ ] 对同一候选提交做一次完整试打包，不创建公开 Release。分别解包运行三个目标，在隔离目录执行 `--scan` 和窗口预览。独立验签通过后篡改一个字节必须失败。记录产物和审核结果。
- [ ] 性能先对 main 构建的相同包执行三轮摘要生成，用计时命令记录中位耗时。再测生成、签名和验签，排除人工审批等待。相同机器新增本地处理时间超过 10 秒即失败。

## U4 应用内升级、重启与恢复

- [ ] 等 U2 和 U3 通过后，仅修改 U4 文件。先做隔离安装原型，验证 macOS 两种架构和 Windows x64 上的退出、替换和重启。在通过的平台开放「升级并重启」。其他情况保留 U1 下载入口。
- [ ] 在 Ready 之后增加 Downloading、Verifying、Staged、Installing 和恢复结果。用户点击才下载。进度可取消，取消后清理临时文件。操作前重新检查 latest。若版本或资产变化，更新说明并重新征求确认。单次操作始终使用同一 Release 的清单、签名和 ZIP。
- [ ] 使用内置公钥先验签清单，再按精确文件名核对版本和架构。流式下载到私有临时目录，限制重定向次数、HTTPS 目标域名、传输大小、超时及解压总量。校验长度与 SHA-256。若 API 提供 digest，也要求一致。拒绝越界路径、符号链接、异常根目录和重复条目。校验失败立即终止，不能运行下载内容。
- [ ] 仅处理可写、明确属于 SkillDeck 的安装。Mac 替换完整的 SkillDeck.app，检查包标识、版本和架构。Windows 便携包按发行文件清单更新，保留同目录用户文件。只读卷、DMG 运行、非标准布局、其他实例占用或权限不足时提示手动安装。不请求提权，不绕过系统安全检查。
- [ ] 用户确认重启后由当前版本的独立辅助进程等待主进程退出。在同一卷暂存，先备份，写入可恢复的事务记录，再替换。Windows 辅助进程在安装目录外运行。限定可写目标，禁止接受任意外部替换路径。重新启动后由新版完成窗口和数据库初始化，再回报目标版本。成功后清理备份。超时或替换失败时还原旧版并提示原因。进程中断后依据事务记录恢复。数据格式有不兼容迁移时暂停应用内升级，先验证回退兼容性。

**验收**

- [ ] 单测和文件系统集成测试覆盖清单缺失、伪造签名、错包、磁盘不足、取消、写入中断、文件占用、重复启动、超时和旧版恢复。没有签名的历史版本只能手动下载。
- [ ] 用两个测试签名版本和隔离安装目录，在三种目标上分别演示升级和故障回滚。重启后从新进程读取版本，核对收藏、关联目录、技能内容、统计和回收站记录。Windows 再检查旁置用户文件。保留前后截图与回滚日志供审核。正式上线后用两次真实发行验证完整链路。
- [ ] 性能先在各平台用相同隔离数据测 main 正常启动到首帧的中位耗时。预先下载好包，再计时退出至新版首帧。各运行 5 次，中位耗时超过基线 5 秒即失败。网络耗时单列。

## 记录与复核

以上性能阈值是建议验收标准，实施时测量基线。每个 PR 先运行 `cargo test --locked`，再记录单测、实机和性能证据，全部通过后勾选对应项目。用临时目录设置 `SKILLDECK_HOME`，不要替换日常使用的程序或测试真实用户数据。

规划时在 Apple Silicon Mac 运行 `cargo test --locked --offline --quiet`，现有 24 项测试通过。用下面的只读命令可复查当前发布资产，历史版本以固定标签为准。

```sh
curl -fsSL https://api.github.com/repos/xue-chao/SkillDeck/releases/latest |
	jq '{tag_name, draft, prerelease, assets: [.assets[] | {name, state, size, digest, browser_download_url}]}'
git show origin/package-windows-020:.github/workflows/windows.yml
(cd dist/v0.3.1 && shasum -a 256 -c SHA256SUMS.txt)
```
