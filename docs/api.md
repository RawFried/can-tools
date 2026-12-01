# CAN Tools HTTP / WebSocket API

All endpoints are served from the same origin as the web UI. Request and response bodies are
UTF-8 JSON unless noted otherwise. Failures use the HTTP status code plus:

```json
{"ok": false, "error": "人类可读的错误说明"}
```

Hex values in JSON are plain unsigned integers (not strings). The UI is responsible for parsing
`0x...` input and rendering values as hex.

## Status object

```json
{
  "device": {
    "open": true,
    "info": {
      "index": 0,
      "fw_version": "3.51",
      "serial": "000000000001",
      "hw_type": "CAN-Linux",
      "channel_count": 2
    }
  },
  "channels": [
    {
      "index": 0,
      "source": "usb",
      "name": "CAN1",
      "running": true,
      "baud": "500k",
      "mode": "normal",
      "filter": {"acc_code": 0, "acc_mask": 4294967295, "mode": 1},
      "bitrate": null,
      "state": null,
      "software_filters": [{"extended": false, "start": 256, "end": 511}],
      "metrics": {"rx_frames": 1234, "rx_rate": 420.5, "bus_load": 12.34}
    },
    {"index": 1, "source": "usb", "name": "CAN2", "running": false, "baud": null,
     "mode": null, "filter": null, "bitrate": null, "state": null,
     "software_filters": [],
     "metrics": {"rx_frames": 0, "rx_rate": 0.0, "bus_load": null}},
    {"index": 2, "source": "socketcan", "name": "can0", "running": true, "baud": null,
     "mode": "normal", "filter": null, "bitrate": 500000, "state": "up",
     "software_filters": [{"extended": false, "start": 512, "end": 767}],
     "metrics": {"rx_frames": 512, "rx_rate": 87.2, "bus_load": 5.02}}
  ],
  "recording": {
    "active": true,
    "file": "can-20261109-150000.csv",
    "frames": 1234,
    "started_at_ms": 1762681200000
  },
  "stats": {
    "rx_frames": 1234,
    "filtered_frames": 3,
    "rx_rate": 420.5,
    "recorded_frames": 1234,
    "tx_frames": 12
  },
  "server": {
    "version": "0.1.0",
    "data_dir": "/home/user/.local/share/can-tools",
    "recordings_dir": "/home/user/.local/share/can-tools/recordings"
  }
}
```

- `channels` always starts with the two USB entries (`index` 0/1, `source: "usb"`); every
  registered SocketCAN link follows (`source: "socketcan"`, `index` 2–65), whether running or not.
- `channel` ids are the only routing key used by frames, configuration and sends. USB ids are fixed
  (0 = CAN1, 1 = CAN2); SocketCAN ids are assigned by the worker on first discovery/configuration,
  start at 2 and are never reused within one process lifetime (at most 64 links).
- `name` is `CAN1`/`CAN2` for USB and the interface name (`can0`) for SocketCAN.
- `bitrate` is the interface rate read from `/sys/class/net/<name>/can_bittiming/bitrate`; when
  sysfs reports none (a `vcan` interface, or one hidden in a new network namespace) it falls back
  to the rate requested in the last `POST /api/config` for that running link. It is `null` for USB
  and for stopped links without a visible sysfs rate.
- `state` is `up`/`down` from the sysfs `flags` `IFF_UP` bit, or `unknown` when sysfs does not show
  the interface (for example a `vcan0` created inside a new network namespace). It is `null` for USB.
- `baud` is one of `5k`, `10k`, `20k`, `50k`, `100k`, `125k`, `250k`, `500k`, `800k`, `1000k`.
- `mode` is one of `normal`, `monitor`, `self_test`. USB channels report the firmware mode; SocketCAN
  links report the application-level mode (`monitor` rejects sends, `self_test` is not allowed).
  Stopped channels report `null`.
- `filter` (hardware acceptance filter) exists for USB channels only; SocketCAN links report
  `null` and their bitrate/timing is configured by the kernel interface itself.
- `filter.mode` is `0` (accept all), `1` (single filter) or `2` (dual filter). The
  controller compares a normalized 32-bit value, not the raw CAN ID: standard frames use
  `acc_code = id << 21` with `acc_mask = 0x001FFFFF`; extended frames use
  `acc_code = id << 3` with `acc_mask = 0x00000007`. A frame passes when
  `(normalized & !acc_mask) == (acc_code & !acc_mask)`. `acc_code = 0` and
  `acc_mask = 0xFFFFFFFF` accept every frame. The web UI exposes **ID ranges only**: it derives a
  hardware filter that is a *superset* of the ranges (the smallest power-of-two aligned block
  covering them) so the controller can pre-drop frames, and sends the exact ranges as
  `software_filters` for precise matching. An empty range list, or ranges mixing standard and
  extended frames, falls back to accept-all. Range semantics therefore live in `software_filters`;
  clients that need an exact hardware filter still set `filter` directly.
- `software_filters` is **per channel** (there is no global filter): the ID ranges currently applied
  to that channel, `[]` meaning "accept everything". A frame passes when at least one record matches
  both its standard/extended flag and `start <= id <= end`. SocketCAN links only apply this
  software layer; USB channels apply it after their hardware acceptance filter.
- `metrics` is **per channel**, computed by the worker once per second:
  - `rx_frames` counts frames accepted on that channel since it was started (software filters
    applied), and resets when the channel stops, restarts or `POST /api/frames/clear` runs.
  - `rx_rate` is the accepted frame rate over the last statistics window (frames/s).
  - `bus_load` is the estimated bus load in **percent** (0–100, two decimals) for that channel:
    `(bits/s ÷ channel bit rate) × 100`. Bit counts use classic CAN frame lengths without bit
    stuffing — standard frames `47 + 8 × dlc`, extended frames `67 + 8 × dlc`, remote frames
    `47`/`67` (no data) — and **include frames dropped by software filters**, because they still
    occupy the bus. USB uses the channel `baud` rate; SocketCAN uses its sysfs `bitrate`, falling
    back to the rate requested in the last `POST /api/config` when sysfs reports none (for example
    a `vcan` interface or an interface hidden in a new network namespace). The value is `null`
    only when the channel is stopped or no rate is known at all, and stopped channels report
    `{"rx_frames": 0, "rx_rate": 0.0, "bus_load": null}`. A misconfigured rate can push the
    estimate above 100 (it is not clamped).
- `stats.rx_frames`/`stats.rx_rate` cover frames accepted from all links; `stats.tx_frames` counts
  frames successfully sent through any link since the device was opened or the counters cleared.
- `server.recordings_dir` is the absolute directory new recordings are written to. It defaults to
  `<data_dir>/recordings` and can be changed with `POST /api/recording/dir`.

## Frame object

```json
{
  "seq": 17,
  "time_ms": 1762681234567,
  "device_ts": 12345,
  "channel": 0,
  "id": 291,
  "extended": false,
  "remote": false,
  "tx": false,
  "dlc": 8,
  "data": "11 22 33 44 55 66 77 88"
}
```

`time_ms` is the host receive time in UNIX milliseconds. `channel` is the routing id of the source:
`0`/`1` for USB, `2`–`65` for SocketCAN links. `device_ts` is the raw 32-bit counter reported by the
USB device (`0` for SocketCAN frames). `data` is uppercase hex separated by single spaces (empty
string when `dlc` is 0). `tx` is `true` for frames written by `POST /api/send`: they are pushed into
the live buffer and streamed to WebSocket clients so the UI can show them, and they are recorded
with `direction=tx` when recording is active. They are not counted as received frames
(`stats.rx_frames`/`stats.rx_rate`). `seq` stays strictly increasing across received and sent
frames.

## DBC definition object

Each channel can have its own parsed DBC definition with this shape. All fields are always present.

```json
{
  "name": "demo.dbc",
  "loaded_at_ms": 1762681234567,
  "messages": [
    {
      "id": 291,
      "extended": false,
      "name": "EngineData",
      "dlc": 8,
      "sender": "ECU",
      "signals": [
        {
          "name": "EngineSpeed",
          "start_bit": 0,
          "length": 16,
          "little_endian": true,
          "signed": false,
          "factor": 0.25,
          "offset": 0.0,
          "min": 0.0,
          "max": 16383.75,
          "unit": "rpm",
          "receivers": ["CLUSTER"],
          "value_kind": "unsigned",
          "mux": null,
          "values": [
            {"raw": 0, "label": "Off"},
            {"raw": 1, "label": "On"}
          ]
        }
      ]
    }
  ]
}
```

- `id` never includes the frame-type flag: standard IDs are `0..=0x7FF`, extended IDs are
  `0..=0x1FFFFFFF`; `extended` comes from bit 31 of the DBC `BO_` raw ID.
- `dlc` is clamped to `0..=8` (larger values are stored as 8).
- `value_kind` is `unsigned`, `signed`, `float` or `double`. The `SG_` sign selects signedness;
  `SIG_VALTYPE_ <id> <signal> : 1` forces `float` and `: 2` forces `double` (both clear `signed`).
- `mux` is `null` for a normal signal, `{"is_multiplexer": true, "value": null}` for `M`, and
  `{"is_multiplexer": false, "value": 3}` for `m3`. `m<N>M` is reported with
  `is_multiplexer: true` and `value: N`.
- `values` is the `VAL_` table (`[]` when absent); `raw` is a signed 64-bit integer.
- `receivers` keeps every receiver name verbatim, including `Vector__XXX`; it is `[]` when the
  signal declares no receiver.
- Unrelated DBC sections (`VERSION`, `NS_`, `BS_`, `BU_`, `CM_`, `BA_DEF_`, `BA_`, `VAL_TABLE_`,
  `SGTYPE_`, `EV_`, …) are ignored. Lines starting with `//` are comments.
- Limits: content ≤ 1 MiB, ≤ 5000 messages, ≤ 512 signals per message. Parse failures are
  reported with a 1-based line number and a Chinese message.

## REST

### `GET /api/health`

```json
{"status": "ok", "version": "0.1.0"}
```

### `GET /api/devices`

Enumerates matching USB devices (04d8:0053) and the SocketCAN interfaces found in
`/sys/class/net` (`type == 280`, sorted by name). Only valid while the USB device is closed; while
open, the current device is returned.

```json
{
  "devices": [{"index": 0, "fw_version": "3.51", "serial": "000000000001",
               "hw_type": "CAN-Linux", "channel_count": 2}],
  "socketcan": [
    {"name": "can0", "channel": 2, "bitrate": 500000, "state": "up", "running": true}
  ]
}
```

- `socketcan` contains every link the worker has registered (discovered or configured), including
  stopped ones (`running: false`). `channel` is the routing id described in the status object.
- Discovery also tolerates interfaces that are not visible in sysfs (new network namespaces);
  configuring such a link by name still works.

### `GET /api/status`

Returns the status object above.

### `POST /api/device/open`

```json
{"index": 0}
```

Response: `{"ok": true, "status": { ... }}`

The request may take a few seconds while the device re-enumerates after a recent close.

### `POST /api/device/close`

No body. Closes the USB device and resets USB channel state (USB channels therefore forget their
ranges until sent again). Running SocketCAN links are **not** affected: they keep receiving and keep
their own ranges. The recording is flushed only when no SocketCAN link is still running.
Response: `{"ok": true, "status": { ... }}`

### `POST /api/config`

Configures and starts channels, each with its own rate **and its own filters**. USB entries are
initialized with their own baud rate, hardware acceptance filter and ID ranges; SocketCAN entries
are started (or restarted) with their own ID ranges, and down interfaces are enabled automatically
at the entry's `bitrate` (requires root or `CAP_NET_ADMIN`); interfaces that are already up are used
as-is without any privileged operation. At least one of `usb`/`socketcan` must be non-empty.
Re-applying while running restarts the selected channels/links; unselected channels stay running.

```json
{
  "usb": [
    {"index": 0, "baud": "500k",
     "filter": {"acc_code": 0, "acc_mask": 4294967295, "mode": 1},
     "software_filters": [{"extended": false, "start": 256, "end": 511}]},
    {"index": 1, "baud": "250k"}
  ],
  "socketcan": [
    {"name": "can0", "bitrate": 500000,
     "software_filters": [{"extended": false, "start": 512, "end": 767}]}
  ],
  "mode": "normal"
}
```

- `usb` is optional (default `[]`). Each entry is
  `{"index": 0|1, "baud": "<rate>", "filter": {...}, "software_filters": [...]}`; `baud` is
  required per entry (one of `5k`, `10k`, `20k`, `50k`, `100k`, `125k`, `250k`, `500k`, `800k`,
  `1000k`), indexes must be unique, and the USB device must be open. `filter` and
  `software_filters` are optional and default to "accept everything" for that channel. The list may
  be empty when only SocketCAN links are being started.
- `socketcan` is optional (default `[]`). Each entry is
  `{"name": "<iface>", "bitrate": <bps>, "software_filters": [...]}` where `name` is 1–15
  characters of `[A-Za-z0-9_.-]`, `bitrate` is optional (default `500000`, allowed
  `1000`–`1000000`), `software_filters` is optional, duplicate names are ignored (first entry wins)
  and at most 8 links may be started per request.
- `mode` is one of `normal`, `monitor`, `self_test` and applies to every channel started by the
  request. `monitor` means receive-only: USB channels switch the controller to listen-only (no ACK),
  while SocketCAN links enforce it in the application layer (sends are rejected). `self_test` is
  USB-only and is rejected for SocketCAN links. The legacy name `listen_only` is still accepted on
  input.
- SocketCAN links have no hardware acceptance filter and keep the timing configured on the kernel
  interface (`bitrate`/`state` in the status object report it). Filters are validated per channel:
  at most 16 ranges, each range legal for its standard/extended flag, and `filter.mode` must be
  `0`/`1`/`2`.
- Interfaces that do not support bitrate configuration (e.g. `vcan`) still get enabled; the
  `EOPNOTSUPP` from setting the bitrate is ignored. Their status keeps `bitrate: null`.
- Error cases: both lists empty → `至少选择一个 USB 通道或 SocketCAN 链路`; duplicate USB index →
  `USB 通道 0 重复配置`; unknown interface → `SocketCAN 接口 can9 不存在`; missing privileges →
  `启用 SocketCAN 接口 can0 需要 root 或 CAP_NET_ADMIN 权限: 请以管理员身份运行，或手动执行 ip link set can0 up type can bitrate 500000`;
  other netlink failures → `{动作} SocketCAN 接口 can0 失败: {原始错误}`.
- The v5 shape replaces the old global `filter`/`software_filters` and the v4
  `channels`/`baud`/`socketcan_bitrate` fields; old top-level names are ignored by the deserializer
  (an old-style `socketcan: ["can0"]` string array is rejected).
- If any channel/link started by this request fails (including the automatic bring-up), all
  channels and links started by the request are rolled back before the error is returned
  (previously running links are not restored).

Response: `{"ok": true, "status": { ... }}`

### `POST /api/filters`

Updates filtering on **already running** channels, one entry per channel:

```json
{
  "channels": [
    {"channel": 0,
     "filter": {"acc_code": 0, "acc_mask": 4294967295, "mode": 1},
     "software_filters": [{"extended": false, "start": 256, "end": 511}]},
    {"channel": 2,
     "software_filters": [{"extended": false, "start": 512, "end": 767}]}
  ]
}
```

- `channels` must not be empty (`至少选择一个通道`), ids must be unique (`通道 0 重复`) and every
  listed channel must be running.
- `filter` is optional and only meaningful for USB channels; when it differs from the running
  hardware filter the worker re-runs `InitCAN` + `StartCAN` without `ResetCAN`/close (a fast hot
  re-initialization, not a channel stop). If it is omitted, the hardware filter is left unchanged.
- SocketCAN links have no hardware acceptance filter: a `filter` on such an entry is **ignored** and
  only `software_filters` is applied.
- `software_filters` replaces that channel's ranges immediately (empty list = accept everything);
  other channels keep their own ranges. At most 16 ranges per channel.
- If only software filters changed, no USB I/O is performed.
- The request also accepts monitor-mode channels (they still receive/filter).

Response: `{"ok": true, "status": { ... }}`

### `POST /api/stop`

Stops the given channel/link ids. An omitted `channels` field stops all running USB channels and
SocketCAN links; ids that are not running are skipped.

```json
{"channels": [0, 1, 2]}
```

- `0`/`1` are USB channels, `2`–`65` SocketCAN link ids.
- A stopped SocketCAN link stays registered (and keeps its id) but reports `running: false`; it must
  be configured again to resume. Stopping a link never touches USB channels and vice versa.

Response: `{"ok": true, "status": { ... }}`

### `POST /api/send`

Sends one CAN frame on a running channel or link. For USB the device must be open and the target
channel started (for example with `mode: "self_test"` to see the frame loop back into the receiver);
channels in `monitor` mode reject sends on both USB and SocketCAN (USB uses the controller
listen-only mode, so it does not ACK either). Any error reported by the kernel is returned as a
Chinese message.

```json
{
  "channel": 0,
  "id": 291,
  "extended": false,
  "remote": false,
  "dlc": 8,
  "data": "11 22 33 44 55 66 77 88"
}
```

- `channel` accepts `0`/`1` (USB) and `2`–`65` (SocketCAN link ids from the status object).
- `id` is validated against 0x7FF (standard) or 0x1FFFFFFF (extended).
- `data` accepts spaced bytes (`"11 22 33"`), a contiguous string (`"112233"`) or tokens with
  `0x` prefixes; at most 8 bytes.
- `dlc` is optional. For data frames it must equal the byte count; for remote frames it may be
  0–8 and `data` must be empty.
- A successfully sent frame is pushed into the live frame buffer with `tx: true` and broadcast as a
  normal `frames` event, so it appears in the frame list even when the bus does not loop it back.
  It is also appended to the active recording with `direction=tx`. Sent frames do not change
  `stats.rx_frames`/`stats.rx_rate`. A device or bus that echoes the frame (for example `self_test`
  mode) produces an additional received frame with `tx: false` and `direction=rx`.

Response: `{"ok": true, "status": { ... }}`

### `POST /api/recording/start`

No body. Starts a new CSV recording under `server.recordings_dir`. At least one USB channel or
SocketCAN link must be running; otherwise the request fails with `没有运行中的链路，无法开始录制`.
The USB device does not have to be open when a SocketCAN link is running.

Response: `{"ok": true, "file": "can-20261109-150000.csv", "status": { ... }}`

An error is returned when recording is already active.

### `POST /api/recording/stop`

No body. Flushes and closes the current recording.

Response: `{"ok": true, "file": "can-20261109-150000.csv", "frames": 1234, "status": { ... }}`

### `POST /api/recording/dir`

Selects the directory used for new recordings:

```json
{"path": "/absolute/path/to/recordings"}
```

- An empty/blank `path` restores the default `<data_dir>/recordings` and deletes the persisted
  setting.
- The path must be **absolute**; relative input fails with
  `录制目录必须是绝对路径: <value>`.
- Missing directories are created and then probed for writability (a temporary file is written and
  removed). A non-directory path fails with `录制目录不是目录: <path>`; create/write failures
  return `创建录制目录 <path> 失败: <reason>` / `录制目录不可写 <path>: <reason>`.
- On success the worker switches directories, `server.recordings_dir` is updated (a `status` event
  is broadcast), the path is persisted to `<data_dir>/recording-dir.txt`, and the response is
  `{"ok": true, "status": { ... }}`.
- Switching while recording is active is allowed: the already open file keeps being written to its
  original path, and the **next** recording uses the new directory.
- At startup the persisted file is loaded; if it is missing, blank, not absolute or points to a
  directory that no longer exists, the default directory is used.

### `GET /api/logs`

Lists the runtime log files under `<data_dir>/logs` (the current file plus up to three rotations),
newest modification first, together with the directory for display:

```json
{"dir": "/home/user/.local/share/can-tools/logs",
 "files": [{"name": "can-tools.log", "size": 252, "modified_ms": 1762681250000},
           {"name": "can-tools.log.1", "size": 8388608, "modified_ms": 1762680000000}]}
```

- `files` is empty when the directory does not exist yet (the server creates it at startup).
- Only `can-tools.log` and `can-tools.log.1`–`can-tools.log.3` are listed; other entries are
  ignored.
- The file is written by the server itself: startup parameters, channel/recording actions, driver
  messages, API errors and panics (timestamp + thread name). It rotates at 8 MiB and keeps the
  current file plus 3 rotations. `RUST_LOG` overrides the default
  `can_tools=info,canalyst_ii=info` filter.

### `GET /api/logs/{name}`

Downloads one log file as `text/plain; charset=utf-8` with an attachment filename. `{name}` must be
`can-tools.log` or `can-tools.log.1`–`.3`; other names fail with `非法日志文件名`, and a missing
file fails with `日志文件不存在`.

### Recorded CSV format

Recording files are UTF-8 CSV with this header:

```text
time,unix_ms,channel,link,direction,id,id_hex,extended,remote,dlc,data
```

- `channel` keeps the historical 1-based numbering (`1`/`2` for USB, `3` for link id 2, …).
- `link` is the routing name: `CAN1`, `CAN2` or the SocketCAN interface name (`can0`).
- `direction` is `rx` for frames received from the bus and `tx` for frames sent with
  `POST /api/send`. Both are recorded.
- `id` is decimal, `id_hex` is `0x`-prefixed hex, `extended`/`remote` are `0`/`1`, `data` is
  uppercase hex separated by single spaces.

### `POST /api/frames/clear`

Clears the in-memory live frame buffer and counter display (recorded files are untouched).
Response: `{"ok": true}`

### `POST /api/dbc/{channel}`

Uploads and parses a DBC file for one channel. The body carries the raw text:

```json
{"name": "demo.dbc", "content": "VERSION \"\"\n...\n"}
```

- `{channel}` is `0`/`1` for USB or `2`–`65` for SocketCAN link ids.
- `content` must not exceed 1 MiB.
- Each channel keeps **its own** definition; uploading replaces only that channel's definition and
  does not affect other channels. The definition is persisted under
  `<data_dir>/dbc/channel-<channel>-<safe-name>.dbc` and a `dbc` WebSocket event with `channel` is
  broadcast.
- The safe name keeps only `[A-Za-z0-9._-]`, must end in `.dbc`, may not contain path separators,
  and is at most 96 characters.
- Response: `{"ok": true, "channel": 0, "dbc": { ... }}`
- Parse or validation failure: `400` with `{"ok": false, "error": "第 12 行: ..."}`.

### `GET /api/dbc/{channel}`

Returns that channel's loaded definition, or `null` when none is loaded:

```json
{"channel": 0, "dbc": { ... }}
```

```json
{"channel": 0, "dbc": null}
```

`{channel}` outside `0`–`65` fails with `非法通道 ...`.

### `DELETE /api/dbc/{channel}`

Removes that channel's definition and deletes its persisted file(s). Succeeds even when nothing is
loaded. Response: `{"ok": true, "channel": 0}`

### `GET /api/recordings`

Lists `.csv` files in the current `server.recordings_dir`:

```json
{"recordings": [{"name": "can-20261109-150000.csv", "size": 12345, "modified_ms": 1762681250000}]}
```

### `GET /api/recordings/{name}`

Downloads one CSV recording from the current `server.recordings_dir` with `Content-Type: text/csv`
and an attachment filename. `{name}` must be a plain file name ending in `.csv` (no separators).

### `DELETE /api/recordings/{name}`

Deletes a recording from the current `server.recordings_dir`. Response: `{"ok": true}`

## WebSocket `/ws`

On connect the server sends one snapshot message, then streams events. The client may send
`ping` text frames; they are ignored, and the connection is closed by the client or server.

Snapshot (only channels with a loaded definition appear in `dbcs`):

```json
{"type": "snapshot", "status": { ... }, "frames": [ ... ],
 "dbcs": [{"channel": 0, "dbc": { ... }}, {"channel": 2, "dbc": { ... }}]}
```

Event variants:

```json
{"type": "frames", "frames": [ ... ]}
{"type": "status", "status": { ... }}
{"type": "log", "level": "info", "message": "已启动 CAN1 (500k)"}
{"type": "cleared"}
{"type": "dbc", "channel": 0, "dbc": { ... }}
```

A `dbc` event is broadcast after `POST /api/dbc/{channel}` and `DELETE /api/dbc/{channel}`
(`dbc: null` for the latter). Each channel has an independent definition; the `status` object is
unchanged and does not contain DBC state. `frames` events (and the snapshot buffer) may contain
sent frames with `tx: true` alongside received frames. Status is also pushed at least once per
second while frames flow. Clients should reconnect with backoff when the socket closes.

`frames` events are coalesced: the worker broadcasts accumulated frames at most every 30 ms, or
immediately once 1024 frames are pending. A single message therefore normally carries a batch of
frames rather than one, and the server pushes far fewer WebSocket messages than the frame rate.
Frame order is preserved, and the shared live buffer (`snapshot`, `GET /api/frames`) is appended
atomically per batch, so it may trail the bus by up to one flush interval. `POST /api/frames/clear`
discards frames that have not been broadcast yet.

Clients that cannot render every frame should keep the full buffer and thin the display (for
example render only the newest frames each animation frame), instead of slowing the socket down:
TCP backpressure otherwise accumulates latency and the broadcast channel starts skipping events.
