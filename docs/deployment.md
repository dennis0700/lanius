English | [简体中文](zh-CN/deployment.md)

# Deploying `lanius-cli` on Linux with systemd

This guide installs the headless gateway (`lanius`) in a normal user's home
directory and runs it as a systemd **user** service. Nothing is written
outside `$HOME`, and only one step (enabling lingering) needs `sudo`.

A user service runs with that user's permissions, so the MCP servers it starts
(codegraph, `npx`, `uvx`, ...) can use the same tools, caches and project
directories as the user. Run it under the account that owns those projects,
or under a dedicated login account if the gateway should be isolated.

Layout used throughout:

| Path | Contents |
|---|---|
| `~/.local/bin/lanius` | The binary |
| `~/.config/lanius/config.json` | Settings and MCP servers (desktop app format), mode `600` |
| `~/.config/lanius/lanius.env` | Optional environment overrides, mode `600` |
| `~/.config/systemd/user/lanius.service` | systemd user unit |

## Prerequisites

- Linux on `x86_64` (amd64) or `aarch64` (arm64), with systemd.
- A normal user account. `sudo` is needed once, for `loginctl enable-linger`.
- Valid Kiro credentials produced elsewhere (Kiro desktop app or
  `kiro-cli login`). Lanius only reads and refreshes existing credentials; it
  cannot log in by itself. See [auth.md](auth.md).

Run every command below as that user, not as root.

## 1. Get the binary

### Option A: prebuilt release (recommended)

The [Linux build workflow](../.github/workflows/linux-build.yml) publishes a
fully static musl binary for each `cli-vX.Y.Z` tag. It has no runtime dependencies
(no glibc, no OpenSSL), so it runs on any distribution.

```sh
VERSION=1.0.1   # the CLI release you want, without the "cli-v" prefix
case "$(uname -m)" in
  x86_64)        ARCH=x64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) echo "unsupported architecture: $(uname -m)"; exit 1 ;;
esac

NAME="lanius-cli-${VERSION}-linux-${ARCH}"
curl -fLO "https://github.com/dennis0700/lanius/releases/download/cli-v${VERSION}/${NAME}.tar.gz"
tar xzf "${NAME}.tar.gz"
cd "${NAME}"    # contains: lanius, lanius.service, lanius.env.example
```

### Option B: build from source

Requires Rust 1.97+:

```sh
git clone https://github.com/dennis0700/lanius.git
cd lanius
cargo build --release -p lanius-cli
# binary: target/release/lanius
# unit/env templates: deploy/systemd/lanius.service, deploy/lanius.env.example
```

To produce the same static binary as CI (e.g. cross-compiling from another
machine), install [`cargo-zigbuild`](https://github.com/rust-cross/cargo-zigbuild)
and zig, then:

```sh
rustup target add x86_64-unknown-linux-musl   # or aarch64-unknown-linux-musl
cargo zigbuild --release -p lanius-cli --target x86_64-unknown-linux-musl
# binary: target/x86_64-unknown-linux-musl/release/lanius
```

The remaining steps assume `lanius`, `lanius.service`, and
`lanius.env.example` are in the current directory; adjust paths if you built
from source.

## 2. Install

```sh
install -D -m 755 lanius ~/.local/bin/lanius
install -d -m 700 ~/.config/lanius
install -D -m 644 lanius.service ~/.config/systemd/user/lanius.service
```

Most distributions put `~/.local/bin` on `PATH` for login shells; otherwise
add it, so `lanius probe` and `lanius update` work from a shell.

## 3. Configure

Settings go in `~/.config/lanius/config.json`, which has the same format as
the desktop app's `config.json`. You can copy that file from a desktop
machine; desktop-only keys such as `language` are ignored. Fix any paths in
it that point to the other machine (`kiro_cli_db_file`, `kiro_creds_file`,
MCP `command`s).

A minimal file:

```sh
openssl rand -hex 32   # a strong client key
```

```json
{
  "proxy_api_key": "<the value generated above>",
  "auth_method": "api_key",
  "kiro_api_key": "ksk_xxxxxxxx",
  "kiro_region": "us-east-1",
  "server_host": "127.0.0.1",
  "server_port": 18000,
  "log_level": "INFO"
}
```

```sh
chmod 600 ~/.config/lanius/config.json
```

Notes:

- Every key is optional. The keys and the environment variables that
  override them are listed in
  [configuration.md](configuration.md#config-file-cli).
- `server_host: "127.0.0.1"` keeps the gateway on this host. `0.0.0.0`
  exposes it, and `/mcp` with it, on every interface; only do that behind a
  firewall. Lanius serves plain HTTP, so put a TLS terminating reverse proxy
  (nginx, Caddy, etc.) in front of it for any traffic that leaves the host.
- `~/.config/lanius/lanius.env` (template: `lanius.env.example`) is optional.
  Values set there override `config.json`, which is useful to keep secrets in
  a separate file. Syntax is `KEY=value`, one per line, without `export`.
  Don't set the same setting in both places: a reload re-reads only
  `config.json`, so the value in `lanius.env` keeps winning.

### Credentials

Pick one source and select it with `auth_method` (the precedence when
`auth_method` is absent is described in [auth.md](auth.md)):

- **`api_key`** (recommended for servers): a `ksk_...` key generated at
  [app.kiro.dev](https://app.kiro.dev), in `kiro_api_key`. It is never
  refreshed or written to disk. `kiro_region` must match the region the key
  was issued for; a `upstream rejected KIRO_API_KEY (403)` log line means the
  key is invalid/revoked or the region doesn't match.
- **Multiple API keys**: put comma-separated keys in `kiro_api_key`.
  Requests are assigned by a hash of their session identifier and stay on
  that key; an upstream authentication, network, rate-limit, server, or
  first-stream failure advances the session to another key. Supply keys from
  the same region. Send `x-session-id` for explicit affinity; OpenAI `user`,
  Anthropic `metadata.user_id`, or the first user message provide fallbacks.

  To check the credit usage of every key, run
  `lanius --config ~/.config/lanius/config.json usage` (add `--json` for an
  array of `{"index", "key", "usage"}` or `{"index", "key", "error"}`
  entries). A failing key shows an `error` line without hiding the others; the
  command only exits non-zero if every key fails.
- **`cli_db`**: `kiro_cli_db_file` pointing at a `kiro-cli` SQLite database,
  for example `/home/<user>/.local/share/kiro-cli/data.sqlite3`. With
  `auth_method: "cli_db"` the database is opened read-only, as in the desktop
  app, so Lanius never writes into kiro-cli's own file.
- **`creds_file`**: `kiro_creds_file` pointing at a Kiro JSON token file
  (the Kiro default is `~/.aws/sso/cache/kiro-auth-token.json`). Lanius writes
  refreshed tokens back to it.
- **`refresh_token`**: a refresh token in `refresh_token`.

Use absolute paths in `config.json`. `~` is only expanded in the
`KIRO_CREDS_FILE` and `KIRO_CLI_DB_FILE` environment variables.

### MCP servers

Set `mcp_enabled` and add servers under `mcp`; see
[mcp.md](mcp.md#cli). MCP servers inherit the unit's `PATH`, which the shipped
unit sets to `~/.local/bin:/usr/local/bin:/usr/bin:/bin`. If a command lives
elsewhere (for example `~/.cargo/bin` or an nvm directory), use its absolute
path in `command` or extend `PATH` in a drop-in.

## 4. Verify before enabling

Run a live probe with the same settings the service will use. This catches
bad credentials or config before systemd starts restarting a failing process:

```sh
lanius --config ~/.config/lanius/config.json probe "hello"
```

If you use `lanius.env`, load it first:
`(set -a; . ~/.config/lanius/lanius.env; set +a; lanius --config ~/.config/lanius/config.json probe "hello")`.

## 5. Start the user service

```sh
systemctl --user daemon-reload
systemctl --user enable --now lanius
```

User services normally stop when the user's last session ends and start
only at login. To keep Lanius running after you log out and start it at
boot, enable lingering once:

```sh
sudo loginctl enable-linger "$USER"
```

Check it:

```sh
systemctl --user status lanius
journalctl --user -u lanius -f              # follow logs
curl -fsS http://127.0.0.1:18000/health      # unauthenticated health check
curl -fsS http://127.0.0.1:18000/v1/models \
  -H "Authorization: Bearer <proxy_api_key>"
```

If `systemctl --user` fails with `Failed to connect to bus`, you are in a
shell without a user session (for example after `su`). Log in directly or
over SSH as that user.

The shipped unit ([`deploy/systemd/lanius.service`](../deploy/systemd/lanius.service)):

- runs `~/.local/bin/lanius --config ~/.config/lanius/config.json`, with
  optional overrides from `~/.config/lanius/lanius.env`;
- starts after the network is online and restarts on failure;
- reloads `config.json` on `systemctl --user reload lanius` (SIGHUP);
- stops with `SIGTERM`, on which Lanius stops its MCP processes and shuts
  down gracefully (`KillMode=mixed` cleans up anything left after 30 s).

Logs go to stdout/stderr and end up in the user journal. With `DEBUG_MODE`
enabled, debug dumps go to `DEBUG_DIR` (default `debug_logs`), relative to
`WorkingDirectory`, so `~/.config/lanius/debug_logs`.

### Applying changes

After editing `config.json`:

```sh
systemctl --user reload lanius
```

The new settings apply without dropping connections. Unchanged MCP servers
keep their processes and sessions. If the new settings are invalid or the new
address cannot be bound, the error is logged and the old settings stay in
effect; check `journalctl --user -u lanius -n 20`. Changes to `lanius.env` and to
`log_level` need `systemctl --user restart lanius`.

### Customizing the unit

Use a drop-in instead of editing the unit file, so upgrades that replace
`lanius.service` keep your changes:

```sh
systemctl --user edit lanius
```

For example, to add a directory to `PATH` for MCP servers:

```ini
[Service]
Environment=PATH=%h/.local/bin:%h/.cargo/bin:/usr/local/bin:/usr/bin:/bin
```

Then `systemctl --user restart lanius`.

Ports below 1024 need privileges a user service cannot get. Keep Lanius on a
high port and put a reverse proxy in front of it.

## Upgrading

### Option A: `lanius update` (recommended)

The binary can update itself in place. No `sudo` is needed, since the binary
lives in your home directory:

```sh
lanius update           # checks GitHub Releases, prompts, then installs
lanius update --check   # only report whether a newer version exists
lanius update -y        # skip the confirmation prompt (e.g. in scripts)
systemctl --user restart lanius
```

`update` downloads the release archive for your platform from GitHub,
verifies it against a `minisign` signature embedded in the binary (see
`deploy/lanius-release.pub`), and atomically replaces the binary, refusing to
proceed if the signature doesn't match or `~/.local/bin` isn't writable. It
never touches `lanius.service`, `config.json` or `lanius.env`, and it does
*not* restart the service. A backup of the previous binary is kept at
`~/.local/bin/lanius.old`. Running inside a container is refused, since the
update would not survive a restart there; rebuild or re-pull the image
instead.

### Option B: manual

```sh
# In the extracted directory of the new release:
install -m 755 lanius ~/.local/bin/lanius.new
mv ~/.local/bin/lanius ~/.local/bin/lanius.old
mv ~/.local/bin/lanius.new ~/.local/bin/lanius
systemctl --user restart lanius
systemctl --user status lanius
```

If the new release changes `lanius.service`, copy it to
`~/.config/systemd/user/` and run `systemctl --user daemon-reload` before
restarting. To roll back, move `lanius.old` back into place and restart.

## Uninstalling

This removes the service, the binary, **and the configuration and
credentials** in `~/.config/lanius`:

```sh
systemctl --user disable --now lanius
rm ~/.config/systemd/user/lanius.service
rm -rf ~/.config/systemd/user/lanius.service.d
systemctl --user daemon-reload
rm -f ~/.local/bin/lanius ~/.local/bin/lanius.old
rm -rf ~/.config/lanius
```

If nothing else needs lingering: `sudo loginctl disable-linger "$USER"`.

### Migrating from the system-wide `/opt/lanius` layout

Earlier versions of this guide installed a system service under
`/opt/lanius` running as a `lanius` system user. To move to the user service:

1. Write `~/.config/lanius/config.json`, or copy `/opt/lanius/lanius.env` to
   `~/.config/lanius/lanius.env` (mode `600`); both work. Copy any
   credentials file it references into your home directory and update the
   path.
2. Install the binary and unit as in steps 2 and 5, but don't start it yet.
3. Stop the old service, then start the new one:

   ```sh
   sudo systemctl disable --now lanius
   systemctl --user enable --now lanius
   ```

4. Once the new service works, remove the old files:

   ```sh
   sudo rm -rf /etc/systemd/system/lanius.service /etc/systemd/system/lanius.service.d /opt/lanius
   sudo rm -f /usr/local/bin/lanius
   sudo systemctl daemon-reload
   sudo userdel lanius
   ```

## Troubleshooting

| Symptom | Likely cause |
|---|---|
| `Failed to connect to bus` | No user session in this shell (for example after `su`). Log in as the user directly. |
| Service stops after logout | Lingering is off. Run `sudo loginctl enable-linger "$USER"`. |
| `status=203/EXEC` | Wrong architecture binary, missing execute bit, or `/home` mounted `noexec`. Check with `file ~/.local/bin/lanius`. |
| Exits immediately, log mentions `PROXY_API_KEY` | Config validation failed. The key is required, can't be empty, and can't be an example value from the docs. |
| Exits immediately, log mentions `config file` | `config.json` is missing, not valid JSON, has a wrongly typed value, or an invalid MCP server. The message names the problem. |
| MCP server fails with `No such file or directory` | Its command is not on the unit's `PATH`. Use an absolute path or extend `PATH` in a drop-in. |
| `Address already in use` | Another process owns the port. Find it with `ss -ltnp`. |
| Upstream 401/403 in logs | Credentials expired or were revoked. Log in again elsewhere and copy the new file. |
| Not reachable from other hosts | `server_host` is `127.0.0.1`, or a firewall is blocking the port. |

Use `journalctl --user -u lanius -n 200 --no-pager` for recent logs. Set
`log_level` to `DEBUG` and restart for more detail.
