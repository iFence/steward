# Steward

<p align="center">
  <img src="assets/steward.png" alt="Steward" width="300">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/iFence/steward?style=flat-square&color=orange" alt="License"></a>
  <a href="https://github.com/iFence/steward/releases"><img src="https://img.shields.io/github/downloads/iFence/steward/total?style=flat-square&color=blue" alt="Downloads"></a>
  <a href="https://github.com/iFence/steward/releases/latest"><img src="https://img.shields.io/github/v/release/iFence/steward?style=flat-square&color=green" alt="Version"></a>
  <img src="https://img.shields.io/badge/MSRV-1.97-red?style=flat-square" alt="MSRV">
  <img src="https://img.shields.io/badge/platform-Windows-lightgrey?style=flat-square" alt="Platform">
  <a href="https://github.com/iFence/steward"><img src="https://img.shields.io/github/stars/iFence/steward?style=social" alt="Stars"></a>
</p>

<p align="center">
  <a href="README.md">English</a>
</p>

Steward 是一个面向 Windows 的启动器与插件平台，使用 Rust、GPUI Fast 和
Native Shell（NSH）构建。

可以在同一个启动器中搜索已安装应用和常用 Windows 设置页面，并直接打开目标
设置，无需逐层进入“设置”应用。

启动器是 NSH Rust 界面，设置页使用 GPUI Kit 组件，两者都不启动 JavaScript
VM。插件命令会在完整 NSH 窗口中打开已签名的 TSX 应用，并为每个窗口配置
64 MiB VM、调用时限、节点上限和最小权限能力。

<p align="center">
  <img src="assets/steward-screenshot.png" alt="Steward 截图" width="760">
</p>

## 仓库结构

```text
steward/
├── Cargo.toml
├── crates/
│   ├── app/                 GPUI Fast 外壳与隔离的插件宿主进程
│   ├── core-engine/         应用搜索与匹配
│   ├── plugin-host/         签名包校验与路由目录
│   ├── plugin-registry/     plugin.json v2 元数据缓存
│   ├── storage/             SQLite 与设置
│   └── ui-components/       NSH Rust 启动器组件
├── packages/
│   ├── extension-api/       TSX 插件使用的 Steward 宿主调用类型
│   └── plugins/             Calendar、Clipboard History 与官方示例
├── assets/nsh/              Release 信任根
├── docs/                    架构、迁移、API 与发布记录
└── scripts/                 插件打包、MSI 与基准脚本
```

## 快速开始

前置要求：

- Rust 1.100.0 与 MSVC target
- Node.js 20 或更高版本
- pnpm 11
- 开发插件所需的固定版本 NSH CLI

安装匹配版本的 NSH CLI：

```powershell
cargo install --locked --version 0.10.1 nsh-cli
```

构建与运行：

```powershell
pnpm install
pnpm typecheck
pnpm build
cargo run -p steward-app
```

应用启动后驻留系统托盘，默认不显示窗口。使用 `Ctrl+Alt+Space` 呼出。开发时可
设置 `STEWARD_SHOW_ON_START=1` 让启动器立即显示。

如果启动、显示缩放、自启或插件校验出现问题，可在不启动 GUI 的情况下生成
支持报告：

```powershell
& .\target\release\steward-app.exe --write-diagnostics `
  .\target\steward-diagnostics.json
```

报告包含应用与插件包哈希、显示器 DPI 和工作区、数据库 schema、自启状态和
最近错误；不会读取剪贴板内容或插件私有存储。

## 安装现有插件

从 [GitHub Releases](https://github.com/iFence/steward/releases) 下载所需的
`steward-plugin-<name>-<version>.zip`。每个 zip 内包含插件目录、`plugin.json`
和已签名的 `plugin.nshpkg`：

```text
calendar/
  plugin.json
  plugin.nshpkg
```

把 zip 解压到 `%APPDATA%\Steward\plugins`：

```powershell
$plugins = Join-Path $env:APPDATA "Steward\plugins"
New-Item -ItemType Directory -Force -Path $plugins | Out-Null
Expand-Archive -LiteralPath .\steward-plugin-calendar-0.2.0.zip `
  -DestinationPath $plugins -Force
```

安装后的目录结构应为：

```text
%APPDATA%\Steward\plugins\
  calendar\
    plugin.json
    plugin.nshpkg
```

Steward 会在启动时以及运行期间每 30 秒扫描一次该目录。打开启动器并输入对应命令：

- Calendar：`calendar`
- Clipboard History：`clipboard-history`

也可以在“设置 > 插件”中安装归档，或使用 CLI：

```powershell
cargo run -p steward-plugin-cli --bin steward-plugin -- `
  install .\steward-plugin-calendar-0.2.0.zip
```

“设置 > 插件”会显示签名与信任状态，并提供安装、更新、移除和回滚。将已验证的 zip
放入 `%APPDATA%\Steward\marketplace\packages` 后，可选择“同步本地市场”。
不要只复制 `plugin.nshpkg`，也不要把插件文件直接平铺到 `plugins` 根目录。
只有 manifest 与包内 ID/版本一致且签名受信的插件才能安装或打开。详见
[插件生态](docs/plugin-ecosystem.md)。

## 插件开发

每个官方插件包含：

```text
App.tsx          NSH TSX 应用
nsh.json         NSH 包元数据
plugin.json      Steward v2 路由元数据
App.test.tsx     NSH 无头测试
```

在插件目录运行 `nsh check App.tsx`、`nsh test .` 和
`nsh build App.tsx --release -o dist`。Steward 宿主接口见
[docs/nsh-plugin-api.md](docs/nsh-plugin-api.md)，路由清单见
[docs/plugin-manifest-spec.md](docs/plugin-manifest-spec.md)。

完整的本地预览、无头测试、GPUI 宿主构建、临时签名和隔离集成流程见
[插件开发与本地测试](docs/plugin-development-zh-CN.md)。

发布包使用 NSH release key/certificate 签名：

```powershell
$env:STEWARD_NSH_RELEASE_KEY = "<path-or-secret>"
$env:STEWARD_NSH_RELEASE_CERT = "<path-or-secret>"
.\scripts\package-plugins.ps1
```

生成的 zip 只包含 `plugin.json` 与 `plugin.nshpkg`。把 zip 顶层插件目录解压到
`%APPDATA%\Steward\plugins` 即可。

## 发布

主应用、官方插件和 Extension SDK 使用独立发布轨道：

- `vX.Y.Z` 只发布 Steward MSI 及其校验和。tag 必须与
  `[workspace.package].version` 一致，两份 Changelog 都必须包含对应版本。
- `<plugin>-vX.Y.Z` 测试、签名、验证并发布单个官方插件。带 SemVer 预发布后缀的
  tag 发布到 `preview` 通道，正式版本发布到 `stable` 通道。
- `host-api-vX.Y.Z` 发布版本化 Extension SDK。

完整流程、不可变产物契约和目录仓库接入方式见
[插件发布工作流](docs/plugin-release-workflow.md)。

请在仓库 Secrets 中配置 `STEWARD_NSH_RELEASE_KEY` 和
`STEWARD_NSH_RELEASE_CERT`，值分别为签名私钥与证书的文件内容。配置
`STEWARD_PLUGIN_CATALOG_TOKEN` 后可在官方插件发布时立即通知目录仓库；该令牌
是可选配置，因为目录仓库也会每 15 分钟轮询一次官方插件 Release。

```powershell
git tag v0.4.0
git push origin v0.4.0

git tag calendar-v0.4.0
git push origin calendar-v0.4.0
```

## 文档

- [架构说明](docs/architecture.md)
- [NSH 迁移计划与状态](docs/nsh-migration.md)
- [NSH 插件 API](docs/nsh-plugin-api.md)
- [插件开发与本地测试](docs/plugin-development-zh-CN.md)
- [插件 manifest v2](docs/plugin-manifest-spec.md)
- [性能基准](docs/benchmarks.md)
- [Roadmap](docs/roadmap.md)
- [更新日志](Changelog-zh-CN.md)

## 里程碑

- [x] M0：GPUI 启动器骨架、托盘与全局热键
- [x] M1：应用启动器 MVP
- [x] NSH-0：迁移决策与公共契约
- [x] NSH-1：GPUI Fast 与 NSH 嵌入
- [x] NSH-2：NSH Rust 启动器与 GPUI Kit 设置页
- [x] NSH-3：NSH 插件窗口与官方插件迁移
- [ ] NSH-4：实现与本地 Release 测量完成；阻塞于干净 VM 和生产产物验收
- [ ] 插件进程隔离（Phase 3）：实现完成；阻塞于干净 VM 验收
- [ ] M4 Windows 支持收尾：实现完成；阻塞于干净 VM、混合 DPI 和交互式 IME
  验收
- [x] M5 插件生态 v1：脚手架、检查 UI、本地市场、签名/吊销、生命周期策略与自动检查

## 致谢

感谢 [Timor 免费节假日 API](https://timor.tech/api/holiday/) 为 Calendar 插件
提供中国大陆法定节假日与调休补班数据。该服务免费且无需注册，请遵守其文档中
每个 IP 每 24 小时 10,000 次请求的限制。Timor 网站内容采用
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) 许可。

## 许可证

[MIT](LICENSE)。NSH 相关声明见
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
