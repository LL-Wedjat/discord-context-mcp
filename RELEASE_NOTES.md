# v1.3.2 - fix frozen window when closing to tray

This patch fixes the Settings window freezing ("Not Responding") when clicking **Hide Window** or **X** in `v1.3.1`.

- **Fix frozen window on UI close.** `winit`'s `Window::drop` posts `DESTROY_MSG_ID` to the window instead of calling `DestroyWindow` directly. Under `eframe`'s `run_and_return: true` mode, `run_native` has already exited the Win32 message loop by the time the `Window` is dropped, so that posted destroy message was never dispatched and the top-level window stayed on screen frozen while the main thread blocked in the tray. `CleanupGuard` now calls `pump_pending_win32_messages()` on the main thread right after `run_native` returns to dispatch the destroy message and cleanly destroy the window before blocking in the tray.

# v1.3.1 - Group DM support and tray idle CPU fix

This patch adds full Group DM support across discovery, reading, history sync, export, and search, with recency-ordered DM listings, and fixes an ~8% idle CPU spin when the app is closed to the tray.

- **Group DM recognition & recency ordering.** Parse Discord `type: 3` Group DMs across REST (`GET /users/@me/channels`) and Gateway events (`READY`, `CHANNEL_CREATE`, `CHANNEL_UPDATE`), including recipients and `last_message_id`. A SQLite migration adds `recipients_json` and `last_message_id` to `dm_channels` with legacy `kind` backfill. `list_dm_people` refreshes live DMs by default (with a `cacheOnly` opt-in) and returns entries sorted by recency, exposing `type: group_dm`, `name`, `members`, `channelId`, and `lastMessageId` for groups. Group DMs resolve by channel ID, group name, or members across `read_dm_with`, `sync_channel_history`, `export_cached_chat`, and `search_messages`. `send_dm` safely rejects Group DM targets while still refreshing live 1:1 DMs for discovery.
- **Fix ~8% idle CPU spin when closed to tray.** Replaced `CancelClose` + `ViewportCommand::Visible(false)` (which left `eframe 0.31` / `winit` stuck in `ControlFlow::Poll` once Windows stopped delivering `WM_PAINT` to hidden windows) with on-demand `eframe::run_native` (`run_and_return: true`) driven by a blocking `UiCommand` channel on the main thread. No OpenGL/winit loop runs while in the tray (0% CPU), with `WM_CLOSE` posted on shutdown and RAII cleanup of `window_hwnd` / `repaint_signal`.

# v1.3.0 - full-history sync, chat export, pagination/cache modes, and call rendering

This release adds full channel/DM history backfill with cursor-based continuation tracking (`channel_sync_state` tracking `oldest`/`newest` cursors; pass `before`/`after` to continue), compact chat export to disk, forward pagination and offline cache reads, embed rendering in both output formats, and Discord call message capture with call status/duration rendering.

- **Full history sync (`sync_channel_history`).** Paginate a channel or DM's complete history from the Discord REST API into the local SQLite cache (1-10000 messages per call, default 2000), with `channel_sync_state` tracking `oldest` and `newest` cursors and batched message upserts. Use `before` / `after` to continue a backfill in either direction from the recorded cursors and pick up where a previous run stopped.
- **Compact chat export (`export_cached_chat`).** Write cached messages to `<data_dir>/exports/` in the compact local-12hr format, returning `filePath`, `messageCount`, `charCount`, and `nextAfter`. Output paths are confined to the exports directory (absolute paths, drive prefixes, `..` traversal, symlink escapes, and overwrites are rejected), and URLs are optional via `includeUrls`.
- **Breaking output default change (`read_dm_with` / `read_channel`).** Compact local-12hr burst output is now the default (`compact: true`) with date dividers, an author legend, and attachment/embed tags. Non-empty compact output ends with both `prev_before: <first_message_id>` and `next_after: <last_message_id>` cursors, so backward and forward pagination work directly from it. Pass `compact: false` to opt out and return the verbose format with per-message snowflake IDs (needed for `replyTo` / write tools) and raw attachment URLs. Also adds `after` for forward pagination (an exclusive message-ID cursor) and `cacheOnly` for strictly offline reads from the local cache.
- **Embed rendering.** The verbose (`format_messages`, `format_live_messages`) and compact formatters now render embeds with title/description summaries, author names, fields, and URLs. Verbose lines also show `  ↳ [Embed: author — fields]` when no summary is present, and untrusted embed text is sanitized.
- **Discord call messages.** Capture `type: 3` call messages with their `call` payload, migrate the SQLite schema with `message_type` and `call_json`, and apply Gateway `MESSAGE_UPDATE` events to call state changes. Calls render across all formatters as `[Call: <duration|missed|ongoing|ended>]` (or bare `[Call]` / `[call]` until a status is known), with duration clamped to `0s` for end-before-start timestamps and `ended` when a start timestamp cannot be parsed.
- **15 MCP tools.** The tool set now includes `sync_channel_history` and `export_cached_chat` alongside the existing read and opt-in write tools.

# v1.2.1 - fix token validation hang and add Export Logs button

This patch fixes a hang when switching Discord accounts, hardens token validation, and adds a way to export diagnostic logs.

- **Fix cache-clearing hang on account switch.** `Db::clear_cache` bypassed the O(N^2) FTS5 `trg_messages_ad` full-table scan during mass deletion, clearing `messages_fts` directly and recreating the trigger in the same transaction.
- **Harden token validation.** Add a RAII `ValidatingGuard` that always clears the in-flight flag, move the account cache check to `spawn_blocking`, set a 10s `connect_timeout` in `validate_token`, and add step-by-step diagnostic logging in the Save Token flow.
- **Export Logs button.** Settings can now bundle log files to Desktop (with a Downloads fallback) and reveal the result in Explorer.
- **Version display.** The Settings heading and window title now show the app version.

# v1.2.0 - opt-in message sending, reactions, pagination, and account switching

This release adds opt-in Discord write tools with account-protection guardrails, read and pagination improvements, T3 Code Antigravity provider auto-registration, and automatic cache clearing when switching Discord accounts.

## Opt-in Discord write tools

Five new write tools are available but **disabled by default** (`allow_writes: false`) behind a Settings checkbox:

- **`send_dm`** — send a direct message to a user.
- **`send_channel_message`** — send a message to a channel.
- **`edit_message`** — edit one of your own messages.
- **`delete_message`** — delete one of your own messages.
- **`react_message`** — add or remove a reaction on a message.

## Account-protection & safety guardrails

- **5/60s burst cap** — write operations are limited to five per sixty seconds.
- **Fail-fast 429 handling** — rate-limit responses stop the write immediately rather than retrying or backing off blindly.
- **Automatic CAPTCHA/challenge circuit breaker** — detected challenges trip a circuit breaker that halts further writes.
- **Existing 1:1 DMs only** — direct messages can only be sent to conversations that already exist.
- **Strict target resolution** — message and channel targets are resolved strictly to avoid ambiguous writes.
- **Own-message-only edit/delete** — edits and deletions are restricted to messages authored by the current account.
- **`@everyone`/`@here`/role-ping rejection** — mentions that ping broad audiences are rejected.
- **`<untrusted_discord_messages>` prompt-injection framing** — fetched message content is wrapped in untrusted-data framing to reduce prompt-injection risk.

## Read & pagination improvements

- Message and channel IDs are now exposed on read tools.
- Reply references are included when reading messages.
- `before` pagination is available on read tools for paging through history.

## T3 Code Antigravity provider auto-registration

`discord-context` is now registered across all `~/.t3/userdata/providers/antigravity/<id>/config/mcp_config.json` profiles (including 0-byte files), alongside `~/.gemini/config/mcp_config.json`.

## Automatic cache clearing on account switch

The active `account_user_id` is tracked in SQLite. When the Discord account changes, stale cached servers, channels, DMs, and messages are cleared automatically.

# v1.1.2 - automatic MCP client registration

On launch and on the tray Reconnect action, discord-context now registers its streamable-HTTP endpoint with installed AI clients: OpenCode, Codex, Claude Code, and Antigravity.

- **Non-intrusive client detection:** Detects installed clients without creating empty config directories.
- **Preserves existing configuration:** Preserves other config keys and TOML comments.
- **Fails fast on malformed configs:** Reports errors rather than clobbering or truncating invalid configs.
- **Atomic file writes:** Writes config files atomically to prevent corruption.
- **Idempotent registration:** Clean, repeatable registration across restarts and port changes.
- **Broad client compatibility:** Migrates existing stdio entries and handles UTF-8 BOMs as well as Antigravity `serverUrl`.

# v1.1.1 - hardening follow-ups

A follow-up to v1.1.0 that tightens the safety and protocol changes shipped there:

- **Opt-in live gateway with immediate shutdown.** The gateway stays OFF by default; the Settings toggle is now applied live, and disabling it fires the shutdown `Notify` so the gateway wakes and stops immediately.
- **Correct REST 429 backoff accounting.** The concurrency semaphore permit is released during backoff, so rate-limited requests no longer leak permits and stall later calls.
- **Crash-safe settings writes.** Settings are written atomically to avoid truncated or corrupt config after an interrupted save.
- **DM-only search scoping with live discovery.** Search can be scoped to DMs, and cached DM channels are checked first with a live `list_dm_channels()` refresh when none is cached yet, falling back to local FTS only if no DM channel is found.
- **JSON-RPC conformance.** Correct handling of `id: null` notifications and the `ping` method.
- **Dynamic version reporting.** The REST user-agent and MCP server info now use `CARGO_PKG_VERSION` instead of a hardcoded string.

# v1.1.0 - safer user-token defaults

This release hardens the default posture to match DiscordChatExporter's safety model: live gateway capture is now opt-in, REST traffic no longer impersonates a browser, and message search works without the gateway.

## Highlights

- **DiscordChatExporter-style safety — gateway is OPT-IN and OFF by default.** A new **Enable live gateway (higher detection risk)** checkbox in Settings controls it, and all three start sites respect the toggle.
- **REST calls no longer spoof a browser client.** Removed `x-super-properties` and the Chrome user-agent from REST requests; they now send an honest `discord-context-mcp/1.1.0` UA. Browser properties remain only in the opt-in gateway IDENTIFY.
- **REST message search for DMs and servers.** Includes index-warmup retry plus a local SQLite FTS5 fallback, so a cold index never returns false empty results.
- **Safer 429 handling.** Adds a +1s buffer, a 60s cap, and absolute reset deadlines, backed by a 2-permit concurrency semaphore.

## Quick start

1. Download `discord-context-mcp.exe` from this release and run it.
2. Click the tray icon → **Settings**, paste your Discord user token, and save.
3. Add the MCP server to `opencode.json`:

```json
{
  "mcp": {
    "servers": {
      "discord-context": {
        "type": "remote",
        "url": "http://127.0.0.1:3774/mcp"
      }
    }
  }
}
```

4. Restart T3 Code.

## Note

If you explicitly want live gateway capture, enable the **Enable live gateway (higher detection risk)** toggle in Settings, then use **Reconnect** (or restart the app) to start the gateway.
