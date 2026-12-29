# AigisType

**Windows 与 macOS 一对一消息加密** · [v0.4.4-beta 预发布版](https://github.com/KennethXu05/AigisType/releases/tag/v0.4.4-beta)

双方可以使用不同系统。各自在本机创建身份、交换配对文件，再通过常用聊天软件发送密文。无需注册 AigisType 账号或搭建服务器。

| 系统 | 下载 | 运行方式 |
| --- | --- | --- |
| Windows 11 x64 | [Windows 安装版 EXE](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/AigisType-v0.4.4-beta-Windows-x64-Setup.exe) | 安装到当前用户，从开始菜单启动 |
| Windows 11 x64 | [Windows 便携版 ZIP](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/AigisType-v0.4.4-preview-Windows-x64-portable.zip) | 完整解压到可写目录，运行 `AigisType.exe` |
| macOS 15+ · Apple Silicon | [Mac M 系列 DMG](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/AigisType-macOS-arm64.dmg) | 打开镜像，将 AigisType 拖入「应用程序」 |
| macOS 15+ · Intel | [Mac Intel DMG](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/AigisType-macOS-x86_64.dmg) | 打开镜像，将 AigisType 拖入「应用程序」 |

[版本说明](https://github.com/KennethXu05/AigisType/releases/tag/v0.4.4-beta) · [SHA-256 校验文件](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/SHA256.txt) · [Windows 指南](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/docs/p35-quickstart.md) · [Mac 指南](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/docs/macOS-preview.md)

**请仅使用测试身份和非敏感消息试用。** Windows 程序未签名。两个 Mac 包使用临时签名，尚未通过 Apple Developer ID 签名和公证，系统可能阻止打开。请保留系统安全设置。

### 从旧版升级

0.4.0 及以前的用户请先手动更新一次。退出所有实例并备份，Windows 将便携包解压到原程序目录并保留 `data`，Mac 替换「应用程序」中的 AigisType.app，保留资料库和钥匙串。

0.4.1 便携版可直接更新并继续使用原目录。切换到安装版时，先退出便携版，创建新身份前选择导入原来的 data\default\profile.sqlite。安装版卸载保留资料库。

从 0.4.1 开始，启动 15 秒后会检查 GitHub 公开测试版，自动检查每 24 小时最多一次。右击 Windows 托盘图标或点 Mac 菜单栏图标，可关闭「自动检查更新（每天）」或点「检查更新…」。检查不上传聊天或身份数据。看到新版说明与大小后，确认才会锁定、下载、验签、安装和重启。请先完成配对，退出其他实例。更新器只接受项目专用密钥签署的测试版清单和对应系统的程序包。

## 1. 项目简介

首次配对时，双方交换邀请和应答文件，使用 [PQMagic](https://github.com/pqcrypto-cn/PQMagic/blob/main/README_CN.md) 提供的国产后量子算法 **Aigis-Sig** 验证签名、**Aigis-Enc** 建立共享秘密。两人通过可信渠道核对安全码，再各自成功解密一次对方的消息，完成双向确认。

在联系人旁点「写消息」，在 AigisType 中输入、加密并复制，再将密文粘贴到聊天窗口手动发送。Mac 使用此方式无需辅助功能权限。原有的聊天框选方式仍可用。

[浏览本版源码](https://github.com/KennethXu05/AigisType/tree/v0.4.4-beta) · [下载本版源码](https://github.com/KennethXu05/AigisType/archive/refs/tags/v0.4.4-beta.zip) · [Windows 构建](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/docs/BUILD-Windows.md) · [跨平台构建与测试](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/docs/BUILD-AT2.md) · [MIT 许可证](LICENSE)

## 2. 下载与运行

- **Windows**　先从托盘退出旧版。解压后保留 `AigisType.exe`、`libsodium.dll` 和 `WebView2Loader.dll`，不要覆盖原资料库。
- **Mac**　在苹果菜单的「关于本机」中查看芯片或处理器。Apple M 系列选 Apple Silicon，Intel 选 Intel。将应用拖入「应用程序」后从该目录启动，通过菜单栏图标打开联系人。
- **首次使用**　双方分别点「创建资料库」。已有资料库点「解锁」。Mac 框选操作需要辅助功能权限，解锁后点「请求授权」，在「系统设置 → 隐私与安全性 → 辅助功能」中确认。若无法读取选区，可手动复制收到的完整密文，留在聊天窗口按住 ⌥⌘V，不需要将 AigisType 调到前台。

<details>
<summary>如何核对下载文件？</summary>

在下载目录执行与你的系统对应的命令，将结果与 [SHA256.txt](https://github.com/KennethXu05/AigisType/releases/download/v0.4.4-beta/SHA256.txt) 中同名文件的摘要逐位比较。如果不一致，请停止使用。

**Windows PowerShell**

```powershell
Get-FileHash .\AigisType-v0.4.4-beta-Windows-x64-Setup.exe -Algorithm SHA256
Get-FileHash .\AigisType-v0.4.4-preview-Windows-x64-portable.zip -Algorithm SHA256
```

**macOS 终端**（按下载的文件选一行）

```sh
shasum -a 256 AigisType-macOS-arm64.dmg
shasum -a 256 AigisType-macOS-x86_64.dmg
```

</details>

## 3. 使用方法

**自定义快捷键**　点主窗口右上角「快捷键」，或从 Windows 托盘、Mac 菜单栏选择「快捷键设置…」。点击要修改的组合键，直接按下新键或手动选择，再点「保存」。四个动作可分别调整。设置按本机资料库保存，立即生效。下表列出默认键位，粘贴由操作系统处理。

**Mac 在聊天窗口查看**　先解锁 AigisType，在聊天软件里复制完整的 `AT2.` 密文，按住「剪贴板查看」键（默认 ⌥⌘V），松开隐藏。无需辅助功能权限。若无法确认当前窗口，可在联系人窗口按住「查看剪贴板密文」。框选查看仍需辅助功能权限和聊天软件支持。

下文以 Alice 邀请 Bob 为例。双方可以分别使用 Windows 和 Mac。**图示按 Windows 键位绘制，Mac 请按下表操作。** 已配对的用户可从第 05 步开始，任意一方都能先发。

| 操作 | Windows | macOS |
| --- | --- | --- |
| 选择收件人 | `Ctrl+Alt+K` | `⌥⌘K` |
| 加密选中的草稿 | `Ctrl+Alt+E` | `⌥⌘E` |
| 粘贴覆盖 | `Ctrl+V` | `⌘V` |
| 按住查看选中的密文 | `Ctrl+Alt+D` | `⌃⌥⌘D` |
| 按住查看已复制的密文 | `Ctrl+Alt+V` | `⌥⌘V` |

Mac 键位中，⌃ 为 Control，⌥ 为 Option，⌘ 为 Command。查看正文时松键即隐藏。

> [!IMPORTANT]
> 若使用外部框选方式，聊天软件能读取或同步加密前的草稿。首次练习请使用无敏感信息的文字。**加密成功只会复制密文，输入框里仍是原文。覆盖并检查后才能发送。**

### 01–04　交换文件，核对身份

![步骤 01 至 04。Alice 发邀请文件，Bob 发回应答文件，Alice 处理应答，两人独立核对八组安全码。](images/handshake.png)

| 步骤 | 操作人 | 具体操作 | 继续条件 |
| --- | --- | --- | --- |
| 01 | Alice | 点「＋ 新建配对」，保存 `AT2-邀请.aigis`，通过聊天软件将文件发给 Bob。 | Bob 收到并下载邀请文件。 |
| 02 | Bob | 点「导入文件」，选择邀请。预览显示「配对邀请」后，点「接受并保存应答」，将 `AT2-应答.aigis` 发回 Alice。 | Bob 看到安全码，Alice 收到应答文件。 |
| 03 | Alice | 点「导入文件」，选择 Bob 发回的应答。预览显示「配对应答」后，点「处理应答」。 | 两端都显示「核对安全码」。 |
| 04 | 双方 | 当面或拨打已确认身份的电话，按顺序核对全部 **8 组**字符。Alice 在「本机备注」填 Bob，Bob 填 Alice。完全一致后，两人各点一次「完整安全码一致」。 | Alice 显示「可发首条消息」，Bob 显示「等待查看首条密文」。 |

**有任意一组不同**，点「不一致，取消」，停止本次配对并核实身份。不能仅凭昵称、头像或聊天中收到的安全码截图确认。配对完成前请保持两端解锁，避免退出程序。

### 05　Alice 发送第一条消息

#### 在 AigisType 里写消息

1. 打开联系人，点收件人旁的「写消息」。核对姓名和指纹末尾。首次配对时由邀请方先写，应答方成功查看第一条消息后才可回复。
2. 直接输入，回车换行。点「加密并复制」，看到成功提示后，到聊天窗口粘贴，核对聊天对象和以 `AT2.` 开头的完整密文，再手动发送。没有成功提示时不要粘贴。
3. 超过 1,060 个 UTF-8 字节时，点「加密并保存文件」，把新保存的 .aigis 文件发给对方。单条上限 32,768 字节。取消保存可继续编辑。
4. 加密成功、返回（含 Esc）、关闭窗口或锁定都会清空草稿。程序不保存明文草稿，也不会自动发送。输入法、屏幕和系统环境仍可能接触明文，请用非敏感消息试用。

#### 可选方式 · 聊天框选区加密

![步骤 05。Alice 按 Ctrl+Alt+K 选 Bob，回到聊天框选中全文，按 Ctrl+Alt+E 复制密文，再按 Ctrl+V 覆盖并检查。](images/encrypt-and-send.png)

1. **选人。** Alice 在与 Bob 的聊天窗口按 `Ctrl+Alt+K`（Mac 用 `⌥⌘K`），点击联系人 Bob。AigisType 自动收起。若未填备注，请按配对时核对的身份选择对应的待确认联系人。
2. **写消息。** 回到同一个聊天输入框，输入「明天下午三点，公园见。」完成输入法选词后，选中整段文字，包括标点。
3. **加密。** 按 `Ctrl+Alt+E`（Mac 用 `⌥⌘E`）。确认两秒浮窗显示「已加密并复制给 Bob」。如果提示失败、收件人不符或没有成功提示，停止操作，避免粘贴旧内容。
4. **覆盖并发送。** 确认全文仍被选中，必要时在输入框重新全选。按 `Ctrl+V`（Mac 用 `⌘V`），检查只剩一整段以 `AT2.` 开头的密文，再手动发送。图中的省略号仅用于示意。

此时 Alice 显示「等待对方回复」。这表示本机已生成首条密文，无法据此判断 Bob 是否收到或读过它。

### 06–07　Bob 查看并回复，Alice 完成确认

![步骤 06 至 07。Bob 成功查看后可以回复，Alice 仍在等待。Alice 成功查看 Bob 的回复后，两端都完成确认。](images/first-reply.png)

**06 · Bob 先查看，再回复**

1. 在聊天记录里选中 Alice 发来的完整密文，包含开头的 `AT2.`，**按住** `Ctrl+Alt+D`（Mac 用 `⌃⌥⌘D`）。也可以先复制完整密文，再**按住** `Ctrl+Alt+V`（Mac 用 `⌥⌘V`）。松键后浮窗消失。
2. 看到「明天下午三点，公园见。」后，Bob 按 `Ctrl+Alt+K`（Mac 用 `⌥⌘K`）。此时 Alice 应已可选。若仍是灰色，先确认刚才看到的是解密后的正文。仅收到或复制密文不会完成确认。
3. Bob 点击 Alice，在原聊天输入框写「好，三点见！」并选中全文。按 `Ctrl+Alt+E`（Mac 用 `⌥⌘E`），核对收件人及复制成功提示，再按 `Ctrl+V`（Mac 用 `⌘V`）覆盖。确认只剩密文后手动发送。

**07 · Alice 查看回复**

Alice 选中 Bob 的整条回复并按住 `Ctrl+Alt+D`（Mac 用 `⌃⌥⌘D`），或复制后按住 `Ctrl+Alt+V`（Mac 用 `⌥⌘V`）。读到「好，三点见！」后，按 `Ctrl+Alt+K`（Mac 用 `⌥⌘K`）检查 Bob 已成为正式联系人。

**完成标志**　双方都能选择对方，当前配对的等待提示消失。以后任意一方都可先发送，重新解锁后无需重复交换文件。

<details>
<summary>只有一台 Windows 电脑？用两个独立资料库模拟 Alice 和 Bob</summary>

先退出默认实例，在解压后的程序目录打开 PowerShell，分别运行以下两条命令。

```powershell
.\AigisType.exe --profile=Alice
.\AigisType.exe --profile=Bob --shift-hotkeys
```

Alice 使用默认快捷键。Bob 的 K、E、D、V 四个全局快捷键需要额外按住 `Shift`。例如，Bob 查看已复制的密文用 `Ctrl+Alt+Shift+V`。普通复制、粘贴仍用 `Ctrl+C`、`Ctrl+V`。两端共享系统剪贴板，请一次只操作一端。交换文件时可直接从本机目录导入另一端保存的文件。

</details>

## 4. 密码算法与参数

当前版本使用 **AT2 协议，密码套件编号为 `0x01`**。后量子算法用于首次配对时的签名和密钥封装，日常消息使用配对后派生的对称密钥加密。

| 用途 | 算法 | 当前实现 |
| --- | --- | --- |
| 身份签名 | Aigis-Sig-II | 对邀请和应答签名。公钥 1,312 字节，签名 2,445 字节。 |
| 密钥封装 | Aigis-Enc-III | 每次配对生成新的封装密钥对。公钥 992 字节，封装密文 1,056 字节，共享秘密 32 字节。 |
| 握手摘要与安全码 | SHA-256 | 对邀请和应答计算握手摘要，再分别计算会话标识与安全码。安全码取核对摘要的前 16 字节，显示为 8 组十六进制字符。 |
| 会话密钥派生 | HKDF-SHA256 | 以握手摘要为盐，从共享秘密派生密钥。Alice → Bob 和 Bob → Alice 各使用独立的 32 字节消息密钥。 |
| 消息加密与完整性校验 | XChaCha20-Poly1305-IETF | 每条消息生成 24 字节随机数（nonce），认证标签为 16 字节。验证失败时不显示正文。 |

Aigis-Sig 与 Aigis-Enc 使用 PQMagic 原版算法的 **SHAKE 模式**。消息加密和密钥派生由 libsodium 提供。可查阅[构建参数](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/scripts/p0.py)、[算法长度常量](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/crates/aigis-native/src/lib.rs)、[配对与收发逻辑](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/crates/at-protocol/src/peer.rs)及[密码库接口](https://github.com/KennethXu05/AigisType/blob/v0.4.4-beta/crates/aigis-native/src/backend.rs)。

## 5. 注意事项

- **核对收件人。** 聊天软件可能在同一窗口切换会话。每次加密前都要核对聊天对象和所选联系人。选择最长有效五分钟，成功后清除，锁定或重开联系人页也会清除。
- **处理长消息。** 按 UTF-8 字节数计算，1–1,060 字节复制为文本，1,061–32,768 字节另存为 `.aigis` 文件。确认保存成功后清空聊天框原文，再发送文件。接收方点「导入文件」→「按住查看」。超限请拆分。
- **选区不可用。** 输入框必须支持读取可编辑选区。加密失败时不要直接发送。查看密文时若无法框选，可手动复制完整密文并按住 `Ctrl+Alt+V`（Mac 用 `⌥⌘V`），或在 Mac 联系人窗口使用按住查看按钮。
- **保护资料库。** Windows 资料库位于程序目录下的 `data`，Mac 资料库位于 `~/Library/Application Support/AigisType/` 并依赖原钥匙串。请使用原系统账号，跨平台请各自建库并配对。不要把资料库、私钥或含个人数据的整个运行目录发给别人。未完成的配对在锁定或退出后需要重新开始。
- **了解测试版边界。** [自动测试](https://github.com/KennethXu05/AigisType/actions/workflows/at2.yml?query=branch%3Acodex%2Fp4-at2-interop) 覆盖 Windows 与两种 Mac 架构的双向报文交换，以及双平台桌面和签名更新测试。Mac 上的 QQ、微信、输入法和真实按键操作仍待实机验收。聊天平台仍可观察消息长度和发送时间，旧密文也可能被再次转发。涉及付款、授权等重要事项时，请独立核实对方身份和消息时效。

---

**项目作者** · [KennethXu05](https://github.com/KennethXu05)

本项目由作者独立维护，开发、测试及文档编写过程中使用了 OpenAI Codex 辅助。项目与 OpenAI 无官方合作或背书关系。
