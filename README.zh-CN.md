[English](README.md) | 简体中文

# Lanius

Lanius 让任何支持 OpenAI 或 Anthropic API 的客户端都能使用 Kiro，例如各类 SDK、聊天应用，以及 Claude Code、Codex、OpenCode 等编程智能体。它运行在你的电脑或服务器上，用你的账户登录 Kiro，并在 `http://127.0.0.1:18000` 上提供兼容 OpenAI 和 Anthropic 的接口。

Lanius 有两种形式：

- **桌面应用**（`lanius-desktop`），支持 macOS 和 Windows。它在后台运行并显示托盘图标，可以查看状态、额度用量、模型、MCP 服务器和日志。
- **CLI**（`lanius`），用于 Linux 服务器、Docker 和脚本，通过环境变量配置。

![Lanius 桌面应用](desktop-ui.png)

## 安装

从 [GitHub Releases](https://github.com/dennis0700/lanius/releases) 下载：

| 平台 | 文件 |
|---|---|
| macOS（Apple Silicon） | `lanius-desktop-<version>-macos-arm64.dmg` |
| Windows（x64） | `lanius-desktop-<version>-windows-x64.zip`（便携版，解压到任意位置后运行 `lanius-desktop.exe`） |
| Linux CLI（x86_64 / arm64） | `lanius-cli-<version>-linux-x64.tar.gz` / `lanius-cli-<version>-linux-arm64.tar.gz` |

macOS 应用未经过公证。首次打开时请右键点击应用并选择 **打开**，或者运行 `xattr -dr com.apple.quarantine /Applications/Lanius.app`。

Linux 压缩包中是一个可在任意发行版上运行的静态二进制文件，另附 systemd 单元和环境变量文件模板，详见 [systemd 部署指南](docs/zh-CN/deployment.md)。Docker 和 Kubernetes 请参阅 [容器部署指南](docs/zh-CN/container.md)。

从源码构建：克隆本仓库后运行 `cargo build --release -p lanius-cli`（需要 Rust 1.97 或更高版本）或 `cargo build --release -p lanius-gui`（需要 Rust 1.97 或更高版本）。

## 桌面应用

### 首次运行

1. 打开 Lanius。首次启动时，它会为客户端生成一个 API 密钥，并查找本机已有的 Kiro CLI 登录或 Kiro 凭证文件。
2. 打开 **设置**，确认 Kiro 凭据。可选方式有 **Kiro CLI 数据库**、**凭证文件**、**刷新令牌** 和 **Kiro API Key**（在 [app.kiro.dev](https://app.kiro.dev) 创建的 `ksk_...` Key）。桌面应用只接受一个 Kiro API Key。
3. 在 **仪表盘** 上点击 **STOPPED** 启动服务，状态会变为 **ONLINE**。
4. 从仪表盘复制一段代码示例到客户端，或者参阅 [连接客户端](#连接客户端)。

### 页面

- **仪表盘**：大号的 **ONLINE** / **STOPPED** 标签就是启动/停止按钮。服务运行时，圆环显示本周期已用的 Kiro 额度百分比。鼠标悬停可查看订阅计划、已用额度和上限、是否开启超额使用以及重置日期，点击圆环可刷新。下方是已填好地址和密钥的示例代码，涵盖 Chat Completions、Responses 和 Anthropic 三种接口，以及 cURL、Python 和 TypeScript 三种写法。
- **模型**：你的账户可用的模型，每个模型 id 旁都有复制按钮。关闭某个模型的开关后，客户端将看不到它，针对它的请求也会被拒绝，随时可以重新打开。服务运行时才会加载列表。
- **MCP**：在设置中打开 **MCP 网关** 后出现。MCP 服务器只需添加一次，就能在 `/mcp` 上共享给所有客户端。详见 [MCP 网关说明](docs/zh-CN/mcp.md)。
- **日志**：服务输出。可以暂停或恢复实时滚动、把日志导出为文本文件，或清空日志。最低日志级别在设置中调整。
- **设置**：Kiro 凭据、语言、开机自启动、启动时自动开启服务、自动检查更新、MCP 网关、日志级别、客户端 API 密钥（显示、复制或重新生成）、局域网访问、服务器端口和更新。

设置页的所有修改都会立即保存并生效，没有“保存”按钮。文本框在按下回车或离开输入框时保存。运行中的服务无需重启即可应用修改。如果新端口无法使用，服务会继续在原端口运行，设置页会显示 **重启服务** 按钮。

### 托盘

关闭窗口不会退出 Lanius。它会继续在托盘（macOS 上为菜单栏）中运行，客户端连接不受影响。通过托盘菜单可以显示窗口、启动、停止或重启服务，以及查看额度用量。要退出，请在托盘菜单中选择 **退出**，或按 Cmd-Q。

设置和 MCP 服务器保存在 `~/.config/lanius`（macOS 和 Linux）或 `%APPDATA%\lanius`（Windows）中。

## CLI

CLI 从环境变量读取配置；如果工作目录中有 `.env` 文件，也会读取它。设置客户端 API 密钥和一种 Kiro 凭据后启动：

```sh
export PROXY_API_KEY="$(openssl rand -hex 32)"
export KIRO_API_KEY="ksk_your_kiro_key"
export KIRO_REGION="us-east-1"

lanius
```

服务监听 `127.0.0.1:18000`，直到你按下 Ctrl-C 或进程收到 `SIGTERM`。

CLI 也可以读取与桌面应用 `config.json` 格式相同的 JSON 配置文件：传入 `--config <file>` 或设置 `LANIUS_CONFIG`，也可以直接指向桌面应用自己的配置文件。界面语言等仅桌面应用使用的设置会被忽略，环境变量优先于文件中的值。MCP 网关（`mcp_enabled` 和 `mcp`）只能在该文件中配置，见 [MCP 网关指南](docs/zh-CN/mcp.md#cli)。在 Linux 和 macOS 上，`kill -HUP <pid>` 会重新读取该文件，无需重启。

### 命令

| 命令 | 作用 |
|---|---|
| `lanius` | 启动服务。 |
| `lanius probe ["prompt"]` | 用当前配置向 Kiro 发送一次测试请求并打印回复。prompt 默认为 `Hello`。 |
| `lanius usage [--json]` | 显示每个已配置的 Kiro API Key 或账户的额度用量。 |
| `lanius models [--json]` | 列出客户端可以请求的模型。 |
| `lanius update [--check] [-y] [--version X.Y.Z]` | 下载并安装新版本。`--check` 只检查不安装，`-y` 跳过确认，`--version` 安装指定版本（例如用于回滚）。 |
| `lanius --version`、`lanius --help` | 显示版本或帮助。 |

### 主要配置

| 变量 | 默认值 | 用途 |
|---|---|---|
| `PROXY_API_KEY` | 无，必填 | 客户端必须发送的密钥。未设置或使用示例值时拒绝启动。 |
| `KIRO_API_KEY` | | 一个或多个逗号分隔的 `ksk_...` Key，推荐用于服务器。配置多个 Key 时，会话会分散到各个 Key 上，某个 Key 额度用完或出错时自动切换。 |
| `KIRO_CLI_DB_FILE` | | Kiro CLI 登录数据库的路径。 |
| `KIRO_CREDS_FILE` | | Kiro 凭证 JSON 文件的路径。 |
| `REFRESH_TOKEN` | | Kiro refresh token。 |
| `KIRO_REGION` | `us-east-1` | 必须与 Kiro Key 或账户所在区域一致。 |
| `SERVER_HOST` | `127.0.0.1` | 监听地址。`0.0.0.0` 会监听所有网络接口。 |
| `SERVER_PORT` | `18000` | 监听端口。 |
| `EXCLUDED_MODELS` | | 要关闭的模型名或 `*` 模式，逗号分隔，例如 `qwen3-*,glm-5`。 |
| `VPN_PROXY_URL` | | 访问 Kiro 时使用的 HTTP 或 SOCKS5 代理。 |
| `LOG_LEVEL` | `INFO` | 日志详细程度。 |

只需设置一种凭据，Kiro API Key 优先于其他方式。Lanius 只读取并刷新已有凭据，不能自行登录；如果使用文件或数据库，请先通过 Kiro 或 Kiro CLI 登录。全部配置项见 [配置参考](docs/zh-CN/configuration.md)。

## 连接客户端

使用服务地址和客户端 API 密钥（`PROXY_API_KEY`，或桌面应用设置中的密钥），不要使用 Kiro Key。以 `Authorization: Bearer <key>` 或 `x-api-key: <key>` 发送。如果 Lanius 运行在另一台机器上，把 `127.0.0.1` 换成该机器的地址。

| 客户端类型 | Base URL | 接口 |
|---|---|---|
| OpenAI 兼容 | `http://127.0.0.1:18000/v1` | `POST /v1/chat/completions`、`POST /v1/responses`、`GET /v1/models` |
| Anthropic 兼容 | `http://127.0.0.1:18000` | `POST /v1/messages`、`POST /v1/messages/count_tokens` |

模型名以 `GET /v1/models`（或模型页）为准，例如 `claude-sonnet-4.6`。Lanius 也接受 `claude-sonnet-4-6` 等常见写法。

```sh
curl http://127.0.0.1:18000/v1/chat/completions \
  -H "Authorization: Bearer $PROXY_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"claude-sonnet-4.6","messages":[{"role":"user","content":"Hello"}]}'
```

`GET /health` 用于检查 Lanius 是否在运行，不需要密钥。`GET /usage` 和 `GET /account` 返回账户的额度用量。

### Claude Code

```sh
export ANTHROPIC_BASE_URL="http://127.0.0.1:18000"
export ANTHROPIC_AUTH_TOKEN="$PROXY_API_KEY"
claude
```

### Codex CLI

Codex 使用 Responses API。在 `~/.codex/config.toml` 中添加一个 provider：

```toml
model = "claude-sonnet-4.6"
model_provider = "lanius"

[model_providers.lanius]
name = "Lanius"
base_url = "http://127.0.0.1:18000/v1"
env_key = "LANIUS_API_KEY"
wire_api = "responses"
```

然后在设置了该变量的终端中启动 Codex：

```sh
export LANIUS_API_KEY="$PROXY_API_KEY"
codex
```

### 其他客户端

OpenCode、OpenAI 和 Anthropic SDK 等工具，按上表设置 Base URL，并把客户端 API 密钥填为 API Key 即可。

## 安全提示

- 客户端 API 密钥请使用足够长的随机值并妥善保管，不要沿用示例值。
- 不要把 Kiro 凭据和客户端 API 密钥提交到 Git，也不要出现在截图、日志或 Issue 中。在服务器上，请把它们放在只有服务用户能读取的环境变量文件中。
- 除非其他设备需要连接，否则保持监听 `127.0.0.1`（默认值）。在桌面应用中，非必要时不要打开 **允许局域网访问**。
- Lanius 只提供 HTTP。流量离开本机或集群时，请在前面放置带 TLS 的反向代理、Ingress 或网关。
- 除 `/` 和 `/health` 外，所有接口（包括 `/mcp`）都需要客户端 API 密钥。MCP 服务器通常可以执行命令、读取文件，拿到密钥的人也就能做到这些。

## 更新

- **桌面应用**：开启 **自动检查更新** 后，Lanius 每天检查一次更新；也可以随时在设置中点击 **立即检查**。有新版本时，点击设置中的 **更新并重启** 或侧边栏中的版本按钮。在 macOS 上，应用会自动安装并重启；在 Windows 上，会打开发布页面供你下载新的 zip。
- **CLI**：运行 `lanius update`。安装前会用发布签名密钥校验更新包。安装后请重启服务。在容器中请改为拉取或构建新镜像。

### 升级到 1.0.0

1.0.0 更改了发布文件的命名，所以 1.0.0 之前的版本无法自动更新到 1.0.0。请从 [GitHub Releases](https://github.com/dennis0700/lanius/releases) 下载 1.0.0，手动安装一次：

- **macOS**：打开 `.dmg`，把 Lanius 拖到“应用程序”文件夹，替换旧版本。
- **Windows**：把新的 zip 解压到原来的文件夹，覆盖旧文件。
- **CLI**：用新压缩包中的 `lanius` 替换原来的二进制文件，然后重启服务。详见 [systemd 部署指南](docs/zh-CN/deployment.md)。

在 macOS 上，1.0.0 的配置文件位置也变了，所以从旧版本升级后设置会是空的。可以在设置中重新填写，也可以先退出 Lanius，再把旧配置复制到新位置：

```sh
mkdir -p ~/.config/lanius
cp ~/Library/Application\ Support/lanius/config.json ~/.config/lanius/config.json
```

从 1.0.0 开始，更新方式如上所述。

## 文档

- [Linux systemd 部署](docs/zh-CN/deployment.md)
- [Docker 与 Kubernetes](docs/zh-CN/container.md)
- [配置参考](docs/zh-CN/configuration.md)
- [MCP 网关](docs/zh-CN/mcp.md)
- [技术文档](docs/zh-CN/README.md)：架构、请求处理、认证、流式传输和测试

## 许可证

AGPL-3.0，详见 [LICENSE](LICENSE)。
