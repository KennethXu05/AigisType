# 从源码构建 AigisType

目标为 Windows 11 x64，Rust 目标为 `x86_64-pc-windows-gnu`。所有命令从仓库根目录执行。只需运行程序时，可直接下载 [Windows 安装包或便携包](https://github.com/KennethXu05/AigisType/releases/tag/v0.4.2-beta)。

## 源码目录

| 路径 | 用途 |
| --- | --- |
| `crates/aigis-native` | 对接 PQMagic 与 libsodium |
| `crates/at-protocol` | AT2 线格式、配对及会话状态 |
| `crates/at-platform`、`crates/at-store` | Windows DPAPI、资料库与联系人 |
| `crates/at-desktop` | Tauri 桌面程序、Windows 选区读取、Vue 界面 |
| `tests`、`scripts` | 测试、工具准备、校验与打包 |

根目录两个 Spec 文件为测试所需的公开向量摘录。v0.1 用于早期回归测试，当前协议为 AT2。

## 准备依赖

需要 Python 3.11.9 或兼容版本、Git、Windows tar、Node.js 和 npm。首次准备桌面依赖时需要联网。当前构建脚本校验工具链摘要，克隆后还需准备以下输入。仓库不分发本机工具链缓存。

1. 下载 [PQMagic 固定提交归档](https://codeload.github.com/pqcrypto-cn/PQMagic/tar.gz/6e92df46f7fcc4332e5be53f44a0ef53e49c493b)，存为 `third_party/pqmagic-6e92df46f7fc.tgz`。运行 `python scripts/verify_source.py` 核对 Git 树。归档摘要由 `scripts/p0.py` 校验。
2. 下载 [Rust 1.100.1 Windows GNU 归档](https://static.rust-lang.org/dist/rust-1.100.1-x86_64-pc-windows-gnu.tar.xz)，按原名放入 `build/packages/`。摘要见 `scripts/rust_env.py`。
3. 准备 MinGW-w64 GCC 9.5.0、Ninja 1.11.1、CMake 3.24.2、zlib 1.2.8、OpenSSL 3.4.1 和 libsodium 1.0.20。按 `scripts/pack_native.py` 中的目录布局将以下四个占位符换成本地工具目录。Ninja 与 GCC 同放在第一个目录的 bin 下，OpenSSL 和 libsodium 使用第四个目录。

```powershell
python scripts/pack_native.py MINGW_ROOT CMAKE_ROOT ZLIB_ROOT LIBRARY_ROOT
```

脚本生成 `build/packages/at1-native-win64.zip`。**当前无法保证在另一台电脑上仅凭相同版本号复现原工具包。** 文件时间戳和不同发行渠道的二进制都可能改变摘要。自行打包时，应先检查输入来源、版本和文件摘要，核实后在本地更新 `scripts/p0.py` 的 `KIT_HASH` 及确有变化的依赖锁定值。不要跳过校验。替换 libsodium 时，需同时复核测试和许可文件。

## 验证和打包

```powershell
python -u scripts/verify_p0.py
python -u scripts/verify_p1.py
python -u scripts/verify_p2.py
python -u scripts/desktop_env.py fetch
python -u scripts/build_p3.py
```

逐条运行，出现错误先解决当前步骤。P0 的原生编译需要可写的短 ASCII 临时路径，可通过环境变量 `AT_STAGE` 指定。使用验证脚本可确保 Windows 测试程序旁有匹配的 DLL。桌面构建将执行类型检查、前端打包、Rust 格式检查、Clippy、测试和 ZIP 校验。输出位于 `build/p4/windows-0.4.2/`。生成上述便携版后，可运行 `python -B scripts/windows_setup.py`。脚本下载并校验 NSIS 3.13，生成同目录的 Setup.exe 并更新 SHA256.txt。仅在 GitHub 托管的临时 Windows 运行器上自动安装、修复和卸载。

只运行早期向量测试可执行 `python tests/spec_vectors.py`。AT2 测试可使用已核验的便携版 DLL，运行 `python tests/spec_vectors_v2.py 路径/libsodium.dll`。

## 许可

本项目原创代码采用 [MIT 许可证](../LICENSE)。PQMagic、libsodium、WebView2 及其他第三方组件保留各自的许可证。请查阅上游许可和便携包中的 `THIRD-PARTY.md`。
