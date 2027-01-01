## SkillDeck 现在可以检查和安装新版了

- 在「设置与数据」中点「检查 SkillDeck 更新」，查看最新正式版和更新说明。也可以开启每天一次的后台检查，有新版时侧栏会提示。
- SkillDeck 会为当前系统和架构选择安装包。选择「下载并验证新版」后，应用先验证发布签名和文件摘要，再由你确认是否升级并重启。
- 新版未能正常启动时，升级器会尝试恢复旧版。无法原地升级时，仍可通过浏览器下载。应用更新和技能的本地更新库互相独立。

## 选择安装包

| 电脑 | 下载 |
| --- | --- |
| Apple Silicon Mac（M 系列） | [DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.0/SkillDeck-0.4.0-macOS-Apple-Silicon-arm64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.0/SkillDeck-0.4.0-macOS-Apple-Silicon-arm64.zip) |
| Intel Mac | [DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.0/SkillDeck-0.4.0-macOS-Intel-x64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.0/SkillDeck-0.4.0-macOS-Intel-x64.zip) |
| Windows x64（Intel 或 AMD） | [便携版 ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.0/SkillDeck-0.4.0-Windows-x64.zip) |

**从 v0.3.1 或更早版本升级**，请先退出旧版，手动安装一次 v0.4.0。Mac 用户打开 DMG，将 SkillDeck 拖入「应用程序」。Windows 用户完整解压 ZIP，再运行 SkillDeck.exe。以后即可在应用内检查更新。

自动检查默认关闭。检查更新不会上传技能文件、目录或使用记录。

本次发布附带 SHA256SUMS.txt 和 Ed25519 签名 SHA256SUMS.txt.sig。可参照[发布指南](https://github.com/xue-chao/SkillDeck/blob/v0.4.0/docs/releasing.md)核验。安装包未使用操作系统开发者证书签名，Mac 版未公证，首次启动可能出现系统提示。
