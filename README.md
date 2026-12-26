English | [简体中文](README.zh-CN.md)

# Lanius

Lanius lets you use Kiro from any client that speaks the OpenAI or Anthropic
API, such as SDKs, chat apps and coding agents like Claude Code, Codex and
OpenCode. It runs on your computer or server, signs in to Kiro with your
account, and exposes OpenAI- and Anthropic-compatible endpoints on
`http://127.0.0.1:18000`.

Lanius comes in two forms:

- **Desktop app** (`lanius-desktop`) for macOS and Windows. It runs Lanius in
  the background with a tray icon and shows status, credit usage, models,
  MCP servers and logs.
- **CLI** (`lanius`) for Linux servers, Docker and scripts. It is configured
  with environment variables.

![Lanius desktop app](desktop-ui.png)

## Install

Download a release from
[GitHub Releases](https://github.com/dennis0700/lanius/releases):

| Platform | File |
|---|---|
| macOS (Apple Silicon) | `lanius-desktop-<version>-macos-arm64.dmg` |
| Windows (x64) | `lanius-desktop-<version>-windows-x64.zip` (portable, unzip anywhere and run `lanius-desktop.exe`) |
| Linux CLI (x86_64 / arm64) | `lanius-cli-<version>-linux-x64.tar.gz` / `lanius-cli-<version>-linux-arm64.tar.gz` |

The macOS app is not notarized. The first time, right-click it and choose
**Open**, or run `xattr -dr com.apple.quarantine /Applications/Lanius.app`.

The Linux archive contains a static binary that runs on any distribution,
plus a systemd unit and an environment file template. See the
[systemd guide](docs/deployment.md). For Docker and Kubernetes, see the
[container guide](docs/container.md).

To build from source, clone this repository and run
`cargo build --release -p lanius-cli` (Rust 1.97 or later) or
`cargo build --release -p lanius-gui` (Rust 1.97 or later).

## Desktop app

### First run

1. Open Lanius. On first launch it creates an API key for your clients and
   looks for an existing Kiro CLI login or Kiro credentials file.
2. Open **Settings** and check the Kiro credentials. Pick one method:
   **Kiro CLI database**, **Credentials file**, **Refresh token**, or
   **Kiro API key** (a `ksk_...` key from [app.kiro.dev](https://app.kiro.dev)).
   The desktop app accepts one Kiro API key.
3. On the **Dashboard**, click **STOPPED** to start the server. It changes to
   **ONLINE**.
4. Copy a code example from the Dashboard into your client, or follow
   [Connect a client](#connect-a-client).

### Pages

- **Dashboard**: the large **ONLINE** / **STOPPED** label is the start/stop
  button. While the server runs, a ring shows the percentage of Kiro credits
  used this period. Hover over it to see your plan, credits used and the
  limit, whether overage is on, and the reset date. Click it to refresh. Below
  are ready-to-copy examples for Chat Completions, Responses and Anthropic in
  cURL, Python and TypeScript, filled in with your address and key.
- **Models**: the models your account can use, with a copy button for each
  model id. Turn a model's switch off to hide it from clients and reject
  requests for it. Turn it back on at any time. The list loads while the
  server is running.
- **MCP**: shown when **MCP gateway** is on in Settings. Add MCP servers once
  and share them with every client at `/mcp`. See the
  [MCP gateway guide](docs/mcp.md).
- **Logs**: server output. Pause or resume live scrolling, export the logs to
  a text file, or clear them. Set the minimum level in Settings.
- **Settings**: Kiro credentials, language, launch at login, start the server
  on launch, automatic update checks, MCP gateway, log level, the client API
  key (show, copy or generate a new one), LAN access, server port, and
  updates.

Every change in Settings is saved and applied right away; there is no Save
button. Text fields are saved when you press Enter or leave the field. A
running server picks up the change without a restart. If a new port cannot be
used, the server keeps running on the old one and Settings shows a
**Restart server** button.

### Tray

Closing the window does not quit Lanius. It keeps running in the tray (menu
bar on macOS), and clients stay connected. Use the tray menu to show the
window, start, stop or restart the server, or see credit usage. To quit, choose
**Quit** in the tray menu or press Cmd-Q.

Settings and MCP servers are stored in `~/.config/lanius` on macOS
and Linux, and in `%APPDATA%\lanius` on Windows.

## CLI

The CLI reads its settings from environment variables, and from a `.env` file
in the working directory if there is one. Set a client API key and one Kiro
credential, then start it:

```sh
export PROXY_API_KEY="$(openssl rand -hex 32)"
export KIRO_API_KEY="ksk_your_kiro_key"
export KIRO_REGION="us-east-1"

lanius
```

It listens on `127.0.0.1:18000` until you press Ctrl-C or it receives
`SIGTERM`.

The CLI can also read a JSON config file in the same format as the desktop
app's `config.json`: pass `--config <file>` or set `LANIUS_CONFIG`. You can
point it at the desktop app's own file. Desktop-only settings such as the
language are ignored, and environment variables override the file. The MCP
gateway (`mcp_enabled` and `mcp`) is configured only in this file, see the
[MCP gateway guide](docs/mcp.md#cli). On Linux and macOS, `kill -HUP <pid>`
reloads the file without a restart.

### Commands

| Command | What it does |
|---|---|
| `lanius` | Start the server. |
| `lanius probe ["prompt"]` | Send one test request to Kiro with the current settings and print the reply. The prompt defaults to `Hello`. |
| `lanius usage [--json]` | Show credit usage for each configured Kiro API key or account. |
| `lanius models [--json]` | List the models clients can request. |
| `lanius update [--check] [-y] [--version X.Y.Z]` | Download and install a newer release. `--check` only reports, `-y` skips the prompt, `--version` installs a specific version (for example to roll back). |
| `lanius --version`, `lanius --help` | Show the version or help. |

### Essential settings

| Variable | Default | Purpose |
|---|---|---|
| `PROXY_API_KEY` | none, required | The key clients must send. Lanius refuses to start without it or with an example value. |
| `KIRO_API_KEY` | | One or more comma-separated `ksk_...` keys. Recommended for servers. With several keys, sessions are spread across them and fail over when one is out of credits or failing. |
| `KIRO_CLI_DB_FILE` | | Path to a Kiro CLI login database. |
| `KIRO_CREDS_FILE` | | Path to a Kiro credentials JSON file. |
| `REFRESH_TOKEN` | | A Kiro refresh token. |
| `KIRO_REGION` | `us-east-1` | Must match the region of your Kiro key or account. |
| `SERVER_HOST` | `127.0.0.1` | Address to listen on. `0.0.0.0` listens on every network interface. |
| `SERVER_PORT` | `18000` | Port to listen on. |
| `EXCLUDED_MODELS` | | Comma-separated model names or `*` patterns to turn off, for example `qwen3-*,glm-5`. |
| `VPN_PROXY_URL` | | HTTP or SOCKS5 proxy for requests to Kiro. |
| `LOG_LEVEL` | `INFO` | Log verbosity. |

Set one credential. A Kiro API key takes priority over the others. Lanius
reads and refreshes existing credentials but cannot log in by itself, so log in
with Kiro or the Kiro CLI first if you use a file or database. All settings are
listed in the [configuration reference](docs/configuration.md).

## Connect a client

Use the address and client API key (`PROXY_API_KEY`, or the key in the
desktop app's Settings), not your Kiro key. Send it as
`Authorization: Bearer <key>` or `x-api-key: <key>`. Replace `127.0.0.1` with
the server's address if Lanius runs on another machine.

| Client type | Base URL | Endpoints |
|---|---|---|
| OpenAI-compatible | `http://127.0.0.1:18000/v1` | `POST /v1/chat/completions`, `POST /v1/responses`, `GET /v1/models` |
| Anthropic-compatible | `http://127.0.0.1:18000` | `POST /v1/messages`, `POST /v1/messages/count_tokens` |

Model names come from `GET /v1/models` (or the Models page), for example
`claude-sonnet-4.6`. Lanius also accepts common spellings such as
`claude-sonnet-4-6`.

```sh
curl http://127.0.0.1:18000/v1/chat/completions \
  -H "Authorization: Bearer $PROXY_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"claude-sonnet-4.6","messages":[{"role":"user","content":"Hello"}]}'
```

`GET /health` checks that Lanius is up and needs no key. `GET /usage` and
`GET /account` return the account's credit usage.

### Claude Code

```sh
export ANTHROPIC_BASE_URL="http://127.0.0.1:18000"
export ANTHROPIC_AUTH_TOKEN="$PROXY_API_KEY"
claude
```

### Codex CLI

Codex uses the Responses API. Add a provider to `~/.codex/config.toml`:

```toml
model = "claude-sonnet-4.6"
model_provider = "lanius"

[model_providers.lanius]
name = "Lanius"
base_url = "http://127.0.0.1:18000/v1"
env_key = "LANIUS_API_KEY"
wire_api = "responses"
```

Then start Codex with the key in that variable:

```sh
export LANIUS_API_KEY="$PROXY_API_KEY"
codex
```

### Other clients

For OpenCode, the OpenAI and Anthropic SDKs, and similar tools, set the base
URL from the table above and use the client API key as the API key.

## Security

- Use a long random client API key and keep it private. Do not reuse an
  example value.
- Keep Kiro credentials and the client API key out of Git, screenshots, logs
  and issue reports. On a server, keep them in an environment file only the
  service user can read.
- Listen on `127.0.0.1` (the default) unless other devices must connect. In
  the desktop app, leave **Allow LAN access** off unless you need it.
- Lanius serves plain HTTP. If traffic leaves the machine or cluster, put a
  reverse proxy, Ingress or gateway with TLS in front of it.
- Every endpoint except `/` and `/health` requires the client API key,
  including `/mcp`. MCP servers can often run commands and read files, so
  anyone with the key can too.

## Updating

- **Desktop app**: Lanius checks for updates once a day while **Check for
  updates automatically** is on. Use **Check now** in Settings at any time.
  When an update is available, click **Update and restart** in Settings or the
  version button in the sidebar. On macOS the app installs the update and
  restarts. On Windows it opens the release page so you can download the new
  zip.
- **CLI**: run `lanius update`. Updates are verified against the release
  signing key before they are installed. Restart the service afterwards. In a
  container, pull or build a new image instead.

### Upgrading to 1.0.0

Versions before 1.0.0 cannot update themselves to 1.0.0, because the release
file names changed in 1.0.0. Download 1.0.0 from
[GitHub Releases](https://github.com/dennis0700/lanius/releases) and install
it manually once:

- **macOS**: open the `.dmg` and drag Lanius into Applications, replacing
  the old app.
- **Windows**: unzip the new zip over the old folder.
- **CLI**: replace the `lanius` binary with the one from the new archive,
  then restart the service. See the [systemd guide](docs/deployment.md).

On macOS, 1.0.0 also stores its settings in a new location, so the settings
are empty after upgrading from an older version. Either enter them again in
Settings, or quit Lanius and copy the old configuration file to the new
location:

```sh
mkdir -p ~/.config/lanius
cp ~/Library/Application\ Support/lanius/config.json ~/.config/lanius/config.json
```

From 1.0.0 on, updates work as described above.

## Documentation

- [Linux with systemd](docs/deployment.md)
- [Docker and Kubernetes](docs/container.md)
- [Configuration reference](docs/configuration.md)
- [MCP gateway](docs/mcp.md)
- [Technical documentation](docs/README.md): architecture, request handling,
  authentication, streaming and testing

## License

AGPL-3.0. See [LICENSE](LICENSE).
