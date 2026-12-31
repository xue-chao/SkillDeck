# 怎样知道一个 Skill 是否值得保留

## 日常看触发轮次

用 Agent 自己报告的技能事件，按同一会话、轮次、技能名、范围、插件去重。看最近 30 或 90 天有多少轮触发、覆盖多少个会话，分别看显式和隐式触发。一次请求中即使有三条重复通知，也只有一个触发轮次。三次独立调用若都发生在同一轮，这个指标也只计一轮。

它能回答「有多少轮用到了这个技能的加载机制」。是否遵循技能指令、任务是否成功，需要看独立的执行回执或结果。隐式事件可能来自 Codex 对命令的识别。缺少路径时，相同范围、相同插件下的同名副本不能分开。不要用这个数字自动删除文件。

## 在 Codex CLI 里用

这是独立的本地工具，依赖 Python 3.10+ 和支持该事件的 Codex CLI。它不需要修改 SkillDeck 或 Agent 的配置文件。打开终端，在希望 Codex 工作的目录运行下面的命令。将脚本路径替换成下载后的位置也可以。

```sh
python3 /path/to/SkillDeck/scripts/skill_meter.py start
```

它会启动一个新的交互式 Codex CLI。正常使用后退出，终端显示汇总。想先确认采集通路，可在新会话中明确点名一个已安装的无副作用技能，做一个普通任务，退出后核对是否出现显式触发。点名验证只用于检查采集，不能算自动命中。正常使用 Codex 仍按自己的账户计费。

macOS 压缩包也随附采集脚本。把应用放入「应用程序」后，可以直接运行以下命令。

```sh
python3 /Applications/SkillDeck.app/Contents/Resources/skill_meter.py start
```

在 SkillDeck 中选择「接入统计」下的 Codex 原生模式，再点击扫描同步。

查看记录不需要启动 Agent。时间范围可选 7、30 和 90 天，按本地日期含今天计算。

```sh
python3 /path/to/SkillDeck/scripts/skill_meter.py report --days 30
```

- 只覆盖从这个入口启动且成功上报的 CLI 会话。不会读取历史对话，不会接管已经打开的桌面端、IDE 或其他终端。统计单独保存，在 v0.2.0 的「接入统计」选择原生模式后点击扫描目录同步，和旧日志估算分开显示。
- 监听地址仅限本机 127.0.0.1，使用系统分配的临时端口和随机路径。当前进程的 OpenTelemetry 日志目的地会临时切换，退出后接收器关闭。若已有单位要求的日志导出，请先沿用单位的收集器，不要用本启动器替换。
- Codex 导出的整批事件在内存中过滤，可能包含工具数据。启动参数关闭提示词、回答和审批理由的文本导出。本工具仅保留技能名称、插件、范围、触发标记、时间及会话和轮次标识的摘要，存放在 `~/.skilldeck/codex-activations.sqlite3`。不另存原始事件，不向外转发。
- 没有事件不代表没使用。退出前丢失的批次、离线、旧客户端、事件过大或被策略禁止都可能造成漏计。程序会提示没有收到日志或遇到异常。此时请将结果视为未知。

## 单独测自动召回率

先为每个技能写出适用边界，并在看到触发结果前标注任务。不要从「已经命中过的日志」反选样本，否则会漏掉本应使用却没有触发的任务。

1. 选择真实工作中的不同任务，既包含应当使用该技能的任务，也包含容易混淆但不应使用的任务。先记录任务编号、技能名称和预期。保持客户端、模型、版本、权限和可用技能集合一致。
2. 每个任务用新会话，保持任务自然，不在指令里点名目标技能。确认技能确实可用且采集通路健康。逐个核对该任务的技能事件和实际操作记录。观察不全或同名无法归属的标记为未知。
3. 复制 [标注样例](skill-cases.example.csv)，用自己的记录替换全部样例。每个任务和技能的组合只记一行。不同 Agent、版本、模型分别放在不同 CSV。
4. 在项目目录运行 `python3 scripts/skill_meter.py score 你的文件.csv`。示例只演示公式，不代表实测结果。

| 字段 | 填写方法 |
| --- | --- |
| task | 匿名任务编号，无需对话正文 |
| skill | 明确的技能标识，同名不同来源请区分 |
| expected | 预先判断应触发填 yes，不应触发填 no |
| outcome | 有经核实的自主触发填 auto。完整观察后确认未自动触发填 none。用户点名填 manual。证据不足、权限不足、仅看到读文件、链路中断填 unknown |

手动和未知样本单列排除，分母为零显示未知。未知很多时暂不比较技能优劣。重复使用同一任务做稳定性检查时请分开报告各次结果。

- 自动召回率 = 应触发且自动命中的任务数 ÷ 可判定的应触发任务数。
- 自动触发精确率 = 应触发且自动命中的任务数 ÷ 可判定的自动触发任务数。
- 误触发率 = 不应触发却自动命中的任务数 ÷ 可判定的不应触发任务数。

例如有 100 个会话，其中只有 5 个任务需要某项技能，5 个都自动触发。会话覆盖率只有 5%，这 5 个任务的自动召回率却是 100%。低频技能可能非常可靠。

## 各客户端的接入依据

| 客户端 | 可信度及限制 |
| --- | --- |
| Codex CLI 0.167.0 | 已实现接收 [codex.skill_invocation](https://github.com/openai/codex/blob/rust-v0.167.0/codex-rs/otel/src/skill_invocation.rs)。看 [显式及隐式触发逻辑](https://github.com/openai/codex/blob/rust-v0.167.0/codex-rs/core/src/skills.rs) 和 [隐式命令匹配](https://github.com/openai/codex/blob/rust-v0.167.0/codex-rs/ext/skills/src/invocation.rs)。选择 [OpenTelemetry 日志导出](https://developers.openai.com/codex/config-advanced/) 的 HTTP JSON 模式。 |
| Claude Code | 新版有 [claude_code.skill_activated](https://code.claude.com/docs/en/monitoring-usage#skill-activated-event)。[2.1.126 更新](https://code.claude.com/docs/en/changelog#2-1-126) 增加斜杠命令覆盖和来源区分。自定义技能名可能被隐藏，不能将占位符归到某一个技能。旧版本优先用 [PostToolUse](https://code.claude.com/docs/en/hooks#posttooluse) 配对工具 ID，排除失败及拒绝，并标注未覆盖的手动入口。 |
| Qoder | [官方使用统计示例](https://docs.qoder.com/zh/extensions/hooks) 按 Stop 事件分析 Transcript。需区分 slash_command 与 Skill 工具请求，按工具 ID 关联结果，避免反复累计整个会话。 |
| 千问办公、豆包、WorkBuddy | [千问办公企业 Hook](https://help.aliyun.com/zh/qwenwork/hooks-integration)、[豆包个人插件 Hook](https://open.doubao.com/document/plugin-docs-center/04-hooks/integration-and-development-spec)、[WorkBuddy 插件](https://www.codebuddy.cn/docs/workbuddy/From-Beginner-to-Expert-Guide/Function-Description/Plug-In) 提供接入线索。未核实各版本都能准确识别具体技能及其触发来源，暂记未知。 |

此工具只为 Codex CLI 提供采集入口。其他客户端为调研结论。CSV 标注评分可独立用于任意客户端。
