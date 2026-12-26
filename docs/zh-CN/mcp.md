[English](../mcp.md) | 简体中文

# MCP 网关

桌面应用和 CLI 可以把你的 MCP 服务器只运行一份，并共享给所有智能体客户端。客户端连接网关端口
（默认 `18000`）上的 `/mcp`，使用的 API Key 与模型接口相同。代码位于
`crates/lanius-mcp-gateway`。

网关会：

- 在客户端第一次使用时才启动服务器，空闲一段时间（默认 600 秒）后自动停止；
- 让多个客户端共用一个进程，或者按项目、按客户端会话各起一个；
- 用缓存回答 `initialize` 和 `tools/list`，所以客户端连接时不会启动任何进程；
- 支持本地 stdio 服务器、远程 Streamable HTTP 服务器和旧版 HTTP+SSE 服务器，客户端
  看到的始终是 Streamable HTTP 上的普通 JSON。

下文介绍桌面应用的用法。CLI 的用法见 [CLI](#cli)。

## 开启

MCP 默认关闭。在 **设置** 中打开 **MCP 网关** 后，侧边栏会出现 **MCP** 页面，`/mcp`
开始提供服务。关闭后 `/mcp` 会被卸下（请求返回 `404`），所有 MCP 进程停止，已保存的服务器
会保留，下次打开时继续使用。开和关都不会重启网关。

## 管理服务器

打开侧边栏中的 **MCP** 页面。页面分为 **服务器** 和 **连接客户端** 两个标签页，
服务器标签页顶部显示端点地址，可一键复制。

- **添加服务器** 会打开编辑器。可选类型：
  - **本地命令**：可执行文件（如 `uvx`、`npx`）、参数（每行一个）、环境变量和可选的
    工作目录。
  - **远程 URL**：Streamable HTTP 端点；如果是 HTTP+SSE，填写 SSE 流地址并选择
    **HTTP+SSE**。可以附加请求头。
- 点击某一行可以编辑或删除，行上的开关用于启用或停用。
- 每次修改都会保存到 `config.json` 并立即生效，运行中的网关不会重启：没改动的服务器
  保留进程和客户端会话；被修改或删除的服务器会停止并关闭会话，客户端会自动重连。停用的
  服务器会立刻停止，客户端在重新启用前会收到 `503`。

名称只能使用字母、数字、`-`、`_` 和 `.`（最多 64 个字符）。名称既是 URL 路径
（`/mcp/<name>`），也是工具名前缀（`<name>__<tool>`）。

### 共享范围

| 范围 | 实例 | 适用于 |
|---|---|---|
| 共享 | 所有客户端一个 | 无状态服务器，如 fetch、搜索、文档查询 |
| 按项目 | 每个 `?project=` 路径一个，以该目录为工作目录启动。仅限本地命令 | 读取当前项目的服务器，如文件系统、git、代码索引 |
| 按会话 | 每个客户端会话一个，客户端断开时停止 | 有客户端状态的服务器，如浏览器 |

按项目共享的服务器，参数里的 `{project}` 会被替换为项目路径。

## 连接客户端

MCP 页面上的 **连接客户端** 标签页给出了 OpenCode、Claude Code 和 Codex 的配置，地址和
API Key 已经填好，可以直接复制。聚合端点 `http://127.0.0.1:18000/mcp` 会列出所有已启用
服务器的工具，名称为 `<server>__<tool>`。例如 Claude Code：

```sh
claude mcp add --transport http lanius http://127.0.0.1:18000/mcp \
  --header "Authorization: Bearer $PROXY_API_KEY"
```

注意：

- 聚合端点只支持 `tools/list` 和 `tools/call`。需要 prompts 和 resources 时请用
  `/mcp/<server>`。
- 大多数客户端只在连接时读取一次工具列表，添加或启用服务器后需要重新连接。
- 按项目共享的服务器只有在 URL 带上项目路径时才会出现，例如
  `http://127.0.0.1:18000/mcp?project=/Users/me/work/repo`。

## 设置热重载

**设置** 页面的修改同样不需要重启。网关用保存后的设置（凭据、区域、超时、API Key）构建
新的状态，之后开始的请求都使用它；正在进行的请求（包括流式响应）在旧状态上完成。修改端口
或局域网访问时，会先绑定新地址再关闭旧地址。如果新地址绑定失败，网关继续在旧地址上运行，
页面会提供 **重启服务** 作为备用方案。

## CLI

`lanius` 从配置文件（`--config <file>` 或 `LANIUS_CONFIG`）读取 MCP 服务器，文件格式与桌面应用的 `config.json` 相同。可以直接指向桌面应用的配置文件，也可以只写需要的键：

```json
{
  "proxy_api_key": "your-client-api-key",
  "kiro_api_key": "ksk_...",
  "mcp_enabled": true,
  "mcp": {
    "idle_timeout": 600,
    "servers": {
      "fetch": { "command": "uvx", "args": ["mcp-server-fetch"] },
      "files": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "{project}"], "scope": "project" },
      "docs": { "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer x" } }
    }
  }
}
```

服务器字段与桌面应用的编辑器一致：本地命令使用 `command`、`args`、`env`、`cwd`；远程服务器使用 `url`、`transport`（`http` 或 `sse`）和 `headers`；另外还有 `enabled`、`scope`（`shared`、`project` 或 `session`）、`idle_timeout` 和 `cache_lists`。`mcp` 中还可以设置 `session_ttl` 和 `request_timeout`（秒）。`mcp_enabled` 默认为 `false`。

`kill -HUP <pid>` 会重新读取文件，效果与在 MCP 页面中修改相同：未改动的服务器保留其进程和会话。`SIGTERM` 和 Ctrl-C 会在退出前停止所有 MCP 进程。Windows 不支持 SIGHUP。

长期运行的服务器请参考 [systemd 用户服务部署指南](deployment.md)。在容器中运行时，挂载该文件并设置 `LANIUS_CONFIG`，详见 [container.md](container.md#配置文件与-mcp)。MCP 命令（`uvx`、`npx` 等）必须存在于镜像中；默认的 distroless 镜像不包含这些命令，因此只适合远程 `url` 服务器，否则请自行构建镜像。

## 安全

MCP 服务器通常可以执行命令、读取文件，请像对待 shell 一样对待网关端口。

- `/mcp` 与模型接口使用同一个 API Key。拿到 Key 的人可以调用所有已启用的 MCP 服务器。
- 除非其他设备需要连接，否则保持 **允许局域网访问** 关闭。
- `Origin` 不是 `localhost`、`127.0.0.1` 或 `::1` 的浏览器请求会被拒绝，以防 DNS 重绑定。
- 远程服务器的请求头只会发送给该服务器的 URL。

## 限制

- 客户端只会收到普通 JSON 响应，进度通知和 `list_changed` 推送不会转发。
- 服务器发给客户端的请求（`sampling`、`elicitation`）会被拒绝；`roots/list` 由网关用
  项目路径（或空列表）回答。
- 会话只保存在内存中。应用退出后客户端会收到 `404` 并重新 initialize，MCP 客户端会自动处理。
- 本地命令的进程组清理（让 `npx`/`uvx` 的子进程一起退出）只在 Unix 上有效；在 Windows 上
  只会停止直接启动的子进程。
