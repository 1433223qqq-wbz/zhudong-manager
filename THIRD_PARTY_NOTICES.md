# Third-Party Notices / 第三方开源许可声明

**诛冬AI管家（Zhudong AI Manager）** 基于优秀的开源项目 [`farion1231/cc-switch`](https://github.com/farion1231/cc-switch)（`v4.0.47`，MIT License）进行二次开发与品牌定制，并集成了多项开源软件与依赖库。我们严格遵守各上游项目的开源协议，在此向原作者及开源社区致谢。

---

## 1. 上游基础项目：CC Switch (`farion1231/cc-switch`)

- **项目地址**：https://github.com/farion1231/cc-switch
- **基线版本**：`v4.0.47`
- **许可证**：MIT License
- **版权声明**：`Copyright (c) 2025 Jason Young`
- **定制说明**：诛冬AI管家在完整保留原 CC Switch 核心引擎与专家模式工作台的基础上，新增了面向诛冬API（`https://zdai.xyz`）的独立登录接力、令牌/余额/用量管理、13 商业分组线路测速以及象牙美术馆（Ivory Gallery）默认主壳，并移除了上游自动更新端点以避免版本串扰。

### 原文许可证（MIT License）

```text
MIT License

Copyright (c) 2025 Jason Young

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 2. 核心开源框架与依赖清单

以下列出本项目直接依赖的主要开源组件（完整传递依赖请以 `package.json`、`pnpm-lock.yaml`、`src-tauri/Cargo.toml` 及 `src-tauri/Cargo.lock` 为准）：

### 2.1 桌面端框架与 Rust 生态

| 组件名称                                                      | 用途                                                   | 许可证                      | 项目地址                                         |
| :------------------------------------------------------------ | :----------------------------------------------------- | :-------------------------- | :----------------------------------------------- |
| **Tauri (`tauri`, `tauri-build`, `tauri-plugin-*`)**          | 跨平台桌面应用运行时、托盘、深链、自动更新与构建工具链 | Apache-2.0 OR MIT           | https://github.com/tauri-apps/tauri              |
| **Tokio**                                                     | Rust 异步运行时                                        | MIT                         | https://github.com/tokio-rs/tokio                |
| **Axum / Tower / Hyper**                                      | 本地反代路由与 HTTP 服务引擎                           | MIT                         | https://github.com/tokio-rs/axum                 |
| **Reqwest**                                                   | HTTP/HTTPS 客户端与代理连接                            | Apache-2.0 OR MIT           | https://github.com/seanmonstar/reqwest           |
| **Rustls / Ring**                                             | 纯 Rust TLS 传输层安全与密码学原语                     | Apache-2.0 / ISC / MIT      | https://github.com/rustls/rustls                 |
| **Rusqlite (bundled SQLite)**                                 | 本地 SQLite 嵌入式配置与用量数据库                     | MIT (SQLite: Public Domain) | https://github.com/rusqlite/rusqlite             |
| **Serde / serde_json / serde_yaml / toml / toml_edit**        | JSON / YAML / TOML 配置文件无损读写                    | Apache-2.0 OR MIT           | https://github.com/serde-rs/serde                |
| **RMCP (`rmcp`)**                                             | Model Context Protocol (MCP) 客户端与传输支持          | MIT                         | https://github.com/modelcontextprotocol/rust-sdk |
| **RQuickJS (`rquickjs`)**                                     | 嵌入式 QuickJS 引擎（用量脚本沙箱执行）                | MIT                         | https://github.com/DelSkayn/rquickjs             |
| **Chrono / Regex / Aho-Corasick / UUID / Anyhow / Thiserror** | 时间处理、正则匹配、错误处理等基础库                   | Apache-2.0 OR MIT           | https://crates.io                                |
| **Arboard / Auto-launch / Dirs / Zip**                        | 剪贴板、开机自启、跨平台目录与归档工具                 | Apache-2.0 OR MIT           | https://crates.io                                |
| **Windows / windows-sys / webview2-com**                      | Windows 原生 API、WebView2 与凭据管理集成              | Apache-2.0 OR MIT           | https://github.com/microsoft/windows-rs          |
| **objc2 / objc2-app-kit / objc2-foundation**                  | macOS 原生窗口与视觉效果集成                           | MIT                         | https://github.com/madsmtm/objc2                 |

### 2.2 前端框架与 UI 生态

| 组件名称                                            | 用途                                           | 许可证           | 项目地址                                    |
| :-------------------------------------------------- | :--------------------------------------------- | :--------------- | :------------------------------------------ |
| **React / React DOM**                               | 前端组件化界面框架                             | MIT              | https://github.com/facebook/react           |
| **Vite / TypeScript**                               | 前端开发服务器、打包器与类型系统               | MIT / Apache-2.0 | https://github.com/vitejs/vite              |
| **Tailwind CSS / tailwindcss-animate**              | 实用优先 CSS 样式体系                          | MIT              | https://github.com/tailwindlabs/tailwindcss |
| **Radix UI (`@radix-ui/react-*`)**                  | 无障碍基础交互原语（弹窗、菜单、开关、提示等） | MIT              | https://github.com/radix-ui/primitives      |
| **Lucide React (`lucide-react`)**                   | 矢量图标库                                     | ISC              | https://github.com/lucide-icons/lucide      |
| **TanStack Query & Virtual (`@tanstack/*`)**        | 异步状态管理与大列表虚拟滚动                   | MIT              | https://github.com/TanStack/query           |
| **Recharts**                                        | 用量统计与账单可视化图表                       | MIT              | https://github.com/recharts/recharts        |
| **CodeMirror 6 (`@codemirror/*`, `codemirror`)**    | JSON / Markdown / JS 配置文件编辑器            | MIT              | https://github.com/codemirror/dev           |
| **Framer Motion**                                   | 界面动效与过渡动画                             | MIT              | https://github.com/framer/motion            |
| **i18next / react-i18next**                         | 国际化多语言框架                               | MIT              | https://github.com/i18next/i18next          |
| **React Hook Form / Zod / Sonner / cmdk / dnd-kit** | 表单校验、消息提示、命令面板与拖拽排序         | MIT              | https://www.npmjs.com                       |

---

## 3. 商标与品牌声明

- 「诛冬API」、「诛冬AI管家」及相关标识（含 `shu-logo.svg`）归诛冬API（`https://zdai.xyz`）所有。
- 「CC Switch」名称及其原始标识归原作者 Jason Young 所有；本衍生版本已更改 `productName`、`identifier` 与更新通道，与上游官方发布相互独立。
- 如对本声明中的版权归属或开源合规事宜有任何疑问，请通过 https://zdai.xyz 联系维护团队。
