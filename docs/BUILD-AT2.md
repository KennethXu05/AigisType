# AT2 无界面双端验证

本流程构建 `at-peer` 和 `at-profile`，用于合成身份测试。AT2 版本 0x02、套件 0x01、消息格式、签名上下文与四把方向密钥沿用原协议。桌面试用版另见 [Windows 构建](BUILD-Windows.md) 与 [macOS 试用说明](macOS-preview.md)。

## 本机复测

在项目根目录使用 Python 3.11.9 或兼容版本、Rust 1.100.1（含 rustfmt、Clippy）。Windows 目标为 `x86_64-pc-windows-gnu`，需 Windows tar。以下命令使用项目内的 Python 工具目录。若有其他 CMake 或 Ninja，确保 PATH 优先选择锁定版本。

```powershell
python -m pip install --only-binary=:all: --require-hashes -r scripts/p4-tools.txt --target build/p4/tools
python -u -B scripts/verify_p4.py
python -B tests/at2_exchange_rejection.py build/p4/cargo/release/at-profile.exe
python -B tests/at2_runner.py local build/p4/cargo/release/at-profile.exe
```

已安装依赖后从第二条开始。Windows 上已有项目内 Rust 离线归档、PATH 中没有 Cargo 时会使用项目的 Rust 工具链。也可以使用 rustup 的 GNU x64 工具链。macOS 使用对应架构的原生工具链、Xcode（Apple Silicon 使用 26.6，Intel 使用 16.4）和虚拟环境中的 Python 构建工具，命令去掉 `.exe`。macOS 资料库测试会在默认 Keychain 中创建合成主密钥项，仅在隔离的临时测试账号或一次性运行器中执行。删除测试目录不会删除 Keychain 项。

初次构建如缺少归档，会下载到 `third_party/`，校验 SHA-256 后再使用。原生源码在临时目录解开，Windows 使用独立的 w64devkit 2.12.1。无需原 Windows 开发机的私有工具 ZIP。构建输入如下。

| 输入 | 核验方式 |
| --- | --- |
| PQMagic `6e92df46f7fcc4332e5be53f44a0ef53e49c493b` | 归档 SHA-256、Git 树、两份向量摘要、CMake 参数、实际编译宏和 20 个 KAT |
| libsodium 1.0.20 | [官方归档](https://download.libsodium.org/libsodium/releases/)摘要见 [构建脚本](../scripts/verify_p4.py)。Windows 校验 MinGW 静态库，以静态 GCC 运行库重新链接 DLL。macOS 编译静态库供 Rust 使用，动态库用于 Python 向量测试 |
| CMake 3.31.6、Ninja 1.11.1.4 | [分平台 wheel 摘要](../scripts/p4-tools.txt) |
| Rust 工作区 | 锁文件、离线编译、无原生依赖的编解码、仅启用协议引擎和启用加密资料库三种测试配置 |

macOS 临时源码的 CMake 构建选项去掉 ELF 专用的 `-Wa,--noexecstack`。未改动 PQMagic 密码实现。Windows DLL 限定在程序旁加载，测试目录由 Cargo 的 JSON 输出确定。macOS 直接链接 Security、CoreFoundation 和系统 SQLite，Keychain 使用随机账户标识，每库一项。解锁失败时保持锁定。

本机可指定两个不同构建进行互测。下例的左端由 P2 验证脚本生成，右端由本流程生成。

```powershell
python -B tests/at2_runner.py local build/p2/profile/at-profile.exe build/p4/cargo/release/at-profile.exe
```

输出 `build/p4/verified.json` 记录本机构建的系统、架构、编译器、输入和输出摘要。`build/p4/headless.tar.gz` 仅含两个测试程序、Windows 所需 DLL、清单和许可证。上游使用本机 CPU 优化，仅用于测试，不作为桌面发行包。

## 跨运行器流程

[工作流](../.github/workflows/at2.yml)并行运行四个任务。Windows x64 分别与 macOS 26 Apple Silicon 和 macOS 15 Intel 配成两组，独立完成六阶段交换。macOS 使用[镜像内的 Xcode](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md) 和一次性 Keychain，两种架构的部署目标均为 macOS 15.0。普通任务仅需只读代码和 Actions 权限，无发布凭据。构建产物及摘要保留 7 天，测试报文保留 1 天。公开仓库的测试工件应按公开信息处理。

每台机器维持邀请方 A 和应答方 B 两个独立进程，在两条不同会话中分别承担这两种角色。两边先交换 INIT，再交换 RESP，再核对 h、SID、全部八组安全码。每条会话中 A 发首条、B 查看后回复、A 查看后激活。两种邀请方向并行执行。双方重启解锁后，再通过第六步 `resumed` 各发一条新密文，核对会话、方向和新 nonce，验证串线拒绝及新旧正文交替查看。测试对发送端检查 nonce 更新，接收端仍可重复查看合法旧包。短文本用 AT2 编码，文件在测试信封中使用 Base64，进入程序前还原二进制。每端独立生成测试正文并在本机核对解密摘要。身份库、私钥、共享秘密、草稿和明文日志不进入工件。

[单步交换](../.github/actions/at2-phase/action.yml)只上传当前步骤的单个文件。[下载](https://cli.github.com/manual/gh_run_download)限定当前仓库、运行编号、尝试次数、架构分组、对端及阶段。整个流程必须两端同时运行，失败后应重跑全部任务。仅看到构建包或单端通过不足以判定 XP-01。CI 核对是合成测试断言，实际配对仍需双方经独立可信渠道核对安全码。

## macOS 桌面包

互通完成后，每个 Mac 任务调用 [桌面构建脚本](../scripts/build_macos.py)。脚本检查原生库摘要，测试 AppKit、WebView、临时签名升级和资料库恢复，关闭测试入口后构建应用，验证签名、架构、依赖、解包启动与 DMG 只读挂载。`desktop-macos-<架构>-<尝试次数>` 产物包含 ZIP、DMG、更新归档、性能记录和校验文件。请从 [预发布页](https://github.com/KennethXu05/AigisType/releases/tag/v0.4.4-beta) 获取长期下载链接。Mac 应用使用临时平台签名。Windows 在一台 x64 运行器中额外运行 [Windows 构建](../scripts/build_windows_ci.py)。使用固定摘要的 NSIS 3.13 生成当前用户安装包。在临时运行器验证全新安装、逐文件一致性、修复、运行中拒绝覆盖、启动与空闲采样、卸载和数据保留。两种桌面均验证一次性签名密钥、错误架构、拒绝降级、取消和实际文件替换。普通构建只有更新公钥。

## 测试版更新发布

1. 同步桌面版本号和 [变更摘要](beta-notes.md)，将源码推送至 codex/p4-at2-interop。四项任务通过后，在同一提交创建格式为 vX.Y.Z-beta 的标签。版本号必须递增。
2. [签名流程](../.github/workflows/beta.yml) 要求同一提交的分支测试通过，仅使用当次产物。受限环境 aigistype-beta 仅允许测试版标签。签名步骤使用环境 Secrets 中的专用 Tauri 密钥和密码，发布草稿步骤独立运行。请严格限制可推送发布标签的账号。不要在普通构建或 PR 中传入签名凭据。
3. [准备脚本](../scripts/prepare_beta.py) 复核归档和校验值，生成三个绑定版本的更新包签名以及签名的 latest.json。核对发布草稿和三套更新签名后再公开为预发布。客户端从公开 Releases 列表筛选最新的 vX.Y.Z-beta 预发布，拒绝草稿、其他渠道、旧版本及不匹配的架构。
4. 可将草稿文件下载到独立空目录，在 Windows 桌面测试构建中将 AT_RELEASE_VERIFY 设为该目录的绝对路径，再运行 tests/p43_launch.py 并传入 ci-smoke 可执行文件路径。测试会使用嵌入公钥验证清单及三个包。公开后附加 AT_LIVE_VERIFY=1 可检查实时清单和同版判断。这两个变量仅在测试构建生效。

## Windows 上检查 Darwin 代码

### Rust 元数据检查

可从 Rust 官方分发目录取 [Apple Silicon](https://static.rust-lang.org/dist/rust-std-1.100.1-aarch64-apple-darwin.tar.xz) 和 [Intel](https://static.rust-lang.org/dist/rust-std-1.100.1-x86_64-apple-darwin.tar.xz) 两个标准库归档，按原文件名放在 `third_party/`。运行 `python -B scripts/check_darwin.py`，脚本使用原项目 Rust 工具链，核验摘要并针对两个目标运行 `rustc --emit=metadata -Dwarnings`。它检查四个库、单元测试和两个 CLI 的 Rust 代码，不能验证 Apple SDK、C 库链接、Keychain 权限或真实双端执行。

### 生成 Mach-O 目标文件和静态库

在上述两个标准库及项目 Rust 工具链就绪后，将下列原始归档放入 `third_party/`。本步骤完全离线，输入摘要固定在 [darwin_native.py](../scripts/darwin_native.py)、[check_darwin.py](../scripts/check_darwin.py) 和 [p0.py](../scripts/p0.py) 中。

- [Zig 0.13.0 Windows x64](https://ziglang.org/download/0.13.0/zig-windows-x86_64-0.13.0.zip) 和 [Rust 1.100.1 对应 LLVM 工具](https://static.rust-lang.org/dist/llvm-tools-1.100.1-x86_64-pc-windows-gnu.tar.xz)。
- [PQMagic 固定提交](https://codeload.github.com/pqcrypto-cn/PQMagic/tar.gz/6e92df46f7fcc4332e5be53f44a0ef53e49c493b) 存为 `pqmagic-6e92df46f7fc.tgz`，另备 [libsodium 源码](https://download.libsodium.org/libsodium/releases/libsodium-1.0.20.tar.gz)。
- Windows x64 的 CMake 和 Ninja wheel，可用以下第一条命令准备。已有全部归档时直接执行第二条。

```powershell
python -m pip download --only-binary=:all: --require-hashes -r scripts/p4-tools.txt --dest third_party
python -u -B scripts/check_darwin.py --native
```

构建时在系统临时目录解压原生工具和源码，结束后清理。PQMagic 使用上游 CMake 静态库目标，切换为 Zig 的 LLVM 归档工具，去掉 ELF 栈标记及宿主 CPU 的 native 调优参数。libsodium 使用上游 build.zig，禁用共享库及其测试可执行文件。协议参数和密码实现不变。

产物在 `build/p4/darwin/{aarch64,x86_64}/` 下。每个目录有四个 Rust 库及相应测试的目标文件、两个命令行程序的目标文件、两个原生静态库、合并静态库 `libat_store.a` 和检查清单 `checked.json`。LLVM 逐一核对对象架构，比较 Rust 导入的原生函数和两份原生库、合并库中的定义，并检查系统依赖。应以命令退出码及本次两端 PASS 输出判定结果。静态库可能含本机路径，仅供本地编译验证。

这条路径无需 Apple SDK，也不生成可启动的 Mac 程序。它不能验收系统框架链接、Keychain 权限、macOS 上的算法向量或 Windows 与 macOS 实际收发。正式 macOS 构建仍使用 Xcode 和上游 configure 流程。
