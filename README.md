<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="诛冬AI管家 Logo" width="96" height="96" />

# 诛冬AI管家 (Zhudong AI Manager)

### 诛冬API 官方桌面端一体化 AI 编程工具管家

**一键安装、自动配置并实时管理 12+ 主流 AI 编程工具 —— 零环境依赖，开箱直连 [诛冬API](https://zzz.wbzai.cn)。**

[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS-blue.svg)](https://zzz.wbzai.cn/client/)
[![Built with Tauri](https://img.shields.io/badge/Tauri%202-Rust%20%2B%20React-orange.svg)](https://tauri.app/)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![Official Site](https://img.shields.io/badge/Official-zzz.wbzai.cn-b45309.svg)](https://zzz.wbzai.cn)

**[官网与控制台](https://zzz.wbzai.cn)** · **[客户端下载](https://zzz.wbzai.cn/client/)** · **[在线接入文档](https://zzz.wbzai.cn/docs/)** · **[网页快捷导入](https://zzz.wbzai.cn/ccswitch/)** · **[English Overview](#english-overview)**

</div>

---

## 官方入口

| 入口                       | 地址                           | 说明                                     |
| :------------------------- | :----------------------------- | :--------------------------------------- |
| **官网与控制台**           | https://zzz.wbzai.cn           | 注册登录、余额充值、令牌管理与用量明细   |
| **客户端下载页**           | https://zzz.wbzai.cn/client/   | Windows / macOS 全平台高速安装包下载     |
| **在线接入文档与配置向导** | https://zzz.wbzai.cn/docs/     | 模型分组说明、工具接入教程与常见问题排查 |
| **网页快捷导入工具**       | https://zzz.wbzai.cn/ccswitch/ | 一键生成深链，直接唤起客户端导入配置     |

---

## 核心特性

### 1. 一键自动接入 12+ 主流 AI 编程工具

告别手工翻找文档、拼接 URL 和编辑 JSON / TOML / YAML 配置文件。登录账号后，选择令牌与线路分组即可一键写入各工具原生配置，并自动匹配对应协议格式（Anthropic 原生 / OpenAI Responses / OpenAI 兼容 / Gemini 原生）与推荐模型：

- **终端编码 Agent**：Claude Code、Codex CLI、Gemini CLI、OpenCode、DeepSeek Harness、Kimi Code、Hermes、Pi、Oh My Pi
- **桌面端与工作流工具**：Claude Desktop、OpenClaw、WorkBuddy、Qoder 等

### 2. 零环境依赖，开箱即用

内置免安装 **Node.js LTS 运行时引导器**（经过官方 SHA-256 校验，自动优选国内高速镜像源），自动配置隔离的全局工具目录与用户 PATH。即使目标电脑未提前安装 Node.js 或 npm，也能在客户端内一键安装、检测与升级各类 npm 型 AI CLI 工具。

### 3. 客户端内置签名自动更新

集成基于 Tauri Minisign 公钥验签的原生自动更新通道。新版本发布后，客户端内一键点击即可自动下载、校验数字签名并完成升级，无需每次重新访问网页手动下载覆盖安装。

### 4. 企业级本地安全与全栈能力

- **三模式安全认证**：支持独立隐身 WebView 网页安全登录接力（自然完成人机校验与第三方授权登录）、Access Token 登录以及免登快捷 API Key 接入。
- **系统级凭据加密托管**：敏感凭据优先交由操作系统原生凭据库加密保管（Windows Credential Manager / macOS Keychain），杜绝明文裸奔；应用日志自动脱敏。
- **完整本地扩展能力**：内置本地反代路由引擎（支持跨协议转发与按模型路由）、MCP 服务器统一管理、Prompt 模板与 Skill 仓库管理、多工具会话记录检索以及多分组线路实时测速。

### 5. 完整保留专家模式（CC Switch 引擎），无缝切换

默认提供清爽直观的 **诛冬AI管家主界面**，账号余额、令牌管理、用量账单、模型测速与 AI 应用接入一屏掌控；同时支持一键无缝切换至完整的 **专家模式（CC Switch 引擎）**，完整保留多供应商管理、故障转移、通用配置合并与深度参数调优能力。

---

## 支持的 AI 编程工具

| 工具                 | 形态         | 接入协议                  | 能力亮点                                                |
| :------------------- | :----------- | :------------------------ | :------------------------------------------------------ |
| **Claude Code**      | CLI          | Anthropic 原生            | 一键安装/升级、自动写入配置、支持本地反代与一键切回官方 |
| **Claude Desktop**   | 桌面端       | Anthropic 原生            | 本地路由无侵入桥接、MCP 与多模型协同                    |
| **Codex CLI**        | CLI          | OpenAI Responses          | 自动配置 `responses` 协议、支持本地反代与官方账号切换   |
| **Gemini CLI**       | CLI          | Gemini 原生               | 自动写入环境变量与配置、支持原生直连与本地路由          |
| **OpenCode**         | CLI          | Anthropic + OpenAI 双协议 | 一份配置同时挂载多通道模型，自由切换                    |
| **OpenClaw**         | 工作流引擎   | OpenAI 兼容               | 自动化任务与多模型协作一键配置                          |
| **DeepSeek Harness** | CLI          | OpenAI 兼容               | 自动绑定 DeepSeek 专属线路与推荐模型                    |
| **WorkBuddy**        | 桌面端       | OpenAI 兼容               | 自动写入自定义模型配置，开箱加速                        |
| **Kimi Code**        | CLI          | OpenAI 兼容               | 自动配置长上下文编码线路与模型参数                      |
| **Hermes**           | CLI / Agent  | OpenAI 兼容               | 多步骤代理与多模型配置自动生成                          |
| **Pi / Oh My Pi**    | CLI          | Anthropic + OpenAI 双协议 | 极简终端 Agent 与插件生态一键接入                       |
| **Qoder**            | 桌面端 / IDE | 多协议                    | 独立配置面板与专家模式协同管理                          |

---

## 下载与安装

推荐前往 **[诛冬客户端官方下载页](https://zzz.wbzai.cn/client/)** 获取最新高速安装包（也可在 GitHub Releases 页面下载）：

| 平台        | 架构                  | 安装包格式                                | 说明                                                  |
| :---------- | :-------------------- | :---------------------------------------- | :---------------------------------------------------- |
| **Windows** | x64                   | `ZhudongAI-Setup-<版本>.exe`              | NSIS 安装版（推荐），安装即用并支持应用内一键自动更新 |
| **Windows** | x64                   | `ZhudongAI-Setup-<版本>.msi`              | MSI 标准安装版，支持静默部署与自动更新                |
| **Windows** | x64                   | `ZhudongAI-Portable-<版本>.zip`           | 免安装绿色便携版，解压即用                            |
| **macOS**   | Apple Silicon (M1–M4) | `ZhudongAI-<版本>-macOS-AppleSilicon.dmg` | 打开后拖入 `Applications` 即可使用                    |
| **macOS**   | Intel (x86_64)        | `ZhudongAI-<版本>-macOS-Intel.dmg`        | 打开后拖入 `Applications` 即可使用                    |

> **macOS 首次打开提示**：若安装包尚未经过 Apple 公证，首次启动时系统提示“无法验证开发者”或“已损坏”，请在终端执行以下命令后重新打开：
>
> ```bash
> xattr -cr /Applications/诛冬AI管家.app
> ```

---

## 快速上手

1. **获取账号**：前往 [诛冬API 官网](https://zzz.wbzai.cn) 注册或登录账号。
2. **安装并登录**：从 [客户端下载页](https://zzz.wbzai.cn/client/) 下载安装 **诛冬AI管家**，启动后点击「安全网页登录」一键同步账号、余额与令牌；也可在浏览器使用 [网页快捷导入工具](https://zzz.wbzai.cn/ccswitch/) 快速唤起客户端。
3. **一键接入工具**：在「我的 AI 应用」中选择 Claude Code、Codex、Gemini CLI 等工具，点击一键安装（若未安装 CLI）并点击「接入诛冬」，打开终端或对应应用即可立即开始使用。

更多线路选择建议与进阶配置，请查阅 [在线接入文档与配置向导](https://zzz.wbzai.cn/docs/)。

---

## 本地开发与构建

### 环境要求

- **Node.js** 20+ 与 **pnpm** 10（见 `package.json` 中的 `packageManager`）
- **Rust** 工具链（版本锁定于 `rust-toolchain.toml`）
- Tauri 2 桌面端平台依赖（Windows 需 Visual Studio C++ Build Tools / WebView2；macOS 需 Xcode Command Line Tools）

### 常用命令

```bash
# 安装前端依赖
pnpm install

# 启动桌面端开发模式（热重载）
pnpm dev

# 前端类型检查、格式检查与单元测试
pnpm typecheck
pnpm format:check
pnpm test:unit

# 构建正式桌面安装包
pnpm build
```

---

## English Overview

**Zhudong AI Manager (诛冬AI管家)** is the official cross-platform desktop manager for **[Zhudong API](https://zzz.wbzai.cn)**, built with Tauri 2, Rust, and React.

### Quick Links

- **Official Website & Console**: https://zzz.wbzai.cn
- **Client Downloads (Windows & macOS)**: https://zzz.wbzai.cn/client/
- **Documentation & Setup Guides**: https://zzz.wbzai.cn/docs/
- **Web Quick-Import Tool**: https://zzz.wbzai.cn/ccswitch/

### Highlights

- **One-Click Setup for 12+ AI Coding Tools**: Automatically configures Claude Code, Claude Desktop, Codex CLI, Gemini CLI, OpenCode, OpenClaw, DeepSeek Harness, WorkBuddy, Kimi Code, Hermes, Pi, Oh My Pi, Qoder, and more without manually editing JSON / TOML / YAML files.
- **Zero-Prerequisite Runtime**: Built-in SHA-256 verified Node.js LTS runtime bootstrapper lets users install and upgrade npm-based AI CLIs even on machines without pre-installed Node.js or npm.
- **Signed In-App Auto-Updates**: Native Tauri Minisign signature-verified updater allows one-click upgrades directly inside the desktop app.
- **Security-First Local Architecture**: Isolated secure web login relay, OS-native credential vault storage (Windows Credential Manager / macOS Keychain), zero plaintext credential leaks, local reverse-proxy routing, MCP server management, and Prompt / Skill repositories.
- **Seamless Expert Mode (CC Switch Engine)**: Switch instantaneously between the streamlined Zhudong workspace and the full-featured CC Switch expert workbench.

---

## 开源协议与致谢

本项目基于 **[MIT License](LICENSE)** 开源发布。

**诛冬AI管家** 基于优秀的开源项目 [`farion1231/cc-switch`](https://github.com/farion1231/cc-switch)（MIT License，`Copyright (c) 2025 Jason Young`）进行二次开发与品牌定制。我们衷心感谢上游原作者及开源社区的贡献。

完整的上游版权说明与第三方开源依赖清单请参阅 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
