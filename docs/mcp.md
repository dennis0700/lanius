English | [简体中文](zh-CN/mcp.md)

# MCP gateway (desktop app)

The desktop app can run your MCP servers once and share them with every agent
client. Clients connect to `/mcp` on the gateway port (`18000` by default)
with the same API key they use for the model API. The code lives in
`crates/lanius-mcp-gateway`.

The gateway:

- starts a server only when a client first uses it, and stops it after it has
  been idle (600 seconds by default);
- shares one process between clients, or keeps one per project or per client
  session;
- answers `initialize` and `tools/list` from cache, so connecting a client
  does not start anything;
- talks to local stdio servers, remote Streamable HTTP servers and legacy
  HTTP+SSE servers, while clients only see plain JSON over Streamable HTTP.

MCP is only in the desktop app. `lanius-cli` does not serve `/mcp`.

## Turning it on

MCP is off by default. Turn on **MCP gateway** in **Settings**. The
**MCP** page then appears in the sidebar and `/mcp` is served. Turning it off
unmounts `/mcp` (requests get `404`) and stops every MCP process; the saved
servers are kept for when you turn it back on. Neither direction restarts the
gateway.

## Managing servers

Open the **MCP** page in the sidebar. Its tabs are **Servers** and **Connect**. The Servers tab shows the endpoint URL with a copy button.

- **Add server** opens the editor. Choose a type:
  - **Local command**: an executable such as `uvx` or `npx`, its arguments
    (one per line), environment variables and an optional working directory.
  - **Remote URL**: a Streamable HTTP endpoint, or an HTTP+SSE stream URL
    with **HTTP+SSE** selected, plus optional request headers.
- Click a row to edit or delete it. The switch on each row enables or
  disables it.
- Every change is saved to `config.json` and applied at once. A running
  gateway is not restarted: servers you did not change keep their processes
  and client sessions. A changed or deleted server is stopped and its
  sessions closed; clients reconnect on their own. Disabling a server stops
  it and its clients get `503` until it is enabled again.

Names may use letters, digits, `-`, `_` and `.` (up to 64 characters). The
name is the URL path (`/mcp/<name>`) and the tool prefix (`<name>__<tool>`).

### Scope

| Scope | Instances | Use for |
|---|---|---|
| Shared | One for all clients | Stateless servers such as fetch, search and docs lookup |
| Per project | One per `?project=` path, started with that directory as its working directory. Local commands only | Servers that read the current project, such as filesystem, git and code indexers |
| Per session | One per client session, stopped when the client disconnects | Servers with per-client state, such as browsers |

`{project}` in the arguments of a per-project server is replaced with the
project path.

## Connecting a client

The **Connect** tab on the MCP page shows ready-to-copy settings
for OpenCode, Claude Code and Codex with your address and API key filled in.
The aggregate endpoint `http://127.0.0.1:18000/mcp` lists the tools of every
enabled server, renamed `<server>__<tool>`. For example, with Claude Code:

```sh
claude mcp add --transport http lanius http://127.0.0.1:18000/mcp \
  --header "Authorization: Bearer $PROXY_API_KEY"
```

Notes:

- The aggregate endpoint supports `tools/list` and `tools/call` only. Use
  `/mcp/<server>` for prompts and resources.
- Most clients read the tool list once when they connect. Reconnect the
  client after adding or enabling servers.
- Per-project servers appear only when the URL carries the project, for
  example `http://127.0.0.1:18000/mcp?project=/Users/me/work/repo`.

## Settings reload

Changes on the **Settings** page also apply without a restart. The gateway
builds new state from the saved settings (credentials, region, timeouts, API
key) and uses it for every request that starts afterwards. Requests already
in flight, including open streams, finish on the old state. When the port or
LAN access changes, the new address is bound first and the old one is closed
after. If the new address cannot be bound, the gateway keeps running on the
old one and the page offers **Restart server** as a fallback.

## Security

MCP servers can usually run commands and read files, so treat the gateway
port like a shell.

- `/mcp` requires the same API key as the model API. Anyone with the key can
  call every enabled MCP server.
- Keep **Allow LAN access** off unless another device needs to connect.
- Browser requests whose `Origin` is not `localhost`, `127.0.0.1` or `::1`
  are rejected, which blocks DNS rebinding.
- Remote server headers are sent only to that server's URL.

## Limitations

- Clients receive plain JSON responses only. Progress notifications and
  `list_changed` pushes are not forwarded.
- Requests that a server sends to a client (`sampling`, `elicitation`) are
  rejected. `roots/list` is answered with the project path, or an empty list.
- Sessions live in memory. After the app quits, clients get `404` and
  initialize again, which MCP clients do automatically.
- Process-group cleanup of local commands (so `npx`/`uvx` children stop too)
  is Unix-only. On Windows only the direct child process is stopped.
