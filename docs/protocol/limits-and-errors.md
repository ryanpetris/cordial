# Limits and Errors

[Protocol index](README.md)

## Limits

| Limit | Value |
| --- | --- |
| Complete host `Request` | 1024 protobuf bytes (including envelope and all entries) before COBS encoding |
| Adapter response/event frames | No total protocol size cap |
| Rust host receive frame | 32 MiB (`33,554,432` decoded bytes; `33,686,537` COBS bytes excluding delimiter) |
| `AdapterHello` | 1024 decoded protobuf bytes (`ClientHello` is always empty) |
| Pointer Sensor DPI choices | <= 6 per sensor |
| Scan candidates | 32 per scan |
| Connections / enabled devices | `CONNECTIONS.limit` / `DEVICES.limit` per transport |
| Pairing connection | 1 at a time, counted in the BLE connection limit or reserved separately for Classic |
| Saved devices and profiles | Bounded by flash (`ERROR_CODE_STORAGE_FULL` when full) |
| Loaded profiles | Shared by ID within `ProfileSupport.resources[MEMORY].limit` |
| Profile layers per device | `ProfileSupport.resources[LAYERS].limit` |
| Remap outputs | `ProfileSupport.resources[OUTPUTS].limit` per rule and per held input |
| Adapter name / profile name / text info | `1..64` UTF-8 bytes (`<= 64` for text info), no control characters |
| File path | Canonical absolute UTF-8, `<= 192` bytes |
| Bounded file read / file write | `1..512` bytes per read (required in assisted production mode); `<= 512` data bytes per write |
| Host migration input / RAM | `<= 16,384` files, `<= 64 MiB` total input, `<= 256 MiB` total RAM (no disk spill) |
| Migration subprocess IPC frame | `1..65,536` protobuf bytes after 4-byte LE length prefix |

HID report-map and forwarding limits are documented in [HID forwarding](hid-forwarding.md). Rust receive buffering is described in [Rust host receive limit](transport.md#rust-host-receive-limit).

### Bluetooth Capacity

Each transport reports its enabled-device allowance in `DEVICES.limit` and its link allowance in `CONNECTIONS.limit`. `DEVICES.count` and both limits are omitted until storage is ready. Connecting and closing links occupy their slots until freed. BLE links count against the link allowance during pairing too, while Classic keeps a separate slot for pairing. At the BLE link limit, enabled BLE devices wait for a link to close before automatically reconnecting. At that limit, `ConnectDevice` for a disconnected BLE device returns `NO_CAPACITY` with reason `CONNECTIONS`, and a BLE pairing request returns the same error unless it closes a BLE link itself, as described in [Commands](commands.md).

`rust/tools/bluetooth_config.rs` generates matching Rust and C pool sizes from `CORDIAL_CONFIG` and `rust/tools/bluetooth_limits.json`. Builds without a board configuration use RP2350 allowances. A supplied board configuration must name a supported `chip`.

| Board Preset | Enabled Classic Devices and Normal Links | Enabled BLE Devices | Simultaneous BLE Links | Runtime Slots (incl. Pairing) | Native Classic Bonds | Native BLE Bonds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `pico_w` | 2 | 8 | 5 | 8 | 3 | 9 |
| `pico2_w` | 6 | 14 | 5 | 12 | 7 | 15 |
| `pimoroni_pico_plus2_w` | 6 | 14 | 5 | 12 | 7 | 15 |
| `waveshare_rp2350b_plus_w` | 6 | 14 | 5 | 12 | 7 | 15 |
| `esp32s3` | 0 | 8 | 4 | 4 | 0 | 9 |

Each supported transport reserves one extra native bond entry for pairing, while at most one pairing connection runs at a time. ESP32-S3 configures 10 controller activities for links and scanning.

#### BTstack

BTstack opens BLE connections at 7.5 ms and never requests an interval change after a link opens. Pairing or re-encryption waits 300 ms when another BLE link is already open. If a BLE device answers Exchange MTU with ATT Request Not Supported, BTstack continues HID setup using the default 23-byte LE ATT MTU.

When a connected device makes a valid request for an interval range over the Link Layer or L2CAP, BTstack offers the controller the two shortest requested intervals. A controller that accepts the update applies the longer of the two, 1.25 ms above the shortest. BTstack passes a single-interval request to the controller unchanged. In both cases, BTstack keeps the requested latency and supervision timeout. The controller can still refuse an update, and the link then keeps its timing.

When the Pico controller rejects a direct connection attempt because it has reached its connection limit, BTstack reports connection capacity and leaves existing links running. When the controller rejects the command to start an automatic BLE reconnect, BTstack keeps the eligible peers and existing links. At the connection limit, it retries after 3 s. For any other rejection, it retries after 250 ms, doubling to at most 4 s, and resets the delay when an automatic reconnect completes. In either case, a closing link starts the retry early. When the controller refuses to add a device to the accept list, BTstack repairs that entry. Recovery targets only still-eligible devices and leaves unrelated connections running. After the transport sends an automatic BLE connection command, the controller has 10 s to acknowledge it. Once the controller acknowledges the command, BTstack can wait indefinitely for a sleeping or disconnected device.

Under load, BTstack drops excess scan discoveries and reserves queue space for lifecycle and control events. Each radio power-on has 10 s to become ready for Cordial, including the controller capability query at the end. BTstack restarts the radio if power-on times out or if the controller does not acknowledge an outgoing automatic BLE connection command within 10 s after the transport sends it. It also restarts the radio when a connection attempt or its cancellation ends unexpectedly, a link does not close in time, the controller reports a hardware error, or critical controller state is lost. Every link closes, and saved devices reconnect when the radio is ready. The first restart begins at once. Each further restart waits 250 ms from when it is requested, doubling to at most 4 s. If the radio fails to power on, BTstack retries with the same 250 ms to 4 s backoff. When a device finishes connecting, the backoff resets, so the next restart begins at once. Retry delays live in RAM.

If Bluetooth bond storage fails or the adapter cannot start or exchange data with its radio chip, Bluetooth stays unavailable until the adapter restarts.

#### ESP32-S3 NimBLE

ESP32-S3 NimBLE supports four simultaneous BLE links. Every initial interval reserves enough radio time for 30 ms links in the remaining slots. The adapter classifies a saved device from its saved HID input roles and a new pairing from its advertised input kinds. A link keeps that class until it reconnects, even if the adapter learns new input roles. Each class has a default interval:

- A pointer or gamepad defaults to 7.5 ms only as the first or second link, when no other link uses 7.5 ms. Otherwise, it defaults to 15 ms when that fits, or to 30 ms.
- Any other device, including one whose input roles are unknown, defaults to 15 ms when that fits and no other device in this class uses 15 ms or faster. Otherwise, it defaults to 30 ms.

A direct connection opens at the device's default. An accept-list connection opens at the fastest default among the eligible peers. If the device that connects has a slower default and is the only BLE link, the adapter lengthens the link to that default. New connections wait at most 2 s for that lengthening to finish. If another BLE link is open instead, the device keeps the faster interval until it reconnects, unless it asks for a timing change. If a device outside the pointer and gamepad class keeps 7.5 ms this way, a pointer that joins later starts at 30 ms when 15 ms does not fit.

After a resource refusal, a direct connection retries at once at the next longer interval and fails if 30 ms is refused. A direct connection whose link drops before it is established retries at once, for as long as the connection attempt lasts. After a resource refusal, an automatic reconnect keeps current connections, retains the eligible peers, and retries at the next longer interval, staying at 30 ms. An automatic reconnect that fails for any other reason, including a link that drops before it is established, retries at the same interval. Automatic reconnect retries back off from 250 ms to at most 4 s. A successful connection resets the backoff. When a link closes or a link's interval increases, the adapter clears the longer retry interval and wakes the retry early. A change to the eligible list clears the longer retry interval without ending the current delay. If a new link does not finish its initial exchange within 5 s of forming, the adapter closes it.

When the radio refuses a scan start, scan stop, or cancellation, the adapter retries after 250 ms, doubling to at most 4 s, without affecting open connections. When the radio refuses to start a disconnection, the adapter retries on its own timer after 250 ms, 500 ms, and 1 s without needing other device activity. If all three retries fail, the adapter resets the radio. It also resets the radio if the controller accepts a disconnect and later reports that it failed on a live link. The adapter drops excess scan reports early to leave queue space for input and connection events. If a required event still has no room after waiting up to 100 ms, the adapter triggers one radio reset. A radio reset closes all links. The adapter recovers automatically as soon as NimBLE syncs, even after a delay. Saved reconnections resume after bonds are restored. Retry state lives in RAM.

When a device asks for a timing change:

- While the adapter is lengthening the only link, it rejects timing-change requests.
- If the requested range includes the link's current interval, the adapter keeps that interval.
- Otherwise, among 7.5 ms, 15 ms, and 30 ms, the adapter picks the interval that falls within the requested range, fits the same limits as a new link, and is closest to the link's current interval. If none fits, it rejects the request.
- An accepted request keeps the device's requested latency and supervision timeout.

The controller refuses timing changes on a 7.5 ms link while another link is open, even if the request changes only latency. After a timing change on any link, a link that opens later at 15 ms may be served on only every other connection event, so its input reports arrive in pairs about 30 ms apart. This does not affect links that open at 7.5 ms or 30 ms.

## Errors

Every failure across commands, adapter status, devices, record reads, scans, pairing, integrations, settings, and outputs uses the structured `Error { code, reason, outcome, related }` message (scopes remain separate; integration/setting errors never become device errors). Error codes are defined in [`proto/serial/v1/cordial.proto`](../../proto/serial/v1/cordial.proto).

### Error Reasons

| Reason | Context |
| --- | --- |
| `UNKNOWN` | No additional context. |
| `ENABLED_DEVICES` | Enabled-device admission (`DEVICES` allowance). |
| `CONNECTIONS` | Connection slot admission (`CONNECTIONS` allowance). |
| `SCAN_CANDIDATES` | Candidate retention or ID allocation. |
| `STORAGE` | Persistent storage read, write, or space allocation. |
| `PROFILE_MEMORY` | Individual profile size or shared loaded-profile RAM budget. |
| `RADIO` | Bluetooth radio initialization or operation. |
| `OUTPUT_BACKEND` | Selected USB output backend. |
| `INPUT_LAYOUT` | Device HID layout for requested translation. |

### Error Outcomes

| Outcome | Evidence |
| --- | --- |
| `UNSPECIFIED` | No outcome evidence supplied (also how unknown enum values decode). |
| `UNKNOWN` | Adapter explicitly cannot determine whether effects occurred. |
| `NO_EFFECT` | Confirmed that no effects or results occurred in the documented scope. |
| `PARTIAL` | Some effects/results confirmed; remaining effects are not confirmed absent. |
| `COMPLETE` | Intended effects/results confirmed despite a later failure (such as cleanup). |

Key error invariants:

- An error code alone never implies an outcome or authorizes retries; conversions preserve the entire `Error` tree recursively.
- `related` holds secondary failures in their own scope without replacing the primary failure or outcome.
- Error lists (including `related`) sort lexicographically by `(code, reason, outcome, related)` with shorter prefixes first, deduplicating only identical complete error trees.
- An unresolved flash write reports `STORAGE_FAILED` (`STORAGE`, `UNKNOWN`) and keeps storage unready across radio recovery until resolved or restarted. `STORAGE_FULL` does not make storage unready.
- After a lost response or reconnect, clients inspect current state rather than automatically retrying mutations, pairing, or unpairing.

### Condition Errors

- **USB capacity**: `USB_REQUIRED_CAPACITY_EXCEEDED` (omitted candidate with priority `< 0xC0`; prominent warning and tray badge) and `USB_RESERVED_CAPACITY_EXCEEDED` (omitted candidate in `0xC0..0xDF`; subtle indicator) are reported independently in `Status.errors` after allocation without rejecting valid saved preferences.
- **Profile memory**: `PROFILE_MEMORY_LOW` triggers at >= 85% of a nonzero budget; `PROFILE_MEMORY_EXCEEDED` and `PROFILE_LOAD_FAILED` appear in `Device.errors` when a connected device's layers fail to load.
- **Async device failures**: Immediate `ConnectDevice` refusals return `Response.error`; post-acceptance connection failures and post-disconnect unpair failures appear in `Device.errors`.

## Client Pre-Checks

Clients prevent predictable refusals before sending; firmware still validates every request and returns an error if client state was stale.

| Firmware Refusal | Client Pre-Check |
| --- | --- |
| `NO_CAPACITY(ENABLED_DEVICES)` | Nonresident device left enabled and unblocked on an enabled transport when active devices on that transport reach `DEVICES.limit` |
| `NO_CAPACITY(STORAGE)` on pairing | `ERROR_CODE_STORAGE_FULL` in `Status.errors` |
| `BUSY` on second pairing | Latest pairing step is not `done` or `error` |
| `NO_PROMPT` on prompt answer | Latest pairing step is `enter_code` or `confirm_code` |
| `DISABLED` / `BLOCKED` on connect | `Device.enabled`, `Device.blocked`, `Device.inactive` |
| `BAD_ARGS` on empty scan | Request lists at least one transport |
| `UNSUPPORTED` on transport | `Status.transports` and `TransportSupport.enabled` |
| `NOT_READY` | `Status.ready` |
| `NOT_CONNECTED` | `Device.state` |
| `BAD_ARGS` on setting value | Field's advertised range or choices |
| `UNKNOWN_COMMAND` / `UNSUPPORTED` on profiles | Presence of `Status.profile_support` |
| `BAD_ARGS` on profile rule | `ProfileSupport.ranges` (kind, usage, collection) and `OUTPUTS.limit` |
| `NO_CAPACITY(PROFILE_MEMORY)` | No client check (evaluated by firmware) |
| `BAD_ARGS` on layer count | `ProfileSupport.resources[LAYERS].limit` |
| `BAD_ARGS` on enabled interface without profile | Resulting `enabled` and `profile` per interface |
| `UNSUPPORTED` on conflicting interfaces | `ConfigurationInterfaceSupport.conflicts` |
| `IN_USE` on `DeleteProfile` | Every interface's `profile` and every device's `profiles` |
| `BAD_ARGS` on adapter or profile name | Nonempty (or `""` reset for adapter), `<= 64` UTF-8 bytes, no control chars |
