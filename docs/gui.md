# Desktop app (`lanius-gui`)

`lanius-desktop` is a [GPUI Kit](https://gpui-kit.com) desktop app that runs
the `lanius-core` gateway in-process (not as a child process) and adds pages
for status and usage, models, MCP servers, logs and settings. It contains no
protocol logic: every request/response concern lives in `lanius-core`, and
this crate presents and controls that engine.

## Module map

```
main.rs          entry point: Tokio runtime, GPUI application, main
                 window open/close (tray app), tray event pump
controller.rs    Controller: the hub tying everything below together
server.rs        ServerManager: embedded gateway lifecycle (start/stop/
                 reload), AppConfig -> lanius_core::Config translation
config.rs        AppConfig: persisted settings (a superset of what
                 lanius_core::Config needs, e.g. auth method selection)
api.rs           HTTP client for the running gateway's own API
                 (usage, models, health) over loopback
process.rs       port-conflict detection/resolution before (re)starting
i18n.rs          translated strings (UI lookup table and tray)
log_capture.rs   tracing Layer that feeds the Logs page
logs.rs          log line post-processing (ANSI stripping, timestamp split)
tray.rs          native tray icon and menu
examples.rs      code snippets shown on the Dashboard
mcp.rs           MCP page: server form <-> ServerConfig, list rows, client
                 snippets
autostart.rs     OS-level "launch at login" registration
updater.rs       self-update: GitHub release check, signed download,
                 macOS .app bundle swap and relaunch
macos.rs         macOS only: Dock visibility follows the window
windows.rs       Windows only: single instance, locale, opening URLs
app_state.rs     UiState/UiHandle: shared UI state written by the
                 controller, read by the window
ui_state.rs      AppConfig/usage/log types <-> plain UI types
types.rs         plain row/form types shown by the UI
ui/              GPUI Kit views (one module per page)
```

## `Controller` — the hub

`Controller` (in `controller.rs`) is the single object wiring UI state, the
embedded gateway, i18n, the tray, and background maintenance tasks
together. `main.rs` creates exactly one instance, wrapped in `Arc` since
it's shared across every UI event handler and every spawned background task.
Every public async method on `Controller` is meant to be spawned as its own
Tokio task from a UI event handler; none assume they run on a particular
thread. All UI mutation goes through `Controller::with_ui`, which writes
the shared `UiState` (`app_state.rs`) and sends a wake-up that `main.rs`
forwards to the GPUI main thread, where the window re-renders from a
fresh snapshot.

From `Controller`'s perspective:
- **`server.rs`'s `ServerManager`** is the embedded gateway's lifecycle,
  owned behind `self.server: Mutex<ServerManager>`.
- **`config.rs`** is the persisted settings this controller reads/writes.
- **`api.rs`** is how it talks to the *running* gateway's own HTTP API
  (usage, models, health) once started — i.e. the GUI is also a client of
  its own embedded gateway.
- **`process.rs`** detects/resolves port conflicts before (re)starting.
- **`tray.rs`** is driven indirectly: `Controller` never touches a `Tray`
  handle directly (it doesn't live on this thread); it stages updates into
  `self.tray: Arc<StdMutex<TrayShared>>`, which `main.rs`'s tray timer
  task drains and applies on the main thread. `TrayShared`'s fields are one-shot requests
  (`Option::take`/`mem::take` on apply), so `Controller` never needs the
  actual tray handle to communicate with the tray thread.
- **`ui_state.rs`** converts between `Controller`'s domain types
  (`AppConfig`, `UsageSummary`, processed log lines) and the plain types
  in `types.rs`.

## `ServerManager` — embedded gateway lifecycle

`ServerManager` (in `server.rs`) wraps `lanius_core::server::spawn`/
`GatewayHandle` (see `crates/lanius-core/src/server.rs`) to start/stop the
gateway and tracks a `ServerStatus` (`"stopped"`/`"starting"`/`"running"`/
`"error"`, plus the bound port and any error message) surfaced to the UI.

`build_gateway_config` is the translation layer from the GUI's own
`AppConfig` (which additionally models things like "which auth method is
selected" that `lanius_core::Config` doesn't need to know about directly)
into the actual `lanius_core::Config` the core gateway understands.
Only the credential field of the selected method is copied: Kiro CLI
database, credentials file, refresh token, or Kiro API key (`ksk_...`,
mapped to `kiro_api_key`; see [auth.md](auth.md)). The API key field
accepts exactly one key: the desktop app binds a single account, so a
comma-separated list is rejected on save and on start (the multi-key pool is
for CLI / server deployments only).

`ServerManager` also owns the app's single MCP `Hub`
(`crates/lanius-mcp-gateway`). `start` mounts the hub's `/mcp` routes on the
gateway with `spawn_with_routes`, so they share the port, API key, CORS
policy and limits; `stop` also stops every MCP upstream process.

### Reload without restart

Every settings change (saved as soon as it is made) and every MCP page
change calls `ServerManager::reload`:

- `GatewayHandle::reload` builds a new `AppState` from the new config and
  swaps the router that serves each *request* (not each connection), so a
  rotated API key also applies to kept-alive connections. Requests and
  streams already in flight finish on the old state. If the host or port
  changed, the new address is bound first and handed to the accept loop,
  which drops the old listener; a bind failure leaves the gateway untouched
  and the Settings page offers a "Restart server" button instead.
- `Hub::reload` diffs the server map: unchanged servers keep their slots,
  processes, list caches and sessions; changed and removed servers are
  stopped and their sessions closed (clients re-initialize on `404`); an
  enable/disable-only change behaves like a runtime toggle. While the
  gateway is stopped only the hub's definitions are refreshed.

`AppConfig::mcp_enabled` (Settings → MCP gateway, off by default) decides
whether the `/mcp` routes are mounted (`reload_with_routes` swaps them in or
out) and whether the hub runs the saved servers or none.

The MCP servers are stored in `AppConfig::mcp` (`config.json`). See
[mcp.md](mcp.md).

The app data directory holds `config.json` and `debug_logs/`.
It is `$XDG_CONFIG_HOME/lanius` (default `~/.config/lanius`) on macOS and
Linux, and `%APPDATA%\lanius` on Windows.

Status/log messages produced here go through the same shared `LogBuffer`
as `log_capture.rs`'s `tracing`-based capture, so gateway lifecycle events
(started, stopped, port conflict, etc.) appear in the GUI's log view
alongside ordinary `tracing::info!`/`warn!`/`error!` log lines from the
running gateway.

## Self-update

`updater.rs` wraps `lanius_core::update` (the release-lookup and
signed-download logic shared with `lanius-cli`, see
`crates/lanius-core/src/update.rs`) with the desktop-specific install step.
`Controller::check_for_updates`/`install_update` (in `controller.rs`) are
the only call sites:

- A background task started from `Controller::bootstrap` checks GitHub
  every 24 hours (after an initial startup delay) while
  `AppConfig::auto_check_updates` is enabled; the Settings page's "Check
  now" button calls the same `check_for_updates` method on demand.
- When a newer release is found, the sidebar shows a clickable pill and
  the Settings page's "Updates" card shows an "Update and restart" button.
  Nothing installs automatically — the user must click one of those.
- `install_update` downloads and `minisign`-verifies the release archive,
  swaps the current `Lanius.app` bundle for the new one (backing up the old
  one first, and rolling back if the swap fails), then shuts down the
  embedded gateway and relaunches into the new bundle.
- In-place install exists only for macOS, so the bundle-swap logic in
  `updater.rs` is behind `#[cfg(target_os = "macos")]`. On Windows (whose
  release is a portable `.zip`, see `.github/workflows/windows-build.yml`),
  or when the running app is not a normally installed bundle (for example
  it is still in macOS app-translocation quarantine, or its parent
  directory is not writable), `install_update` opens the release's GitHub
  page in a browser instead.

Release archives are signed with `minisign` in CI (see
`.github/workflows/macos-build.yml`'s "Sign update archive" step) against
the private half of the key in `crates/lanius-core/src/update.rs`'s
`RELEASE_PUBLIC_KEY` (mirrored in `deploy/lanius-release.pub` for anyone
who wants to verify a release manually). The private key lives only in the
`MINISIGN_SECRET_KEY` GitHub Actions secret — see that workflow file for
how to generate and set it.

The desktop app and the CLI are released separately from the same
repository. Desktop releases are tagged `desktop-vX.Y.Z` and must match
`crates/lanius-gui/Cargo.toml`; CLI releases are tagged `cli-vX.Y.Z` and
must match `crates/lanius-cli/Cargo.toml` (`.github/workflows/release.yml`
checks this). Each updater only considers releases with its own prefix
(`DESKTOP_TAG_PREFIX`/`CLI_TAG_PREFIX` in `lanius_core::update`), so
releasing one never prompts users of the other to update.

## UI (GPUI Kit)

`ui/app.rs` holds the root view `LaniusApp`. It keeps a snapshot of
`UiState` for rendering and owns the entities GPUI Kit controls need (text
inputs, selects, the log list). When the controller publishes a new
settings or MCP form it bumps `form_revision`/`mcp_form_revision`, and the
view refills the matching inputs; user edits flow back through input
subscriptions into `UiState` and the controller. Settings have no Save
button: switches, choices and selects are saved at once, and text fields
when they lose focus or Enter is pressed (`Controller::apply_settings`).
Each page (`dashboard`,
`models`, `mcp`, `logs`, `settings`, `sidebar`) is a module that renders
one region from GPUI Kit components. Colors, radii and spacing come from
the active GPUI Kit theme; `ui/mod.rs` registers the extra Lucide icons and
the logo as an asset source.

Closing the window removes it but keeps the app (and the gateway) running
in the tray; the tray, a Dock click, or a second launch on Windows opens it
again. The tray menu can also start, stop and restart the server and shows
the credit usage. Cmd-Q or the tray's Quit stop the gateway and exit.

Each row on the models page has an enable switch. Turning a model off adds
its id to `AppConfig::excluded_models` (saved in `config.json`), which
`build_gateway_config` passes to the gateway as `Config::excluded_models`.
`Controller::set_model_enabled` also applies the change to the running
gateway through `GatewayHandle::model_filter`, so no restart is needed.
The page fetches `/v1/models?include_excluded=true` so excluded models stay
visible and can be turned back on. Hand-written `*` patterns in
`excluded_models` keep working; the switch only adds and removes exact ids.

## i18n

`i18n.rs` supplies translated strings to the UI (the controller publishes
the active table as `UiState::tr`, looked up with `UiState::t`) and to the
tray menu labels. `crates/lanius-gui/i18n/{en,zh}.json` are the source
translation files; every key present in one locale must be present in
`en.json` at minimum, since English is the fallback for missing
translations.

## Testing

Unit tests cover the logic that does not need a window: config mapping
(`ui_state.rs`), MCP form validation (`mcp.rs`), log processing, the
shared UI state (`app_state.rs`), process/port detection, and the
usage/model API response parsing in `api.rs`.
`crates/lanius-cli/tests/gui_api_contract.rs` is a cross-crate integration
test asserting that `lanius-gui`'s config mapping and gateway spawn/handle
usage stay compatible with what `lanius_core` actually expects.

`ui_tests.rs` holds UI integration tests: they open the real `LaniusApp`
in a headless GPUI window (`#[gpui_kit::test]`, `gpui-kit`'s
`test-support` feature), click and type through `gpui_kit::test`, and check
the rendered controls and the shared state. The controller is never
bootstrapped there, so no gateway starts and no config is written.
`i18n.rs` tests also enforce the copy rules: English sentence case and the
`…` character instead of three dots.
