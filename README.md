# AigisType

Windows 11 x64 · 一对一消息加密 · **v0.3.5.1-beta**

## 1. 项目简介

**AigisType 是一款基于国产后量子密码算法的轻量级桌面工具，用于 Windows 11 上的一对一消息加密。** 你可以继续使用熟悉的聊天软件和输入法，无需注册新账号或搭建消息服务器。

首次配对时，双方交换邀请和应答文件，使用 [PQMagic](https://github.com/pqcrypto-cn/PQMagic/blob/main/README_CN.md) 提供的国产后量子算法 **Aigis-Sig** 验证签名、**Aigis-Enc** 建立共享秘密。两人通过可信渠道核对安全码，再各自成功解密一次对方的消息，完成双向确认。

日常聊天时，在 AigisType 里选人，回到聊天框写好消息并选中全文。按快捷键加密并复制，再用密文覆盖原文，检查后手动发送。对方按住快捷键即可临时查看。**加密和解密在本机完成，聊天软件仍能接触加密前的草稿。**

[下载 Windows 便携版](https://github.com/KennethXu05/AigisType/releases/download/v0.3.5.1-beta/AigisType-v0.3-P35-1-preview-Windows-x64-portable.zip) · [版本说明](https://github.com/KennethXu05/AigisType/releases/tag/v0.3.5.1-beta) · [SHA256.txt](https://github.com/KennethXu05/AigisType/releases/download/v0.3.5.1-beta/SHA256.txt)

[浏览源码](crates/) · [下载主分支源码](https://github.com/KennethXu05/AigisType/archive/refs/heads/main.zip) · [构建与测试](docs/BUILD-Windows.md) · [MIT 许可证](LICENSE)

## 2. 下载与运行

1. 双方各自下载上面的便携版。在发布页手动下载时，选 **Assets** 下以 `Windows-x64-portable.zip` 结尾的文件。该测试版发布早于源码公开，旧标签的 `Source code` 压缩包仅包含当时的仓库文档。最新源码请从主分支下载。
2. 将 ZIP 完整解压到可写目录，保留 `AigisType.exe`、`libsodium.dll` 和 `WebView2Loader.dll`。如有旧版运行，先从托盘退出旧版。
3. 运行 `AigisType.exe`。首次点「创建资料库」，已有资料库点「解锁」。双方都看到「联系人」页面后开始配对。

<details>
<summary>如何核对下载文件？</summary>

在下载目录打开 PowerShell，执行以下命令。将输出的 Hash 与上方 SHA256.txt 逐位比较，大小写可忽略。若不一致，请停止运行。

```powershell
Get-FileHash .\AigisType-v0.3-P35-1-preview-Windows-x64-portable.zip -Algorithm SHA256
```

</details>

## 3. 使用方法

下文以两个人各用一台电脑为例。**Alice 发起邀请，Bob 接受邀请。两人使用相同的快捷键。** 这两个名字是示例，联系人名称由各自在本机填写。已完成配对的用户可以直接从第 05 步开始，任意一方都能先发。

> [!IMPORTANT]
> 聊天软件能读取或同步加密前的草稿。首次练习请使用无敏感信息的文字。**加密成功只会复制密文，输入框里仍是原文。覆盖并检查后才能发送。**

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

![步骤 05。Alice 按 Ctrl+Alt+K 选 Bob，回到聊天框选中全文，按 Ctrl+Alt+E 复制密文，再按 Ctrl+V 覆盖并检查。](images/encrypt-and-send.png)

1. **选人。** Alice 在与 Bob 的聊天窗口按 `Ctrl+Alt+K`，点击联系人 Bob。AigisType 自动收起。若未填备注，请按配对时核对的身份选择对应的待确认联系人。
2. **写消息。** 回到同一个聊天输入框，输入「明天下午三点，公园见。」完成输入法选词后，选中整段文字，包括标点。
3. **加密。** 按 `Ctrl+Alt+E`。确认两秒浮窗显示「已加密并复制给 Bob」。如果提示失败、收件人不符或没有成功提示，停止操作，避免粘贴旧内容。
4. **覆盖并发送。** 确认全文仍被选中，必要时在输入框重新全选。按 `Ctrl+V`，检查只剩一整段以 `AT2.` 开头的密文，再手动发送。图中的省略号仅用于示意。

此时 Alice 显示「等待对方回复」。这表示本机已生成首条密文，无法据此判断 Bob 是否收到或读过它。

### 06–07　Bob 查看并回复，Alice 完成确认

![步骤 06 至 07。Bob 成功查看后可以回复，Alice 仍在等待。Alice 成功查看 Bob 的回复后，两端都完成确认。](images/first-reply.png)

**06 · Bob 先查看，再回复**

1. 在聊天记录里选中 Alice 发来的完整密文，包含开头的 `AT2.`，**按住** `Ctrl+Alt+D`。也可以先复制完整密文，再**按住** `Ctrl+Alt+V`。松键后浮窗消失。
2. 看到「明天下午三点，公园见。」后，Bob 按 `Ctrl+Alt+K`。此时 Alice 应已可选。若仍是灰色，先确认刚才看到的是解密后的正文。仅收到或复制密文不会完成确认。
3. Bob 点击 Alice，在原聊天输入框写「好，三点见！」并选中全文。按 `Ctrl+Alt+E`，核对收件人及复制成功提示，再按 `Ctrl+V` 覆盖。确认只剩密文后手动发送。

**07 · Alice 查看回复**

Alice 选中 Bob 的整条回复并按住 `Ctrl+Alt+D`，或复制后按住 `Ctrl+Alt+V`。读到「好，三点见！」后，按 `Ctrl+Alt+K` 检查 Bob 已成为正式联系人。

**完成标志**：双方都能选择对方，当前配对的等待提示消失。以后任意一方都可先发送，重新解锁后无需重复交换文件。

### 快捷键速查

| 操作 | 默认快捷键 | 结果 |
| --- | --- | --- |
| 选择收件人 | `Ctrl+Alt+K` | 点击联系人后收起窗口 |
| 加密选中的草稿 | `Ctrl+Alt+E` | 短消息密文进入剪贴板 |
| 粘贴覆盖 | `Ctrl+V` | 用剪贴板内容替换选区 |
| 查看选中的密文 | 按住 `Ctrl+Alt+D` | 松键隐藏正文 |
| 查看已复制的密文 | 按住 `Ctrl+Alt+V` | 松键隐藏正文 |

<details>
<summary>只有一台电脑？用两个独立资料库模拟 Alice 和 Bob</summary>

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

Aigis-Sig 与 Aigis-Enc 使用 PQMagic 原版算法的 **SHAKE 模式**。消息加密和密钥派生由 libsodium 提供。可查阅[构建参数](scripts/p0.py)、[算法长度常量](crates/aigis-native/src/lib.rs)、[配对与收发逻辑](crates/at-protocol/src/peer.rs)及[密码库接口](crates/aigis-native/src/backend.rs)。

## 5. 注意事项

- **核对收件人。** 聊天软件可能在同一窗口切换会话。每次加密前都要核对聊天对象和所选联系人。选择最长有效五分钟，成功后清除，锁定或重开联系人页也会清除。
- **处理长消息。** 按 UTF-8 字节数计算，1–1,060 字节复制为文本，1,061–32,768 字节另存为 `.aigis` 文件。确认保存成功后清空聊天框原文，再发送文件。接收方点「导入文件」→「按住查看」。超限请拆分。
- **选区不可用。** 输入框必须支持读取可编辑选区。加密失败时不要直接发送。查看密文时若无法框选，可手动复制完整密文并按住 `Ctrl+Alt+V`。
- **保护资料库。** 保留程序目录下的 `data`，使用原 Windows 用户打开。不要把资料库、私钥或含个人数据的整个运行目录发给别人。未完成的配对在锁定或退出后需要重新开始。
- **了解测试版边界。** 当前 EXE 尚未签名。聊天平台仍可观察消息长度和发送时间，旧密文也可能被再次转发。涉及付款、授权等重要事项时，请独立核实对方身份和消息时效。

---

**项目作者** · [KennethXu05](https://github.com/KennethXu05)

本项目由作者独立维护，开发、测试及文档编写过程中使用了 OpenAI Codex 辅助。项目与 OpenAI 无官方合作或背书关系。
