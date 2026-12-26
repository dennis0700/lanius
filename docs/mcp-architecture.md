English | [简体中文](zh-CN/mcp-architecture.md)

# MCP gateway internals

This document describes how `crates/lanius-mcp-gateway` works internally. For usage, see [mcp.md](mcp.md).

| Module | Responsibility |
|---|---|
| `config.rs` | `Config` / `ServerConfig` and validation; serialized into `AppConfig::mcp`. |
| `hub.rs` | Slots, sessions, lazy start, idle reaping, enable/disable, `reload`, status snapshots. |
| `aggregate.rs` | The aggregate `/mcp` endpoint: tools renamed `<server>__<tool>` and routed back to their server. |
| `http.rs` | Client-facing Streamable HTTP routes and the Origin check. |
| `upstream.rs`, `upstream/*` | Upstream connections: stdio, Streamable HTTP, HTTP+SSE. |
| `jsonrpc.rs` | JSON-RPC message classification and construction. |

## Core concepts

### Server

A server is one `[servers.<name>]` entry. The hub keeps a `ServerEntry` for each one: the immutable config plus an `AtomicBool` that holds its enabled state at runtime.

### Slot

A slot is one logical instance of a server. Its key is `(server, instance)`, where `instance` depends on the scope:

| Scope | Instance key |
|---|---|
| `shared` | `""` |
| `project` | canonicalized project path |
| `session` | `session:<session id>` |

A slot owns:

- `live`: the running `Upstream`, if any. This is a `tokio::Mutex`, so concurrent first calls produce a single spawn.
- `init`: the cached `initialize` result.
- `lists`: the cached `*/list` results.
- `last_used` and `inflight`: the inputs for idle reaping.

The cached fields outlive the process. After a slot is reaped, a new client can still initialize and list tools without anything being spawned. Only a real call such as `tools/call` starts the process again.

```mermaid
stateDiagram-v2
    Cold: Cold (no process, caches kept)
    Starting: Starting (spawn + handshake)
    Running: Running

    [*] --> Cold: first request for this instance
    Cold --> Starting: request needs the server
    Starting --> Running: handshake succeeded
    Starting --> Cold: spawn or handshake failed
    Running --> Cold: idle_timeout reached
    Running --> Cold: process exited or connection lost
    Running --> [*]: server disabled, session closed, the gateway shutdown
    Cold --> [*]: server disabled, session closed
```

### Session

A session is one client connection, identified by `Mcp-Session-Id`. It points to one slot and records the client's in-flight requests, so that a `notifications/cancelled` from the client can be routed to the matching upstream request. A session owns its slot only when the scope is `session`.

### Upstream

An upstream is one live connection that has completed the MCP handshake. It is either a child process or an HTTP connection.

## Request flow

### Client `initialize`

1. `http.rs` finds an `initialize` request, which must be the only message in the POST.
2. `Hub::initialize` resolves the slot (`slot_for`), checks that the server is enabled, and uses the cached `init` result if there is one. Otherwise it spawns the upstream and caches the result.
3. A new session id is created and returned in the `Mcp-Session-Id` header.

```mermaid
sequenceDiagram
    participant C as Client
    participant H as http.rs
    participant Hub as Hub
    participant S as Slot
    participant U as Upstream

    C->>H: POST initialize
    H->>Hub: initialize(server, project)
    Hub->>S: slot_for, created if missing
    alt init result cached
        S-->>Hub: cached result
    else first use
        S->>U: spawn and send initialize as the gateway
        U-->>S: initialize result
        S->>U: notifications/initialized
        S-->>Hub: result, now cached
    end
    Hub-->>H: new session id
    H-->>C: 200 with Mcp-Session-Id header
```

The upstream handshake is the gateway's own, done once per process: the gateway sends `initialize` with `clientInfo = lanius-mcp-gateway` and protocol `2025-06-18`, then `notifications/initialized`. The client's `initialize` parameters are never forwarded. Every client gets the cached server result.

### Client request

```mermaid
flowchart TD
    A["POST /mcp/fetch<br/>id abc, tools/call"] --> B{"method is ping?"}
    B -->|yes| P["answer locally"]
    B -->|no| D{"server enabled?"}
    D -->|no| E["JSON-RPC error"]
    D -->|yes| L{"*/list with cache hit?"}
    L -->|yes| LC["answer from cache"]
    L -->|no| F["Slot::upstream()<br/>spawn if not running"]
    F --> G["Upstream::request<br/>id abc becomes 17<br/>progressToken removed"]
    G --> W["PendingCall::wait(request_timeout)"]
    W --> R["restore id abc<br/>cache */list result"]
```

Batches are forwarded concurrently with `join_all`. Notifications are not forwarded, except for these:

- `notifications/cancelled` is mapped to the upstream id and sent upstream;
- `initialized` and `roots/list_changed` are dropped, because the gateway handled the handshake;
- other notifications are passed through, but only if the process is already running. A notification never spawns a process.

### Id rewriting

Every upstream request gets a fresh id from an `AtomicU64` counter. The upstream only ever sees the gateway's ids, so ids from different clients cannot collide. `Inner.pending` maps each upstream id to a `oneshot::Sender`. The reader task resolves the sender when the response arrives, and the hub then writes the client's original id back into the response.

```mermaid
sequenceDiagram
    participant A as Client A
    participant B as Client B
    participant O as Gateway
    participant U as Upstream

    A->>O: id 1, tools/call
    O->>U: id 17
    B->>O: id 1, tools/call
    O->>U: id 18
    U-->>O: id 18, result
    O-->>B: id 1, result
    U-->>O: id 17, result
    O-->>A: id 1, result
```

### Cancellation

`PendingCall` implements `Drop`. If it is dropped before a response arrives, for example because the client disconnected, the HTTP handler future was dropped, or the timeout fired, it removes its pending entry and sends `notifications/cancelled` upstream. The Streamable HTTP transport also aborts the matching POST task.

### Requests sent by the server

A shared process cannot know which client a server-initiated request is meant for, so the gateway answers these requests itself:

| Method | Answer |
|---|---|
| `ping` | `{}` |
| `roots/list` | The slot's root (the project path, or `cwd` if set) as a `file://` URI, otherwise `[]` |
| anything else (`sampling/*`, `elicitation/*`, …) | `-32601 method not found` |

the gateway declares the `roots` capability upstream only when the slot has a root.

### Notifications sent by the server

- `notifications/progress` is dropped. Clients never get a stream, so there is nowhere to deliver it, and the gateway removes `progressToken` from requests so that servers do not send progress in the first place.
- `notifications/*/list_changed` clears the matching cached lists.
- Everything else is ignored.

## Client-facing protocol

the gateway implements Streamable HTTP in JSON-only mode, which the specification allows:

| Method | Behaviour |
|---|---|
| `POST /mcp/{server}` | Always `application/json`. Notifications only → `202`. Missing session → `400`. Unknown session → `404`. Disabled server → `503`. Upstream failure during initialize → `502`. |
| `GET /mcp/{server}` | `405` with `Allow: POST, DELETE`. the gateway never opens a server-to-client stream. |
| `DELETE /mcp/{server}` | Ends the session (`204`). A session-scoped process is stopped immediately. |

A session id is valid only for the server it was created on.

## Transports

All transports receive the same `Wiring`:

- `reader`: an `Inner` handle, the notify callback and the root, used to dispatch incoming messages;
- `outgoing`: an `mpsc` receiver of serialized messages to send;
- `stop`: a `oneshot` that fires on shutdown, or when the `Upstream` handle is dropped;
- `exited`: a `watch` that the transport sets once it has fully stopped.

`Upstream::shutdown` fires `stop` and waits on `exited`.

### stdio

- The child is spawned with piped stdin, stdout and stderr, `kill_on_drop`, and on Unix `process_group(0)`. A separate process group matters because `npx` and `uvx` are wrappers. Killing only the wrapper would leave the real server running.
- The writer task writes one JSON object per line to stdin.
- The reader task parses stdout line by line. Lines that are not JSON are logged and skipped.
- The stderr task forwards each line to the `debug` log.
- The wait task handles two cases:
  - On `stop`, it sends `SIGTERM` to the whole group, waits up to 3 seconds, then sends `SIGKILL`.
  - If the leader exits on its own, it sends `SIGKILL` to the group to clean up any orphans.

```mermaid
flowchart LR
    S["stop fired"] --> T["SIGTERM to process group"]
    T --> W{"exited within 3s?"}
    W -->|yes| K1["SIGKILL group<br/>clean up leftovers"]
    W -->|no| K2["SIGKILL group<br/>and child"]
    K1 --> X["mark dead, set exited"]
    K2 --> X
    E["leader exited by itself"] --> K3["SIGKILL group"] --> X
```

### Streamable HTTP (`streamable.rs`)

- Each outgoing message becomes its own POST task in a `JoinSet`, so slow calls do not block other calls. Each request carries `Accept: application/json, text/event-stream`.
- The `Mcp-Session-Id` from the `initialize` response is stored. The negotiated `protocolVersion` is stored and sent back as `MCP-Protocol-Version`.
- How responses are handled:
  - `application/json`: a single message or a batch;
  - `text/event-stream`: a stream of `message` events, which may include server requests and notifications before the reply;
  - `202`: no reply expected.
- A `404` while a session exists means the server dropped the session. The request fails immediately and the connection is marked closed. The slot reconnects, with a new handshake, on the next use.
- Any POST that cannot produce a reply resolves the pending request locally with a JSON-RPC error through `remote::fail_request`, so the caller does not wait for `request_timeout`.
- On shutdown, the gateway sends a best-effort `DELETE` with the session id, unless the server already returned 404.
- The optional GET notification stream is not opened.

```mermaid
sequenceDiagram
    participant O as Gateway
    participant R as Remote server

    O->>R: POST initialize
    R-->>O: 200 JSON with Mcp-Session-Id
    O->>R: POST notifications/initialized
    R-->>O: 202
    O->>R: POST tools/call with session and version headers
    R-->>O: 200 text/event-stream
    R-->>O: SSE event carrying a ping request
    O->>R: POST ping response
    R-->>O: SSE event carrying the tools/call result
    alt server dropped the session
        O->>R: POST next request
        R-->>O: 404
        Note over O: fail the request, mark closed,<br/>reconnect on next use
    else the gateway stops the slot
        O->>R: DELETE with Mcp-Session-Id
    end
```

### Legacy HTTP+SSE (`sse.rs`)

- the gateway first sends `GET url` with `Accept: text/event-stream`. The first `endpoint` event, which must arrive within 30 seconds, gives the POST URL.
- The endpoint is resolved relative to `url` and must have the same origin. This keeps configured credentials from being sent to another host.
- Outgoing messages are POSTed one at a time, in order. Replies arrive as `message` events on the long-lived GET stream.
- When the stream ends, the connection is marked dead. The slot reconnects on the next use.

```mermaid
sequenceDiagram
    participant O as Gateway
    participant R as Remote server

    O->>R: GET /sse
    R-->>O: endpoint event with /messages?sessionId=x
    Note over O: endpoint must have the same origin as url
    O->>R: POST /messages initialize
    R-->>O: 202
    R-->>O: message event with the initialize result
    O->>R: POST /messages tools/call
    R-->>O: 202
    R-->>O: message event with the tools/call result
```

### SSE parser

`remote::SseParser` is an incremental parser for `text/event-stream`. It handles chunk boundaries, LF and CRLF, comment lines and multi-line `data:`, and defaults the event name to `message`. Both HTTP transports use it.

## Lifecycle

### Lazy start

Nothing starts when the gateway starts. A slot spawns its upstream in `Slot::upstream()` on the first request that actually needs the server. If `init` is not cached yet, the first `initialize` also needs the server.

### Idle reaping

`Hub::reap_loop` runs `reap()` every `clamp(min(idle_timeout) / 2, 1s, 15s)`. Each run:

1. closes sessions not seen for `session_ttl`;
2. for each slot with `inflight == 0` and `last_used` older than its `idle_timeout`, takes the upstream and shuts it down. The reaper uses `try_lock` on `live`, so it skips a slot that is in the middle of spawning.

### Enable, disable and reload

`Hub::set_enabled` flips the flag while holding the slots lock, and `slot_for` checks the flag under the same lock, so no slot can be created for a server after it has been disabled. Disabling removes the server's slots and sessions and stops every upstream. In-flight requests fail, and later requests on old sessions get `404` and then `503` on re-initialize. Enabling only flips the flag.

`Hub::reload` replaces the whole server table under the servers write lock, so no request can create a slot for a stale definition. Servers whose definition is unchanged keep their entry, so their slots, processes, list caches and sessions survive. Changed and removed servers have their slots and sessions removed under the same lock and their processes stopped afterwards. A server whose only change is `enabled` goes through `set_enabled`. Global timeouts are replaced too, and the idle timeout of kept slots is refreshed. Lock order is always servers, then slots, then sessions.

## Concurrency

- Shared state uses `parking_lot::Mutex`, which does not poison. No `parking_lot` guard is held across an `.await`.
- `Slot.live` is a `tokio::Mutex` because it is held across the spawn and handshake.
- Messages to an upstream go through an unbounded `mpsc` to one writer task, so writes to a child's stdin never interleave.
- Responses travel through `oneshot` channels in `Inner.pending`. When a transport dies, `mark_dead` clears the map, which drops every sender and wakes all waiters with an error.

## Security

- The `/mcp` routes are mounted on the Lanius gateway, behind its API-key check and concurrency limit. This crate does no authentication of its own.
- This crate's `guard` middleware rejects requests whose `Origin` header is present but whose host is not `localhost`, `127.0.0.1` or `::1` (`403`).
- Upstream `headers` are marked sensitive in reqwest, so they are not printed in debug output.
- The SSE `endpoint` must have the same origin as the configured `url`.

