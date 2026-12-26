> [English](../gui.md) | 简体中文

# 桌面应用（`lanius-gui`）

`lanius-desktop` 是基于 [GPUI Kit](https://gpui-kit.com) 的桌面应用，它在进程内运行 `lanius-core` 网关（而不是作为子进程），并提供状态与用量、模型、MCP 服务器、日志和设置页面。它不包含协议逻辑：所有请求/响应相关的处理都在 `lanius-core` 中，这个 crate 只负责展示和控制该引擎。

## 模块一览

```
main.rs          入口：Tokio 运行时、GPUI 应用、主窗口的打开/关闭
                 （托盘应用）、托盘事件泵
controller.rs    Controller：把下面各模块连接起来的中枢
server.rs        ServerManager：嵌入式网关生命周期（启动/停止/重载），
                 AppConfig -> lanius_core::Config 的转换
config.rs        AppConfig：持久化设置（是 lanius_core::Config 所需内容
                 的超集，例如认证方式的选择）
api.rs           通过回环地址访问运行中网关自身 API（用量、模型、
                 健康检查）的 HTTP 客户端
process.rs       （重新）启动前的端口冲突检测与处理
i18n.rs          翻译字符串（UI 查找表和托盘）
log_capture.rs   为日志页提供数据的 tracing Layer
logs.rs          日志行后处理（去除 ANSI、拆分时间戳）
tray.rs          原生托盘图标和菜单
examples.rs      仪表盘上显示的代码示例
mcp.rs           MCP 页面：服务器表单 <-> ServerConfig、列表行、客户端
                 配置片段
autostart.rs     系统级“登录时启动”注册
updater.rs       自我更新：检查 GitHub 发布版本、验签下载、
                 替换 macOS .app 包并重启
macos.rs         仅 macOS：Dock 图标随窗口显示/隐藏
windows.rs       仅 Windows：单实例、系统语言、打开 URL
app_state.rs     UiState/UiHandle：controller 写入、窗口读取的共享 UI 状态
ui_state.rs      AppConfig/用量/日志类型 <-> 普通 UI 类型
types.rs         UI 显示用的普通行/表单类型
ui/              GPUI Kit 视图（每个页面一个模块）
```

## `Controller`：中枢

`Controller`（位于 `controller.rs`）是将 UI 状态、嵌入式网关、i18n、托盘以及后台维护任务连接在一起的唯一对象。`main.rs` 只创建一个实例，并用 `Arc` 包装，因为它会在每个 UI 事件处理函数和每个派生的后台任务之间共享。`Controller` 上的每个公共异步方法都设计为从 UI 事件处理函数中作为独立的 Tokio 任务派生；它们都不假定自己运行在特定线程上。所有 UI 修改都经过 `Controller::with_ui`：它写入共享的 `UiState`（`app_state.rs`），并发送一个唤醒信号，由 `main.rs` 转发到 GPUI 主线程，窗口再根据新的快照重新渲染。

从 `Controller` 的角度来看：
- **`server.rs` 的 `ServerManager`** 负责嵌入式网关的生命周期，由 `self.server: Mutex<ServerManager>` 持有。
- **`config.rs`** 是该 controller 读写的持久化设置。
- **`api.rs`** 是网关启动后，controller 与*正在运行*的网关自身 HTTP API（用量、模型、健康检查）通信的方式。也就是说，GUI 同时也是其嵌入式网关的客户端。
- **`process.rs`** 在（重新）启动前检测并解决端口冲突。
- **`tray.rs`** 是间接驱动的：`Controller` 从不直接操作 `Tray` 句柄（它不在这个线程上）；而是把更新暂存到 `self.tray: Arc<StdMutex<TrayShared>>` 中，由 `main.rs` 的托盘定时器任务取出并在主线程上应用。`TrayShared` 的字段都是一次性请求（应用时使用 `Option::take`/`mem::take`），因此 `Controller` 无需持有真正的托盘句柄即可与托盘线程通信。
- **`ui_state.rs`** 负责在 `Controller` 的领域类型（`AppConfig`、`UsageSummary`、处理后的日志行）与 `types.rs` 中的普通类型之间进行转换。

## `ServerManager`：嵌入式网关生命周期

`ServerManager`（位于 `server.rs`）封装了 `lanius_core::server::spawn`/`GatewayHandle`（参见 `crates/lanius-core/src/server.rs`），用于启动/停止网关，并跟踪展示给 UI 的 `ServerStatus`（`"stopped"`/`"starting"`/`"running"`/`"error"`，以及绑定的端口和可能的错误信息）。

`build_gateway_config` 是转换层，负责把 GUI 自身的 `AppConfig`（它还额外建模了诸如“选择了哪种认证方式”这类 `lanius_core::Config` 无需直接了解的内容）转换为核心网关能够理解的实际 `lanius_core::Config`。只会复制所选认证方式对应的凭证字段：Kiro CLI 数据库、凭证文件、刷新令牌或 Kiro API Key（`ksk_...`，映射到 `kiro_api_key`，参见 [auth.md](auth.md)）。API Key 输入框只接受一个 Key：桌面版绑定单个账号，填写逗号分隔的多个 Key 会在保存和启动时被拒绝（多 Key 负载均衡仅用于 CLI / 服务端部署）。

`ServerManager` 还持有应用唯一的 MCP `Hub`（`crates/lanius-mcp-gateway`）。`start` 通过 `spawn_with_routes` 把 hub 的 `/mcp` 路由挂到网关上，与模型接口共用端口、API Key、CORS 策略和各项限制；`stop` 会同时停止所有 MCP 上游进程。

### 无需重启的重载

每次修改设置（修改后立即保存）以及 MCP 页面上的每次修改都会调用 `ServerManager::reload`：

- `GatewayHandle::reload` 用新配置构建新的 `AppState`，并替换按*请求*（而不是按连接）选取的路由，因此更换 API Key 对保持连接的请求同样生效。已在进行中的请求和流在旧状态上完成。主机或端口变化时，先绑定新地址再交给 accept 循环，由它丢弃旧监听；绑定失败时网关保持不变，设置页会改为提供“重启服务”按钮。
- `Hub::reload` 对比服务器列表：未改动的服务器保留 slot、进程、列表缓存和会话；被修改或删除的服务器会停止并关闭会话（客户端收到 `404` 后重新 initialize）；只改了启用状态时等同于运行时开关。网关停止时只刷新 hub 中的定义。

`AppConfig::mcp_enabled`（设置 → MCP 网关，默认关闭）决定是否挂载 `/mcp` 路由（由 `reload_with_routes` 挂上或卸下），以及 hub 运行已保存的服务器还是一个都不运行。

MCP 服务器保存在 `AppConfig::mcp`（`config.json`）中。详见 [mcp.md](mcp.md)。

应用数据目录存放 `config.json` 和 `debug_logs/`。macOS 和 Linux 上是 `$XDG_CONFIG_HOME/lanius`（默认 `~/.config/lanius`），Windows 上是 `%APPDATA%\lanius`。

这里产生的状态/日志消息与 `log_capture.rs` 基于 `tracing` 的捕获共用同一个 `LogBuffer`，因此网关生命周期事件（已启动、已停止、端口冲突等）会与运行中网关产生的普通 `tracing::info!`/`warn!`/`error!` 日志行一起显示在 GUI 的日志视图中。

## 自我更新

`updater.rs` 封装了 `lanius_core::update`（与 `lanius-cli` 共用的发布版本查询与验签下载逻辑，见 `crates/lanius-core/src/update.rs`），并在其上实现桌面端特有的安装步骤。`controller.rs` 中的 `Controller::check_for_updates`/`install_update` 是唯二的调用入口：

- `Controller::bootstrap` 启动的后台任务会在 `AppConfig::auto_check_updates` 开启时，每 24 小时（首次有一段启动延迟）检查一次 GitHub；设置页的“立即检查”按钮也会调用同一个 `check_for_updates` 方法。
- 发现新版本后，侧边栏会显示一个可点击的提示徽标，设置页的“更新”卡片会出现“更新并重启”按钮。不会自动安装——必须由用户点击其中之一。
- `install_update` 会下载并用 `minisign` 验证发布包的签名，把当前的 `Lanius.app` 替换为新版本（会先备份旧版本，如果替换失败会自动回滚），然后关闭嵌入式网关并重新启动进入新版本。
- 只有 macOS 支持原地安装，所以 `updater.rs` 中的包替换逻辑在 `#[cfg(target_os = "macos")]` 之后。在 Windows 上（发布的是便携 `.zip`，见 `.github/workflows/windows-build.yml`），或者当前运行的 app 不是正常安装的包时（例如仍处于 macOS 的应用程序转移隔离路径中，或其所在目录不可写），`install_update` 会在浏览器中打开该版本的 GitHub 发布页面。

发布包会在 CI 中用 `minisign` 签名（见 `.github/workflows/macos-build.yml` 的 “Sign update archive” 步骤），使用的是 `crates/lanius-core/src/update.rs` 中 `RELEASE_PUBLIC_KEY` 对应私钥（该公钥也同步保存在 `deploy/lanius-release.pub`，供需要手动验证发布包的人使用）。私钥只保存在 `MINISIGN_SECRET_KEY` 这个 GitHub Actions secret 中；生成和配置方法见该 workflow 文件。

桌面应用和 CLI 在同一个仓库中分别发布。桌面版的 tag 为 `desktop-vX.Y.Z`，必须与 `crates/lanius-gui/Cargo.toml` 的版本一致；CLI 的 tag 为 `cli-vX.Y.Z`，必须与 `crates/lanius-cli/Cargo.toml` 一致（由 `.github/workflows/release.yml` 检查）。两个更新器都只查找带自己前缀的发布（`lanius_core::update` 中的 `DESKTOP_TAG_PREFIX`/`CLI_TAG_PREFIX`），所以发布其中一个不会提示另一个的用户更新。

## UI（GPUI Kit）

`ui/app.rs` 中是根视图 `LaniusApp`。它保存一份用于渲染的 `UiState` 快照，并持有 GPUI Kit 控件所需的实体（文本输入框、下拉选择框、日志列表）。controller 发布新的设置表单或 MCP 表单时，会递增 `form_revision`/`mcp_form_revision`，视图随之重新填充对应的输入框；用户的编辑则通过输入框订阅回流到 `UiState` 和 controller。设置页没有“保存”按钮：开关、单选和下拉选择修改后立即保存，文本框在失去焦点或按下回车时保存（`Controller::apply_settings`）。每个页面（`dashboard`、`models`、`mcp`、`logs`、`settings`、`sidebar`）是一个模块，用 GPUI Kit 组件渲染一个区域。颜色、圆角和间距取自当前的 GPUI Kit 主题；`ui/mod.rs` 注册额外的 Lucide 图标，并把 logo 注册为资源来源。

关闭窗口只会移除窗口，应用（以及网关）仍在托盘中运行；通过托盘、点击 Dock 图标，或在 Windows 上再次启动应用，都可以重新打开窗口。托盘菜单还可以启动、停止和重启服务，并显示额度用量。Cmd-Q 或托盘中的“退出”会停止网关并退出应用。

模型页的每一行都有一个启用开关。关闭某个模型会把它的 id 加入 `AppConfig::excluded_models`（保存在 `config.json` 中），`build_gateway_config` 再把它作为 `Config::excluded_models` 传给网关。`Controller::set_model_enabled` 同时通过 `GatewayHandle::model_filter` 把改动应用到正在运行的网关，因此不需要重启。模型页请求的是 `/v1/models?include_excluded=true`，所以被排除的模型仍然显示，可以重新打开。在 `excluded_models` 中手写的 `*` 模式依然有效；开关只会添加和删除精确的 id。

## i18n

`i18n.rs` 为 UI（controller 把当前翻译表发布为 `UiState::tr`，通过 `UiState::t` 查询）和托盘菜单标签提供翻译后的字符串。`crates/lanius-gui/i18n/{en,zh}.json` 是翻译源文件；任一语言中存在的每个键，至少都必须在 `en.json` 中存在，因为英文是缺失翻译时的回退语言。

## 测试

单元测试覆盖了不需要窗口的逻辑：配置映射（`ui_state.rs`）、MCP 表单校验（`mcp.rs`）、日志处理、共享 UI 状态（`app_state.rs`）、进程/端口检测，以及 `api.rs` 中对用量/模型 API 响应的解析。`crates/lanius-cli/tests/gui_api_contract.rs` 是一个跨 crate 的集成测试，断言 `lanius-gui` 的配置映射以及对网关 spawn/handle 的使用方式与 `lanius_core` 实际期望的保持兼容。

`ui_tests.rs` 是 UI 集成测试：在无头 GPUI 窗口中打开真实的 `LaniusApp`（`#[gpui_kit::test]`，依赖 `gpui-kit` 的 `test-support` 特性），通过 `gpui_kit::test` 点击和输入，检查渲染出的控件和共享状态。测试中不会执行 controller 的启动流程，因此不会启动网关，也不会写入配置。`i18n.rs` 的测试还会检查文案规则：英文使用 sentence case，省略号使用 `…` 而不是三个点。
