> [English](../deployment.md) | 简体中文

# 在 Linux 上使用 systemd 部署 `lanius-cli`

本指南介绍如何把无界面网关（`lanius`）安装到普通用户的 home 目录，并以 systemd **用户**服务运行。所有文件都放在 `$HOME` 下，只有一步（开启 lingering）需要 `sudo`。

用户服务以该用户的权限运行，所以它启动的 MCP 服务器（codegraph、`npx`、`uvx` 等）可以使用该用户的工具、缓存和项目目录。请在拥有这些项目的账号下运行；如果希望网关与日常账号隔离，可以单独建一个可登录的账号。

全文使用以下目录布局：

| 路径 | 内容 |
|---|---|
| `~/.local/bin/lanius` | 二进制程序 |
| `~/.config/lanius/config.json` | 设置和 MCP 服务器（桌面应用格式），权限 `600` |
| `~/.config/lanius/lanius.env` | 可选的环境变量覆盖，权限 `600` |
| `~/.config/systemd/user/lanius.service` | systemd 用户 unit |

## 前置条件

- 运行 systemd 的 Linux，架构为 `x86_64`（amd64）或 `aarch64`（arm64）。
- 一个普通用户账号。只有 `loginctl enable-linger` 需要执行一次 `sudo`。
- 在其他地方生成的有效 Kiro 凭据（Kiro 桌面应用或 `kiro-cli login`）。Lanius 只会读取并刷新已有凭据，本身无法登录。详见 [auth.md](auth.md)。

下面的所有命令都以该用户身份执行，不要用 root。

## 1. 获取二进制程序

### 方式 A：使用预构建的 Release（推荐）

[Linux 构建工作流](../../.github/workflows/linux-build.yml) 会为每个 `cli-vX.Y.Z` tag 发布完全静态链接的 musl 二进制程序。它没有任何运行时依赖（不依赖 glibc、OpenSSL），可以在任意发行版上运行。

```sh
VERSION=1.0.1   # 需要的 CLI 版本号，不带前缀 "cli-v"
case "$(uname -m)" in
  x86_64)        ARCH=x64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) echo "unsupported architecture: $(uname -m)"; exit 1 ;;
esac

NAME="lanius-cli-${VERSION}-linux-${ARCH}"
curl -fLO "https://github.com/dennis0700/lanius/releases/download/cli-v${VERSION}/${NAME}.tar.gz"
tar xzf "${NAME}.tar.gz"
cd "${NAME}"    # 包含：lanius、lanius.service、lanius.env.example
```

### 方式 B：从源码构建

需要 Rust 1.97+：

```sh
git clone https://github.com/dennis0700/lanius.git
cd lanius
cargo build --release -p lanius-cli
# 二进制：target/release/lanius
# unit/env 模板：deploy/systemd/lanius.service、deploy/lanius.env.example
```

如需构建与 CI 相同的静态二进制（例如在另一台机器上交叉编译），先安装 [`cargo-zigbuild`](https://github.com/rust-cross/cargo-zigbuild) 和 zig，然后：

```sh
rustup target add x86_64-unknown-linux-musl   # 或 aarch64-unknown-linux-musl
cargo zigbuild --release -p lanius-cli --target x86_64-unknown-linux-musl
# 二进制：target/x86_64-unknown-linux-musl/release/lanius
```

后续步骤假定 `lanius`、`lanius.service` 和 `lanius.env.example` 位于当前目录；如果是从源码构建，请相应调整路径。

## 2. 安装

```sh
install -D -m 755 lanius ~/.local/bin/lanius
install -d -m 700 ~/.config/lanius
install -D -m 644 lanius.service ~/.config/systemd/user/lanius.service
```

大多数发行版会在登录 shell 中把 `~/.local/bin` 加入 `PATH`；如果没有，请手动加入，这样才能在 shell 中直接运行 `lanius probe` 和 `lanius update`。

## 3. 配置

设置写在 `~/.config/lanius/config.json` 中，格式与桌面应用的 `config.json` 相同。可以直接从桌面机器复制该文件，`language` 等仅桌面应用使用的键会被忽略。复制后请修改其中指向另一台机器的路径（`kiro_cli_db_file`、`kiro_creds_file`、MCP 的 `command`）。

最小配置：

```sh
openssl rand -hex 32   # 生成强随机的客户端密钥
```

```json
{
  "proxy_api_key": "<上面生成的值>",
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

说明：

- 所有键都是可选的。全部键及对应的覆盖环境变量见 [configuration.md](configuration.md#配置文件cli)。
- `server_host: "127.0.0.1"` 只允许本机访问。`0.0.0.0` 会在所有网卡上暴露网关，`/mcp` 也随之暴露；只应在防火墙后这样做。Lanius 提供的是明文 HTTP，任何离开本机的流量都应先经过负责 TLS 终止的反向代理（nginx、Caddy 等）。
- `~/.config/lanius/lanius.env`（模板为 `lanius.env.example`）是可选的。其中的值会覆盖 `config.json`，适合把密钥放在单独的文件中。格式为每行一个 `KEY=value`，不要写 `export`。不要在两处设置同一项：重载只会重新读取 `config.json`，`lanius.env` 中的值会一直生效。

### 凭据

选择一种凭据，并用 `auth_method` 指定（未设置 `auth_method` 时的优先级见 [auth.md](auth.md)）：

- **`api_key`**（服务器推荐）：在 [app.kiro.dev](https://app.kiro.dev) 生成的 `ksk_...` Key，写在 `kiro_api_key` 中。它不会被刷新，也不会写入磁盘。`kiro_region` 必须与签发该 Key 的区域一致；日志中出现 `upstream rejected KIRO_API_KEY (403)` 说明 Key 无效或已吊销，或者区域不匹配。
- **多个 API Key**：在 `kiro_api_key` 中写入以逗号分隔的多个 Key。请求按会话标识的哈希分配并固定在同一个 Key 上；遇到上游认证、网络、限流、服务器或首个流建立失败时，会话会切换到另一个 Key。请使用同一区域的 Key。发送 `x-session-id` 可以显式指定会话；也可以退而使用 OpenAI 的 `user`、Anthropic 的 `metadata.user_id` 或第一条用户消息。

  查看每个 Key 的额度用量：运行 `lanius --config ~/.config/lanius/config.json usage`（加 `--json` 输出 `{"index", "key", "usage"}` 或 `{"index", "key", "error"}` 数组）。某个 Key 出错时会显示一行 `error`，不影响其他 Key；只有全部失败时命令才以非零状态退出。
- **`cli_db`**：`kiro_cli_db_file` 指向 `kiro-cli` 的 SQLite 数据库，例如 `/home/<user>/.local/share/kiro-cli/data.sqlite3`。与桌面应用一样，`auth_method: "cli_db"` 会以只读方式打开数据库，Lanius 不会写入 kiro-cli 自己的文件。
- **`creds_file`**：`kiro_creds_file` 指向 Kiro 的 JSON 令牌文件（Kiro 默认位置为 `~/.aws/sso/cache/kiro-auth-token.json`）。Lanius 会把刷新后的令牌写回该文件。
- **`refresh_token`**：把刷新令牌写在 `refresh_token` 中。

`config.json` 中请使用绝对路径。只有 `KIRO_CREDS_FILE` 和 `KIRO_CLI_DB_FILE` 这两个环境变量会展开 `~`。

### MCP 服务器

设置 `mcp_enabled`，并在 `mcp` 下添加服务器，见 [mcp.md](mcp.md#cli)。MCP 服务器继承 unit 的 `PATH`，默认 unit 将其设为 `~/.local/bin:/usr/local/bin:/usr/bin:/bin`。如果某个命令在其他目录（例如 `~/.cargo/bin` 或 nvm 目录），请在 `command` 中写绝对路径，或者用 drop-in 扩展 `PATH`。

## 4. 启用前先验证

用服务将要使用的同一份设置做一次在线探测，可以在 systemd 反复重启失败进程之前发现凭据或配置问题：

```sh
lanius --config ~/.config/lanius/config.json probe "hello"
```

如果使用了 `lanius.env`，先加载它：`(set -a; . ~/.config/lanius/lanius.env; set +a; lanius --config ~/.config/lanius/config.json probe "hello")`。

## 5. 启动用户服务

```sh
systemctl --user daemon-reload
systemctl --user enable --now lanius
```

用户服务默认在该用户最后一个会话结束时停止，并且只在登录后启动。要让 Lanius 在退出登录后继续运行并随开机启动，执行一次：

```sh
sudo loginctl enable-linger "$USER"
```

检查运行状态：

```sh
systemctl --user status lanius
journalctl --user -u lanius -f              # 实时查看日志
curl -fsS http://127.0.0.1:18000/health      # 无需认证的健康检查
curl -fsS http://127.0.0.1:18000/v1/models \
  -H "Authorization: Bearer <proxy_api_key>"
```

如果 `systemctl --user` 报错 `Failed to connect to bus`，说明当前 shell 没有用户会话（例如通过 `su` 切换过来）。请直接登录或通过 SSH 以该用户身份登录。

随附的 unit（[`deploy/systemd/lanius.service`](../../deploy/systemd/lanius.service)）：

- 运行 `~/.local/bin/lanius --config ~/.config/lanius/config.json`，并读取可选的 `~/.config/lanius/lanius.env`；
- 在网络就绪后启动，失败时自动重启；
- `systemctl --user reload lanius`（SIGHUP）会重新读取 `config.json`；
- 停止时发送 `SIGTERM`，Lanius 会先停止 MCP 进程再优雅退出（`KillMode=mixed` 会在 30 秒后清理残留进程）。

日志输出到 stdout/stderr，进入用户 journal。启用 `DEBUG_MODE` 后，调试转储写入 `DEBUG_DIR`（默认 `debug_logs`），相对于 `WorkingDirectory`，即 `~/.config/lanius/debug_logs`。

### 应用修改

修改 `config.json` 后执行：

```sh
systemctl --user reload lanius
```

新设置会在不断开连接的情况下生效，未改动的 MCP 服务器保留其进程和会话。如果新设置无效或新地址无法绑定，会记录错误并继续使用旧设置，可用 `journalctl --user -u lanius -n 20` 查看。修改 `lanius.env` 或 `log_level` 需要执行 `systemctl --user restart lanius`。

### 自定义 unit

请使用 drop-in，而不是直接编辑 unit 文件，这样升级替换 `lanius.service` 时不会丢失你的修改：

```sh
systemctl --user edit lanius
```

例如，为 MCP 服务器在 `PATH` 中加入一个目录：

```ini
[Service]
Environment=PATH=%h/.local/bin:%h/.cargo/bin:/usr/local/bin:/usr/bin:/bin
```

然后执行 `systemctl --user restart lanius`。

用户服务无法获得绑定 1024 以下端口所需的权限。请让 Lanius 使用高位端口，并在前面放置反向代理。

## 升级

### 方式 A：`lanius update`（推荐）

二进制程序可以原地自我更新。由于它位于你的 home 目录中，不需要 `sudo`：

```sh
lanius update           # 检查 GitHub Releases，确认后安装
lanius update --check   # 只报告是否有新版本
lanius update -y        # 跳过确认提示（例如在脚本中）
systemctl --user restart lanius
```

`update` 会从 GitHub 下载对应平台的发布包，用内嵌在二进制中的 `minisign` 签名进行校验（见 `deploy/lanius-release.pub`），然后原子替换二进制；签名不匹配或 `~/.local/bin` 不可写时会拒绝执行。它不会修改 `lanius.service`、`config.json` 或 `lanius.env`，也*不会*重启服务。旧版本二进制会备份为 `~/.local/bin/lanius.old`。在容器内会拒绝执行，因为更新在容器重启后不会保留，请改为重新构建或拉取镜像。

### 方式 B：手动升级

```sh
# 在新版本解压后的目录中执行：
install -m 755 lanius ~/.local/bin/lanius.new
mv ~/.local/bin/lanius ~/.local/bin/lanius.old
mv ~/.local/bin/lanius.new ~/.local/bin/lanius
systemctl --user restart lanius
systemctl --user status lanius
```

如果新版本修改了 `lanius.service`，请先把它复制到 `~/.config/systemd/user/` 并执行 `systemctl --user daemon-reload`，再重启。需要回滚时，把 `lanius.old` 移回原位并重启。

## 卸载

以下操作会删除服务、二进制程序，**以及** `~/.config/lanius` 中的**配置和凭据**：

```sh
systemctl --user disable --now lanius
rm ~/.config/systemd/user/lanius.service
rm -rf ~/.config/systemd/user/lanius.service.d
systemctl --user daemon-reload
rm -f ~/.local/bin/lanius ~/.local/bin/lanius.old
rm -rf ~/.config/lanius
```

如果没有其他用户服务需要 lingering：`sudo loginctl disable-linger "$USER"`。

### 从系统级 `/opt/lanius` 部署迁移

本指南的早期版本把系统服务安装在 `/opt/lanius` 下，以 `lanius` 系统用户运行。迁移到用户服务：

1. 编写 `~/.config/lanius/config.json`，或者把 `/opt/lanius/lanius.env` 复制为 `~/.config/lanius/lanius.env`（权限 `600`），两种方式都可以。把其中引用的凭据文件复制到 home 目录并更新路径。
2. 按第 2 步和第 5 步安装二进制和 unit，但先不要启动。
3. 停止旧服务，再启动新服务：

   ```sh
   sudo systemctl disable --now lanius
   systemctl --user enable --now lanius
   ```

4. 确认新服务正常后，删除旧文件：

   ```sh
   sudo rm -rf /etc/systemd/system/lanius.service /etc/systemd/system/lanius.service.d /opt/lanius
   sudo rm -f /usr/local/bin/lanius
   sudo systemctl daemon-reload
   sudo userdel lanius
   ```

## 故障排查

| 现象 | 可能原因 |
|---|---|
| `Failed to connect to bus` | 当前 shell 没有用户会话（例如通过 `su` 切换）。请直接以该用户登录。 |
| 退出登录后服务停止 | 没有开启 lingering。执行 `sudo loginctl enable-linger "$USER"`。 |
| `status=203/EXEC` | 二进制架构不对、缺少执行权限，或 `/home` 以 `noexec` 挂载。用 `file ~/.local/bin/lanius` 检查。 |
| 立即退出，日志提到 `PROXY_API_KEY` | 配置校验失败。该密钥必填，不能为空，也不能是文档中的示例值。 |
| 立即退出，日志提到 `config file` | `config.json` 不存在、不是合法 JSON、某个值类型错误，或 MCP 服务器配置无效。错误信息会指出具体问题。 |
| MCP 服务器报 `No such file or directory` | 命令不在 unit 的 `PATH` 中。使用绝对路径，或用 drop-in 扩展 `PATH`。 |
| `Address already in use` | 端口被其他进程占用。用 `ss -ltnp` 查找。 |
| 日志中出现上游 401/403 | 凭据已过期或被吊销。在其他地方重新登录并复制新文件。 |
| 其他主机无法访问 | `server_host` 为 `127.0.0.1`，或防火墙拦截了端口。 |

用 `journalctl --user -u lanius -n 200 --no-pager` 查看最近日志。把 `log_level` 设为 `DEBUG` 并重启可以获得更多细节。
