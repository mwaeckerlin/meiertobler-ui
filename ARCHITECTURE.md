# Architecture of meiertobler-ui

Reader: the developer and the operator of meiertobler-ui. The structure follows arc42.

## 1. Introduction and Goals

meiertobler-ui gives the owner of a Meier Tobler SmartGuard 2.0 a web interface for every datapoint of its local API, reading and writing, with graphs of the history. The user story is the first section of [FEATURES.md](FEATURES.md).

| Goal | Measure |
| --- | --- |
| Complete | every datapoint and endpoint of the manufacturer document is read, every writable one written |
| Validated writes | every write passes catalogue validation, user confirmation and device read-back |
| Gentle on the device | one request at a time with a minimum gap |
| Honest messages | an unreachable device, a timeout, a certificate mismatch, a refused login and a refused value each have their own message |

## 2. Architecture Constraints

- The product uses Rust: an Axum backend and a Leptos frontend compiled to client-side WebAssembly. Chart components draw SVG; the state timeline uses HTML and CSS.
- The image starts from `mwaeckerlin/scratch`, runs unprivileged on port 8080 and contains neither shell nor Node.js nor Python.
- The device accepts HTTPS with TLS 1.3 and plain HTTP. The client sends Basic Auth credentials; the measured controller also serves datapoints over HTTP without a login. Its certificate comes from a private CA and names the device only in its common name.
- The device keeps no history; the recorder stores it in PostgreSQL or MariaDB/MySQL with the same SQL for both.

## 3. Context and Scope

![Context](context.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml context
left to right direction
actor "Owner" as owner
node "Home network" {
  rectangle "Reverse proxy\n(TLS)" as proxy
  rectangle "meiertobler-ui" as ui
  database "PostgreSQL or\nMariaDB/MySQL" as db
  rectangle "Authentik\n(optional)" as idp
}
rectangle "Meier Tobler\nSmartGuard 2.0" as device
node "development/coder" {
  rectangle "Prometheus" as prom
  rectangle "Alertmanager" as am
  rectangle "Grafana" as graf
}
cloud "Telegram" as tg
owner --> proxy : HTTPS, browser
owner --> idp : sign-in
proxy --> ui : HTTP 8080
ui --> idp : OpenID Connect
ui --> device : HTTPS TLS 1.3,\nBasic Auth
ui --> db : history
prom --> ui : GET /metrics,\nport 8619, bearer token
prom --> am : firing and\nresolved alerts
am --> tg : messages
graf --> prom : queries
@enduml
```

</details>

The browser talks only to meiertobler-ui and, for an OpenID Connect sign-in, to the identity provider. meiertobler-ui uses the session's SmartGuard login for device requests. OpenID Connect sessions use the service's SmartGuard credentials from its two secret files. The recorder uses that configured login or, without it, credentials adopted from the first successful SmartGuard sign-in.

The second port with `/metrics` exists only while `METRICS_PORT` is set. meiertobler-ui neither sends alarms nor calls Prometheus.

## 4. Solution Strategy

- **One catalogue** (`crates/catalogue/datapoints.json`, from the manufacturer document) drives the pages, the validation of writes, the interpretation of answers, the series of the graphs and the fake device.
- **The backend is the only client of the device.** It accepts only units and datapoints of the catalogue, validates before it sends, and turns every failure into a code with parameters.
- **Sessions without separate local accounts.** The SmartGuard checks the login, and the backend keeps the credentials in memory. An `HttpOnly; SameSite=Strict` cookie holds a random session ID; it also carries `Secure` unless `SESSION_COOKIE_SECURE=false`. Every POST after login carries the session's CSRF token. Login has no session or token and accepts only `application/json`; a foreign form cannot send that content type without a CORS preflight, which this service refuses. With OpenID Connect, the identity provider checks the user and the service uses its own SmartGuard login.
- **History by sampling.** The recorder reads graph datapoints at its configured interval, stores changes and keepalive readings, and computes time-weighted 15-minute aggregates from the values held between recordings.
- **Reusable browser interface.** The crate `ui-kit` contains styles, header, display levels, configurable overview, charts, help popovers and value fields. meiertobler-ui, its only consumer, provides its own pages, cards and dictionaries. Other applications can use the same components.
- **A level is a view.** The display level decides what the browser shows and which editors it offers; the backend checks writes and settings as before and never the level.

## 5. Building Block View

![Building blocks](building-blocks.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml building-blocks
package "meiertobler-ui (one binary)" {
  [frontend\nLeptos, WebAssembly] as frontend
  [app\nroutes, sessions, CSRF, view] as app
  [device\nqueue, timeout, errors] as device
  [trust\nfingerprint or none] as trust
  [recorder\nsampling, SQL] as recorder
  [metrics\nsnapshot, token, exposition] as metrics
  [catalogue\ndatapoints, validation] as catalogue
  [i18n\nde, fr, it, en] as i18n
}
package "lib-rust" {
  [mrw-ui\nheader, overview, charts, levels] as uikit
}
frontend --> app : JSON over HTTP
frontend .right.> uikit
frontend ..> catalogue
frontend ..> i18n
app --> device
app ..> catalogue
app --> recorder : view, settings
recorder --> device
recorder --> metrics : round
device --> trust
@enduml
```

</details>

| Block | Responsibility |
| --- | --- |
| `crates/catalogue` | parses the catalogue; unit addressing; `validate` before a write; `interpret` of an answer into a value, a missing sensor or an invalid answer; the series of the graphs |
| `crates/server/src/app.rs` | HTTP routes, login, sessions, CSRF, the discovery of the parts in use, security headers, the embedded frontend |
| `crates/server/src/device.rs` | the HTTPS client: one request at a time, minimum gap, timeout, classification of every failure |
| `crates/server/src/trust.rs` | certificate check by fingerprint, or none without a fingerprint |
| `crates/server/src/oidc.rs` | Imports OpenID Connect from `lib-rust`. The library handles discovery, PKCE, state, nonce, token exchange and ID token verification |
| `crates/server/src/recorder.rs` | sampling rounds, settings rounds, schema creation, raw samples, aggregation and retention, the history query, the settings history, the change log, the stored values of the settings dialog and encrypted recorder credentials |
| `crates/server/src/vault.rs` | encrypting and decrypting the recorder password with a separate key in the data directory |
| `crates/server/src/metrics.rs` | the router of the metrics port and its bearer token check, the snapshot of the last recorder round with the failure and defrost counters, the mapping of catalogue datapoints to metric families, the text exposition |
| `crates/server/src/operating.rs` | the operating settings of the dialog: their variables, defaults and checks, the order dialog, variable, default, and `apply_changes`, the check of several changes together |
| `crates/server/src/settings_api.rs` | `POST /api/settings`: one save of the settings page, the operating settings, the energy settings and the view, checked together, stored in one transaction with one change log entry; `POST /api/operating` and `POST /api/energy/settings` save through it |
| `crates/catalogue/src/energy.rs` | shared calculations without I/O: Swiss local time, settings validation, estimated quarter-hour energy by consumer with one consumer per circuit, retained historical consumer codes, VAT and cost reports with projected energy |
| `crates/catalogue/src/projection.rs` | the projection models per heat pump consumer: degree hours, weekly and daily profiles, mean power, their residual spread, and the embedded MeteoSwiss climate normals |
| `crates/catalogue/src/tariffs.rs` | embedded 2026 supplier sheets, product/profile choices, template application, condition bindings and display-caption identities |
| `crates/server/src/recorder/energy_store.rs` | energy and settings storage, background calculation, reassignment, the one-time recalculation after a calculation change, reports from stored buckets and raw samples with the fit buckets, hourly outdoor temperatures and circuits of the projection |
| `crates/server/src/energy_api.rs` | `GET`/`POST /api/energy/settings` with the `consumers` a fixed fee share may name, and `GET /api/energy/report` with the enabled circuits of the recorder, per local days or with `until` for the 24 hours up to that time |
| `crates/server/src/view_api.rs` | `GET`/`POST /api/view`: the display level and the overview of the signed-in user, and the threshold `CHART_TOGETHER_THRESHOLD` for the charts |
| `crates/server/src/recorder/view_store.rs` | the table `user_view`: one row per sign-in identity, keyed by its SHA-256 |
| `crates/server/src/export.rs` | Data selection, capture, snapshot, privacy and JSON/CSV generation. The export job API prepares attachments asynchronously and reports progress to System. Direct clients retain the streaming API. |
| `crates/catalogue/src/levels.rs`, `levels.json` | the level from which a writable datapoint is changed: user setpoints from «Einsteiger», specialist parameters at «Profi», every other writable datapoint from «Standard» |
| `crates/frontend` | the pages, the cards of the overview, the status of the header, the datapoint editors, the error messages; it connects the dictionaries and the stored view to `ui-kit` |
| `mrw-ui` and `mrw-assets` in `lib-rust` | reusable browser components, stylesheet and tokens: header with status and account menu, SVG icons (`icons`), display levels, overview board, line, bar, scatter, state and stacked charts, help popovers and value fields; its [README](https://github.com/mwaeckerlin/lib-rust/tree/v0.1.9/crates/mrw-ui) documents setup, the text keys `ui.*` and public items. The header remeasures `wide` and `compact` when the window or header changes size, navigation labels or current-page markers change, or the user, status, language or display level changes. A `MutationObserver` watches the navigation list and a `ResizeObserver` watches the header. The two-row `tight` layout is the fallback when neither one-row layout fits. |
| `crates/i18n` | German, French, Italian and English texts, datapoint names, option labels and datapoint help |
| `crates/fake` | the SmartGuard of the tests |

## 6. Runtime View

### 6.1 Datapoint Write

![Write](write.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml write
actor User
participant "frontend" as f
participant "app" as a
participant "device queue" as d
participant "SmartGuard" as s
User -> f : value, Save
f -> f : validate
User -> f : Confirm
f -> a : POST /api/units/1/1/datapoints/5201\nx-csrf-token
a -> a : session, CSRF, validate
a -> d : POST {"value": 21.5}
d -> s : POST …/1/1/datapoints/5201
s --> d : 200
a -> d : GET (read-back)
d -> s : GET …/1/1/datapoints/5201
s --> d : {"value": 21.5}
a --> f : written, reading, confirmed
f --> User : Saved. The SmartGuard now reports: 21.5 °C
@enduml
```

</details>

A 401 of the device ends the session; a refused status answers `value_refused` and the old value stays. With a database, the write holds the settings lock of the store from before the POST until its entry is in the change log, so a settings round of the recorder never reads between them:

1. A GET reads the current value, and `observe_setting` logs a change made elsewhere since the last round first; a failed GET is logged on the server and the write goes on, a 401 ends the session.
2. The POST writes, a GET reads back.
3. `record_write` logs the write with its `Actor`, the displayed name and the identity of the sign-in (`device:<username>` or `oidc:<subject>` in `actor_identity`), and its outcome: `confirmed` with the written value, `differs` with the value the device reports and the value sent in `requested_reading`, `readback_failed` with the value sent. The logged value becomes the newest row of `settings_history`, and the next round finds it unchanged.

If a database operation fails, the response sets `change_log_failed` and the server log records the cause. A service running without a database sets `change_log_unavailable`. The editor shows the audit warning alongside the value or the result of the read-back.

The settings lock applies within one process. Run one service instance per database; two instances could log the same change twice or classify it as external.

### 6.2 OpenID Connect

Log in opens `<base>auth/login`. The service reads the issuer's discovery document and signing keys, cached for an hour. It keeps state, nonce and PKCE verifier in memory for 10 minutes, sets the `oidc_flow` cookie with `SameSite=Lax` so it survives the provider's return, and redirects the browser to the authorization endpoint.

`<base>auth/callback` accepts only the state associated with that browser's cookie. It exchanges the code using the client secret and verifier, then checks the ID token's issuer, audience, expiry, nonce and signature. `OIDC_REQUIRED_GROUP` adds a check of the `groups` claim. The service reads the SmartGuard identity with its own device credentials and creates a session. Its response page navigates to `<base>` from the service's own origin, which sends the `SameSite=Strict` session cookie; a redirect chain from the provider would omit it. A refusal redirects to `<base>?login_error=<code>`, and the login page explains that code.

### 6.3 Recorder round

Database startup depends on configured database access, independently of a recorder login. The `MYSQL_*` or `POSTGRES_*` settings name the connection. With neither a configured secret-file login nor usable stored credentials, the recorder waits for a successful SmartGuard sign-in. Adoption stores the username and encrypted password transactionally and records one change with the old and new username and the password as a secret item, without a value. A configured secret-file login takes precedence.

The encryption key is created in `DATA_DIR/recorder.key` separately from the database. Restart loads the stored credentials with that key. Recorder credentials are separate from browser sessions: logout removes only the session, session expiry removes it from the session map, and a refused interface sign-in returns before `adopt_recorder_login` runs. These events leave usable recorder credentials and recording unchanged. A SmartGuard 401 pauses a stored login; the next successful SmartGuard sign-in replaces it. Clear removes it from the database and shared recorder state, records the same kind of change and wakes the recorder. A round already using the credentials may finish; afterwards, the recorder waits for the next successful SmartGuard sign-in. The request requires a session, CSRF token and permission to configure settings. Database retention maintenance continues while no usable recording credentials are available.

The recorder-login API also returns `state: unavailable` with a reason code when key storage is unusable or credential persistence failed. The key-storage reasons are `directory_missing`, `not_writable`, `key_invalid` and `key_unreadable`; `login_not_stored` identifies a database save failure. The UI maps these codes to localized operator instructions without returning the password. Key storage is opened during application construction, so correcting that storage requires restarting the service. A valid vault that cannot decrypt the stored password retains the existing recovery through a later successful sign-in.

`RECORDER_INTERVAL` schedules reads. `insert_changed` stores each series on its first successful round, a change including a transition to or from a missing value, and the keepalive decision. `Timing::stores` includes the actual spacing of the last two rounds, so the decision can precede the keepalive deadline; a read interval longer than the keepalive remains valid. A timing change forces the next successful round to store all series. `recorder_timing` persists interval and keepalive changes; startup loads those records and the last saved value of each series. Before the first timing record, legacy samples use the interval supplied at upgrade with keepalive equal to that interval; the service does not recover unknown past configuration.

The recorder refreshes the device identity, discovered units, versions and active datapoints at that interval. A separate worker does the same for distinct device logins of active sessions when the recorder is not using those credentials. That worker checks the sessions without renewing them. At `SETTINGS_INTERVAL`, the server also collects the catalogue addresses reachable from the System page for inactive parts and other heat-pump models. Those requests use the same serial transport and leave time for active datapoint reads and writes.

The device cache keeps observations by credentials and device serial. Its lock is separate from the network lock. Browser GETs copy the cached state and therefore return while a device request waits for a response. A request before the first observation receives `device_data_pending`. A transport failure keeps the last value with its actual timestamp. A refusal and a changed device serial invalidate the affected observations. WebSocket messages follow the credential scope, and a recorder round is published after its database write succeeds. When the browser verifies its session, it can display persisted readings and preferences under the opaque scope returned by `/api/session` while it requests the server's latest observations.

For a datapoint supplied by a recorder round, the browser prefers a confirmed server snapshot with a later observation time. The displayed reading and its editor use that same value.

`Timings::held_until` holds a value to its next sample when their distance is at most the applicable interval plus keepalive. An open sample is provisional within that allowance. Once the next sample or current time exceeds it, only the sample's own interval remains covered. Missing values hold no known value. History reconstructs held points for short ranges; `buckets` weights averages by covered seconds, retaining minimum and maximum. Its sample count counts stored known values, so a bucket held into from an earlier sample can have a value with a count of zero.

Chart history marks an interruption before reducing a series to its point limit. The response sets `explicit_gaps` when it supplies these boundaries. Each newly aggregated quarter stores coverage in `history_aggregate.coverage_runs`. A partially covered quarter records the start, end, minimum, time-weighted average and maximum of each continuous stretch. An empty list with a numeric quarter average means full coverage. An empty list with a missing average means no usable readings. A null list identifies an older row without this detail. Reported quarter totals and energy calculations continue to use the original quarter statistics.

The recorder checks hourly maintenance at the start of an actual round; a long interval can delay that check. Maintenance finalizes only aggregate buckets before `Timings::open_from(now)`. Retention deletes raw samples, aggregates, settings history and change entries only when their respective limits are set. The energy finalization and deletion ordering is described below.

When the `SETTINGS_INTERVAL` check is due, after a sampling round, the recorder reads every writable datapoint of the controller and of the parts in use, one at a time under the settings lock, and hands each value to `observe_setting`:

| Stored newest row | Read value | Result |
| --- | --- | --- |
| none | any | first row (`since` = `seen` = read time), no change |
| newer than the read | any | dropped: a write through the tool stored a newer value meanwhile |
| same value | equal (numbers within 1e-6) | `seen` moves to the read time |
| other value | differs | new row, and a change `outside` between the old row's `seen` and the read time |

A missing or invalid answer is no value of a setting and is skipped.

### 6.4 Settings dialog

`operating::resolve` applies saved dialog values before environment variables and defaults. `operating::parse` checks the bounds in `operating::FIELDS`, listed in the README; startup uses the same checks for environment values. `Kind::Limit` parses an empty session limit as `None`; both session limits default to no limit. `resolve` rejects a `SESSION_MAX_AGE` below `SESSION_IDLE_TIMEOUT` only when both are set. An `OperatingError` carries the setting, reason and bounds. The API returns `setting_<reason>` and those parameters for translation. Startup reads `operating_settings` and ignores an invalid saved override.

`OperatingPage` keeps shared operating fields, reset flags and `EnergyForm` in one draft. Its single form submits `operating`, `energy` and `energy_version` to `POST /api/settings`. A reset sends `null` for the operating override. The endpoint also accepts a `view` part for clients that send a combined update. Personal controls use a separate profile write. Language is stored in the browser as soon as it is selected. `settings_api::save` handles the shared transaction as follows.

1. Check each requested part: operating changes require the enabled settings dialog and a database; energy and view changes require a database. Operating and energy changes also require `may_configure`. A failed permission or availability check refuses the complete request.
2. Hold `Store::local_lock` and the energy lock separately from the device-write `settings_lock`. Validate operating values and environment configuration with `operating::apply_changes`, the energy document with `energy_api::checked`/`energy::validate_all`, and the view with `view_api::checked`. Collect validation errors and return 400 `settings_refused` with `{code, message, params}` entries in `params.errors` before any write. A supplied `energy_version` identifies the loaded energy settings; a mismatch returns 409 `settings_conflict`.

   The frontend loads the newer settings without changing its draft. The conflict panel requires an explicit draft/stored choice for every conflict. `catalogue::energy::merge` matches periods by `valid_from` and other lists by position, combining independent edits and preserving independent additions/removals. A whole-list or whole-period conflict displays the relevant `energy::diff` entries for both sides. For a whole `fee_allocation` conflict, `compared_place` also includes differing `fee_share/<consumer>` entries. An omitted share displays as 0 on a side that uses fixed shares; absence on another allocation mode retains its separate label. Selecting a side replaces the entire list, period or allocation. Applying updates the draft and baseline; a subsequent Save persists them. A failed merge preserves the draft, while Cancel loads the newer stored values.

   `EnergyForm::take_over` first rejects invalid numeric input through `on_unreadable`, then recomputes conflicts from the current draft. If the conflicts changed or any conflict lacks a choice, `list_conflicts` updates the panel and applies nothing. It retains a choice only when the field path and both values are unchanged. Successful application invokes `on_applied` to clear the save refusal and field marks.

   Before a save or applying conflict choices, `unreadable_numbers` identifies invalid numeric input. The frontend preserves the entered text, marks its field and reports `error.energy_not_number`; an empty required field uses `error.energy_number_missing`. The draft stores invalid input as a quiet NaN whose payload identifies its entry in `TYPED`, so the text follows its value when a period is re-dated or an earlier line is added or removed. An empty optional numeric field is `None`. `period_key` identifies a period as `period/<valid_from>`, or `period/#<n>` until its date is valid. Turning «Doppeltarif» off replaces an invalid low price with the stored low price, the valid normal price as fallback, or zero if neither is available.
3. Build `SettingItem` entries for each changed operating override and its effective old/new values, each energy `diff` with complete values, a changed display level, and a changed overview arrangement. An absent stored level means `standard`. `chosen_layout` excludes automatic bookkeeping (`version`, `visits`, `known`, `chosen`), F7 chart switches (`series_off`, `series_on`, `single`, `references`) and empty fields when detecting an arrangement change.
4. `Store::save_settings` writes operating overrides, energy documents and the user's view in one transaction. If at least one item needs logging, it inserts one `change_log` row under `settings` with the complete JSON item list. Updates limited to automatic view bookkeeping save the view without a log row.
5. After commit, update the effective energy settings in memory, apply operating values through `apply_dialog`, and call `energy_api::after_change` when the energy assignment changed.

`POST /api/operating` (`{name, value}` or `{values}`), `POST /api/energy/settings` and `POST /api/view` delegate to the same save function. A single validation refusal retains its specific error code. Both `GET /api/changes` and `GET /api/changes/latest` pass their entries through `visible_to`, which masks another user's overview layout items as changed-only items. The paginated endpoint also returns `local_units` for scope filtering. Language is never sent to the service. Personal choices apply immediately. The client serializes profile writes and combines waiting changes for the same sign-in. Access controls for shared values are independent of the right to edit a personal profile. After a failed read of the stored view the page applies a chosen level on the page only and sends no view, so the stored view is never replaced by the default. After a save the charts take the threshold `CHART_TOGETHER_THRESHOLD` of the answer of `GET /api/operating` (`userview::set_together_k`). Every request of the page ends without effect when the session changed meanwhile (`state::generation`).

`migrate` adds missing nullable `change_log` columns: `username_encoding`, `actor_identity` for the JSON-encoded sign-in identity, and `items` for the complete list of changed settings. The item column uses `MEDIUMTEXT` on MySQL and MariaDB and `TEXT` on PostgreSQL. Each `SettingItem` has `part` (`service`, `energy` or `view`), `setting`, `old`, `new` and `secret`; secret items omit both values. The response derives `scope` from the unit, `actor` from the username or `<external>`, and `sign_in` and `subject` from `actor_identity`. Historical rows with NULL new columns retain their earlier decoding. `GET /api/changes` filters by `unit`, `datapoint`, `scope` and `origin` and returns the origins present in the log.

The device client uses the new timeout and gap on its next request. A request waiting out the gap at the front of the queue holds the device lock; changing the gap wakes it to apply the new duration. `Sessions::touch` counts every authenticated request as activity, including automatic reads. Sessions use new optional timeouts on their next request; `expired` checks only limits that are set. `operating_changed` wakes the recorder to apply the current interval. With `SETTINGS_DIALOG=false` or without a store, `apply_dialog` ignores saved dialog values and the API refuses changes.

### 6.5 Energy costs

The documented catalogue has no energy counter. `catalogue::energy::compute` estimates energy by integrating each heat pump's recorded electrical power 1049. It uses the persisted `Timings` and their hold and gap rules; missing values contribute nothing. Held stretches are split at 15-minute UTC boundaries. Whole-kilowatt readings, sample holding and assignment rules limit the estimate.

Each circuit unit 1/1 to 1/3 is a consumer, `circuit_1_1` to `circuit_1_3`. `assign` uses documented status 1154 on models 1004 and 1008: 2 matches circuit state 5003 = 1 (heating), 5 matches 5003 = 2 (cooling), 4 identifies hot water, and 3 remains `heating` without a circuit identity. Other states are `other`. During defrosting (10), the stored transition into the contiguous held run supplies its preceding assignment while `t−start ≤ 3600s`; `assignment_changes` switches at `start+3601s`. The same transition bounds dense and change-only storage. Status, circuit-state and hot-water changes split held power at their change and hold-end times. Without the documented status, held hot-water temperatures at `t−300s` and `t+300s` estimate the rise over 600s. Tank 3/1 datapoint 1001 takes precedence when recorded; otherwise the heat pump’s 1021 is used. Missing held temperatures establish no rise. If the rise meets the threshold and a valid on-period for the tank’s immersion heater (3/1/4191) overlaps the temperature comparison, the heat pump amount goes to `other`. A documented heat pump status still takes precedence. Panasonic 1007 mode 1114 has no enum mapping in this calculation.

`Plan::circuits` includes enabled circuits and circuits whose configuration could not be read. `possible_circuits` excludes a circuit with a known state inconsistent with the operating purpose. `energy::circuit_weights` allocates electricity to the remaining circuits. For heating it uses supply minus return temperature, and for cooling it uses return minus supply. If all candidates have valid temperatures and circuit flow rates, weights are proportional to flow times temperature difference. Without complete flow readings, the temperature differences provide weights under an equal-flow assumption.

For heating without usable temperature differences, the recorder can weight circuits by their relative supply-temperature fall during earlier heating pauses. A pause must last at least ten minutes, end with the resumption of operation, and include valid readings on the compared branches. A circuit needs at least two actual temperature samples separated by at least half the pause. The algorithm takes the median of the usable pairwise rates in K/h. It averages normalised shares from at most 20 comparable pauses ending by the interval being allocated, with a half-life of three pauses. A gap or a recorded hot-water rise can disqualify a pause. One qualifying pause with a positive combined fall is sufficient. If no comparison produces weights, the eligible circuits receive equal shares. `energy_pause` stores each pause’s end and rates. A report can use a pause only after it ends.

The report detail reads circuit state 5003 via `GET /api/history` with `whole_intervals=true`. This option makes `to` exclusive. The server excludes stored aggregates that cross either boundary before thinning. The response lists keys with incomplete coverage in `incomplete`.

Before discovery, recorder startup treats every documented circuit as unresolved, so login-free maintenance cannot infer an exclusive consumer from an empty topology. A successful discovery precedes upgrade and maintenance; failed discovery still permits maintenance with unresolved topology. Each calculation plan snapshots its topology for all chunks. A changed normalized topology increments the energy generation and clears the fit cache; an unchanged topology preserves it.

`Assignment::pool_circuit` is retained only for reading and preserving historical settings. It has no calculation effect. Physical datapoint 5804 remains in the catalogue and recorder; energy assignment does not infer use from sensor presence.

Heater states 3191 and 4191 contribute on-time; reports multiply it by configured constant power.

`energy_quarter (bucket, consumer, amount, covered)` stores kWh for heat pump consumers and on-hours for immersion heaters. For each bucket, heat pump coverage is the minimum number of covered seconds among the power series present in that computation. A heat pump consumer gets a row when it has nonzero energy; `other` also carries a zero-energy row when coverage is positive. Heater rows carry their own coverage. A report derives its displayed coverage from heat pump rows and caps it at elapsed time; it is not a count of physical meter readings.

At a due maintenance, `Store::advance_energy` starts as a separate task; the sampler does not await that task. `Plan::settled` bounds the watermark to a 15-minute boundary before `Timings::open_from(now)−RISE_HALF_WINDOW`. Calculation reads the margin `2 × longest_hold + max(DEFROST_LOOKBACK, RISE_HALF_WINDOW)` around each chunk. Reports combine stored buckets before the watermark with the remaining raw tail. Stored energy has no retention deletion.

`prepare_raw_deletion` first acquires the energy lock and stores energy up to the safe settled boundary. `RawDeletion` retains that lock through the raw-deletion transaction commit, so historical reassignment cannot enter between storage and deletion. The deletion cutoff retains the longest hold and calculation margin; an occupied lock or calculation error preserves the raw rows for a later attempt. `finish_maintenance` deletes and finalizes in its transaction; MySQL and MariaDB use READ COMMITTED here. Recent aggregate buckets remain computed from raw data until they close.

A change to the temperature-rise threshold launches `recalculate_energy` in the background. It reads from the first remaining raw sample's bucket to the watermark, one chunk per transaction. A bucket retains its stored rows when the new maximum row coverage is lower than its stored maximum row coverage; buckets before the first raw sample also remain. This coverage comparison does not prove that all inputs needed for a new assignment survived. `EnergyState::lock` serializes bucket writers; `EnergyState::recalculating` counts scheduled recalculations. Heater power, tariff period and fixed fee changes apply at report time.

The meta value `energy_calculation` names the calculation the stored buckets come from; Revision 4 removed shares inferred from temperatures and house/pool labels. Revision 5 handled conflicting circuit states when generator mode was unavailable. Revision 6 stored the possible circuits for shared intervals. Revision 7 stores the interval shares and the rates from completed pauses. After the recorder’s first successful discovery, a separate task runs `Store::upgrade_energy`: where the stored version is lower or absent and `energy_quarter` holds buckets, it runs `recalculate_energy` once under the `recalculating` counter and records the version only after it succeeded. Without buckets it records only the version. A failure is logged and set as the recorder's database error; the next start tries again. Buckets whose raw samples are gone keep their `heating` and `cooling` rows.

`energy::report_projected` adds the projection to a report; `energy::report` keeps its signature and projects nothing. `Store::energy_report` builds the `projection::Context`:

- `fit`: the stored buckets from `now − FIT_DAYS` (365 days, on a quarter-hour boundary) to the watermark, and the buckets computed from raw samples after it; one pass serves the fit and the report range. Before the first hourly run nothing is stored, and the fit holds only the fresh buckets of the report range.
- `outdoor`: the hourly means of `controller/1115`, the mean of the quarter hours with a value as `quarter_points` reads them: aggregates up to `aggregated_until`, raw samples after it. It covers the fit window and the report range; overlapping ranges are read together.

The report uses the operating states of the enabled circuits and the electrical energy recorded for each interval. It records the set of possible circuits when the observations leave several candidates. Those intervals contribute once to the overall total.


`EnergyState::fit` caches one `FitData` entry: the stored fit buckets and their hourly outdoor temperatures, keyed by `EnergyState::generation` (counted up by every bucket write), the watermark `energy_until` and the `Assignment`. A request with the same key reuses it; otherwise `fit_data` reads them again. Each request adds the fresh buckets after the watermark and the outdoor temperatures from the watermark to now and of the report range before the fit window, and fits the models again in memory.
- `circuits`: the circuits of the recorder's last discovery (`energy_api::enabled_circuits`) and every circuit with a stored 5003 sample; each stands in `Report.consumers`.

The energy store supplies recorded operating states, temperatures and circuit settings. `projection::models` fits each consumer’s recorded electricity over the covered hours. Building circuits first fit separate heating and cooling slopes using the targets and limits in effect during those hours. When a seasonal fit is unavailable, circuit models use the applicable degree-hour or mean-power model. The default outdoor thresholds are 15°C for heating and 24°C for cooling, with default room targets of 18°C and 21°C. Pools and hot water first try weekly or daily profiles, then mean power. A profile requires observations in all 168 weekly or all 24 daily slots. Immersion heaters and legacy pool assignments have no projection. Hours containing nonzero legacy pool rows stay in the report and are excluded from fitting. Covered hours without a row contribute zero for that consumer. `Context::temperature` uses the observed hourly mean or the selected MeteoSwiss station’s 1991–2020 climate normals. The hourly normals use the local month and hour. The source is `climate-reports-normtables_tre200m0_1991-2020_en.txt` from the MeteoSwiss normal values dataset. The service reads these normals from its embedded catalogue.

`costs` walks the selected interval by quarter hour. It distinguishes gaps in elapsed time from future seconds and asks the model for each contribution. Where the input applies to future time only, it leaves the estimated historical gap at the baseline. The result is added to `ConsumerCost::projected_kwh`. `tariff_at` gives the period in force, before the first period that period with `assumed`, and `None` only without any period. With a tariff the kWh cost `Tariff::price(high)` of that quarter hour in `projected_chf`; without one they go to `projected_untariffed_kwh`, and the row and the total get `partial=true`, so a missing price never reads as a cost of 0. A zero or negative price is a price and leaves the costs complete. `ReportRow` and the total carry `projected_seconds`, `forecast_seconds`, `projected_kwh`, `projected_chf`, `projected_untariffed_kwh`, `projected_fees_unallocated_chf` and `assumed`; `Report::assumed_from` names the first period's date where a row before it carries energy or costs. The projected energy joins the day energy that allocates fixed fees; the fees up to now are costs, those after now projected costs. `Report::projection` holds `share` (projected over elapsed seconds), `methods` by consumer code, `normals_share` (projected and forecast seconds on a normal, counted while a degree-hour model projects) and the model-based estimate ranges `range_kwh` and `range_chf`: ± 1.96 × √(Σ σ² × projected hours) around measured plus projected energy, present only when every projecting model has σ, the kWh lower bound at least the measured total. `range_chf` is the CHF estimate plus the lowest and the highest of `d × p` for `d` in {−min(margin, projected kWh), +margin} and `p` the lowest and highest price per kWh of the priced projected quarter hours, so zero and negative prices keep the bounds ordered; without a priced projected quarter hour it is `None`.

For future hours the selected operating mode can restrict heating or cooling, and the current settings or scenario inputs provide the temperature targets and outdoor limits. Pool circuits use their measured load profile. They use a change in pool water temperature only if measured outdoor temperatures and the stored pool target support a fit. Hot water uses its own recorded electricity profile. Its scenario scales future demand with the requested temperature rise above the entered inlet temperature and, for a known air-source heat pump, the relative change in temperature lift.

The page shows the summary table and two charts. Chart tables distinguish recorded and projected amounts. Input changes under «Kostenanpassung» recalculate the report through the scenario parameter. Sending a device setting is a separate action using the validated write endpoint.

`report_window` groups the interval from `start` to `end` into clock-hour rows. Its first and last rows can be partial. A quarter-hour bucket that starts before `start` belongs to the first row. `costs` projects only the part of each boundary quarter hour inside the requested interval.

`GET /api/energy/report` accepts `since` and `until` as Unix timestamps. The dashboard uses the same interval for its energy charts and recorded temperatures. The report includes the start and stops at the end, grouping by Zurich calendar days for the dashboard. An `until` on its own selects the preceding 24 hours. Requests with calendar dates (`from` and `to`) include both full days. `Store::energy_report_window` recalculates any partial quarter hour from its raw samples, so each heat pump contributes only the energy and coverage inside the selected interval.

`energy::edge` returns these rows as `Edge::Measured`, including an empty result when no energy or coverage was recorded inside that part. A stored quarter hour whose raw samples are gone becomes `Edge::Unavailable`. `energy::clip` replaces every boundary quarter hour with its recalculated rows, including empty results. An unavailable boundary contributes no measured energy or coverage; its time is projected where a model is available.

The API refuses a report ending more than `MAX_FORECAST_DAYS` (36525) after now as `energy_too_far_ahead`, because the projection walks every quarter hour up to its end. Every new field defaults when absent from an older serialized report.

`energy_settings` stores one JSON document for `options` (fee allocation and assignment) and one for each `period:<date>`. Validation limits each period to 60000 bytes, below MySQL's 65535-byte `TEXT` limit. The combined settings save (6.4) and the individual energy endpoint check the session, CSRF token, database and `may_configure`, then validate the complete document. The transaction stores the new documents and one log entry with a complete item per changed field from `diff`. `TariffPeriod::template` retains data version, city, utility, profile, product, selected options and source. `flatten` includes utility and source, so changing either also stores and logs the change; edited prices remain separate. Energy items use part `energy` and the field path as `setting`. Historical individual entries use unit `energy` and may contain shortened strings from the earlier logger.

`EnergyEditor` renders the tariff and assignment controls from `EnergyForm`; the settings page provides their Save action. `OperatingPage` places this group once at `id="energy"`, after the operating fields and outside their disabled-dialog body, so it remains available with `SETTINGS_DIALOG=false`. `EnergySettingsPage` redirects `/energy/settings` to `/settings#energy`, which all energy-settings links use. After the operating response loads, a `#energy` address scrolls the group heading into view and focuses it.

`report` groups buckets into local hours, days, months or years. Each bucket uses the tariff period valid on its local date and the applicable high tariff or low tariff price. Quarter-hour windows align tariff changes with bucket boundaries. `zurich` applies a fixed rule to every accepted year: UTC+1, or UTC+2 from the last Sunday of March at 01:00 UTC to the last Sunday of October at 01:00 UTC. It has no historical time-zone database. The change days have 23 and 25 hours under that rule.

Fixed fees accrue per local day of their month or year, including days without power data: up to now as costs, after now as projected costs. For net prices, VAT is added to price components marked taxable and to all fixed fees. `Component::vat` is `Some(true)` for taxable, `Some(false)` for exempt and `None` for unconfirmed; an absent legacy field defaults to `Some(true)`. An unconfirmed net price component is provisionally taxable and sets `Report::vat_unchecked` for an applicable tariff period in the requested date range. Gross amounts receive no further VAT addition. Fixed fees are either unallocated, split by that whole day's estimated energy, or assigned by fixed percentages. A day's fixed fees are then spread over report rows by elapsed time, so changing the reporting interval preserves their total for the same date range and instant. Energy before the first tariff period costs that period's prices, marked as assumed; energy without any tariff period has no price, and its costs are marked incomplete. `tariffs::start_at_validity` moves a 2026 period first filled from a template, still on the date the form proposed, to `VALID_FROM` (2026-01-01) where no other period starts from then up to its date. Templates preserve fixed fees and manual field values outside the replaced per-kWh draft. The condition/caption map identifies profiles by city, supplier, customer group and tariff type, and product/option bindings by canonical item name. Template selections retain canonical source names. `Component::option` identifies the source option independently of the editable component name: `set_option` removes its line when disabled and adds it only if absent when enabled. `of_option` matches only the stored option association, so a current manual line with the same editable name stays separate. `TariffPeriod::format` defaults to 0 for older periods; new periods and template application use `PERIOD_FORMAT = 2`. The editor upgrades older periods before accepting input; validation and option switching also call `upgrade`. For each chosen option, this one-time upgrade marks the last unmarked line with its original name. Unchosen options mark nothing. A previously renamed old option line remains unrecognized; prices determine no migration. `Component::by_hand` identifies the source price entered on a manual line; renaming it preserves that association. `flatten` includes both optional fields so their changes are stored and logged. Captions explain recognized names without rewriting editable inputs. Dynamic templates omit unknown energy/grid values; their four-band AIL limits are not prices. `by_hand` includes dynamic energy/grid prices and the unpriced components explicitly bound by `required` in the condition map; the three CKW municipal concession rows use `Part::Levy`. The null SIG system-services entries remain excluded because their price is carried by another line. `missing_prices` compares that required set from the saved template selection with the assigned manual lines. `Report::partial` lists missing prices and their tariff start dates; every overlapping `ReportRow` and the total receive `partial=true`. The frontend names them with a settings link and marks the table amounts as incomplete. It does not infer missing input from a numeric price: zero and negative prices remain valid. Report and row fields default to complete when absent from older serialized reports. Charts use the computed amounts without a separate partial mark. Their manual-input and tax boundaries are explained in the [manual](README.md#enter-your-tariff).

### 6.6 Metrics

With `METRICS_PORT` set, `metrics::monitored_series` preserves the complete `graphs::recorded_series` inventory and deduplicates the required monitoring inputs. The controller fault inputs 1004 to 1006 and heat pump datapoints 1024, 1026, 1028 and 1137 are already in the readable catalogue inventory where the model has them, so monitoring adds no device requests. `recorder::sample` stores them as before and hands every read to `AppState::monitor` as an `Observation` (value, missing or failed) after the device reads and before `insert_changed`; that round time is `meiertobler_last_successful_poll_timestamp_seconds`, and the time `insert_changed` succeeded is `meiertobler_recorder_last_write_timestamp_seconds`. A failed datapoint read counts in `meiertobler_poll_errors_total` by its `DeviceError` class, status 416 excluded, and an answer `interpret` reads as invalid counts `invalid_response`. The reads of the settings rounds are not counted. A failure that ends the round or the discovery (no connection, timeout, certificate, 401) also counts a failed device round and replaces the readings with `DeviceView::Failed`, whose reachability is 0 for the first three and 1 for a 401. A refused database write counts a failed database round. A transition of 1154 into 10 between two rounds counts a defrost; a heat pump without 1154 in a round, after a rediscovery of another model, loses its defrost counter. While the recorder has no login, `forget_device` drops the device state.

`GET /metrics` on the metrics port compares the SHA-256 digest of the presented bearer token with the digest of the token of `METRICS_TOKEN_FILE` in constant time; the token itself is not kept. It renders the snapshot with `metrics::exposition` and sends no device request, so the device queue and its gap stay as they are. A reading that is missing, refused or failed produces no sample, and Prometheus marks the series stale. Circuit mode, heat pump status, Smart Grid status and controller mode carry one sample per state with 0 or 1. Split counters use `graphs::counter_value`; kilowatts become watts and operating hours become seconds. Device values stand only while the recorder has a usable login.

`main` binds port 8080 and, with `METRICS_PORT`, `0.0.0.0:<METRICS_PORT>` before it starts the recorder; a bind failure ends the start with exit code 2 and names `METRICS_PORT`. Both servers stop together on SIGTERM or SIGINT. The router of the metrics port has `/metrics` only; the router of port 8080 has no metrics route, so `/metrics` and `<BASE_PATH>metrics` reach its fallback.

### 6.6 User view

A sign-in has an identity: `device:<SmartGuard username>` for the SmartGuard login and `oidc:<subject>` for OpenID Connect (`Active::identity`, from `Identity::subject` of the ID token). The identity keys the view, the displayed name does not, so a SmartGuard user and an identity-provider user of the same name keep two views.

The table `user_view (user_key, view_level, layout, changed_at)` holds one row per identity and no user name. `user_key` is the hex SHA-256 of the identity, 64 characters and the primary key; `view_level` is `beginner`, `standard` or `expert`; `layout` is the JSON of `ui_kit::view::Layout`, the changes of the overview against the default of the level; `changed_at` is the Unix time of the last save. A save deletes and inserts the row in one transaction. The view holds neither measurements nor credentials.

`GET /api/view` requires a session. It returns `stored`, `user`, `level`, `layout`, `changed_at` and `together_k`, the effective `CHART_TOGETHER_THRESHOLD`. Without a database, `stored` is false and the frontend uses browser local storage under `meiertobler-ui.view`. A stored layout that is not a JSON object is returned as `null`.

`POST /api/view` requires the session and CSRF token and accepts `level` and `layout`. It returns `view_no_database` (409) without a database, `view_bad_level` (400) for an unknown level, `view_bad_layout` (400) for a non-object layout, or `view_too_large` (413) above `MAX_LAYOUT_BYTES`. It delegates to `settings_api::save` (6.4). Explicit level or arrangement changes create a log entry; updates limited to automatic bookkeeping do not. A successful response has the same fields as `GET /api/view`. Storage must preserve the complete serialized layout.

The frontend reads the view once per sign-in (`userview::load`), hands it to `ui_kit::view::loaded` and installs its store function with `ui_kit::view::install`; sign-out calls `ui_kit::view::forget`. A choice of level and a switch of a chart series are stored at once. The arranging of the overview edits a draft; «Speichern» calls `ui_kit::view::commit`, which applies the draft only once the store answered `Ok`, so a failed save keeps the draft open. A stored key the application no longer offers, such as a card of a part the SmartGuard stopped reporting, stays stored and is ignored.

### 6.7 Data export

The browser starts an export with `POST /api/export/jobs`, follows its state with `GET /api/export/jobs` and retrieves a prepared attachment at `GET /api/export/jobs/{id}/file`. Each authenticated session owns its job. Preparation survives navigation and page reloads. The service keeps one result per session until the next export or one hour after completion or transfer. An active transfer extends retention. A service restart clears in-memory job state and releases temporary files.

`GET /api/export/check` and `GET /api/export` accept `areas=current,series,log,config` and optional `csv=1`; their POST counterparts accept the same choice as form fields. All routes require a session and no `may_configure` permission. GET requests need no CSRF token; POST requests also require the session token and reject cross-site requests before reading the body. `Selection::parse` rejects an empty selection (`export_empty_selection`), unknown area (`export_unknown_area`) or CSV without time series (`export_csv_needs_series`). The export applies the readable APIs' privacy rules: `recorder::hide_layouts` also serves `visible_to` in the change log, and `Table::own_rows` with `recorder::user_key` restricts `user_view` to the requesting identity. The check validates availability and, for database-dependent areas, opens and closes a database snapshot. It sends no device request and reserves no export slot.

**Areas.** `Table::area` assigns the time-series tables `history_raw`, `history_aggregate`, `history_meta`, `recorder_timing`, `energy_quarter`, `energy_pause` and `energy_model_topology`. `energy_pause` stores the estimated supply-water cooling rate of each circuit during a completed compressor pause, in kelvins per hour. The `energy_model_topology` export preserves any records from an earlier installation. The current recorder leaves this table empty on a fresh installation. The log area includes `settings_history` and `change_log`. The configuration area includes `operating_settings`, `energy_settings` and `user_view`. Every `recorder_login` column is `Exclude`, and that table has no area. Without a database, current readings and effective local/browser configuration remain available. Unavailable areas are listed in the header; a selection containing only database-dependent areas returns 409 `export_no_database` (A55). With a database, `dialog_in_effect` resolves the effective operating and retention settings from the snapshot's stored dialog, environment values and defaults. Without one, environment values and defaults apply.

**Current readings.** When selected, `capture_current` runs once per capture, before the export opens its database connection or transaction. It reads the existing `IDENTITY_PATH` and `VERSIONS_PATH` documents into `current.device`, discovers the controller and parts through `discover_for_export`, and captures every readable catalogue point of the controller and enabled discovered parts through the same `recorded_series` selection as the recorder. Discovery retains typed part identities, labels, enabled flags, raw configurations and local configuration errors, including disabled parts. The existing `Device` client performs GETs with the session credentials, sharing its request queue, configured minimum gap, per-request timeout and connection retry with other device reads.

System documents and point observations carry their own request/completion times and HTTP response times, with a null response time when no response arrived. Points retain raw and interpreted values, state and individual errors. The section also records capture start/end and discovery completion. These sequential service-side times describe separate responses, not simultaneous measurements or device-side sensor timestamps. `redact_device` masks credential fields and known session secrets in untrusted raw/derived responses and errors. `raw_text` contains the same redacted JSON as `raw`; non-JSON response text and unstructured error bodies are omitted. Typed discovery identities remain intact.

`current.recorder_snapshot` separately retains `current_value`'s earlier in-memory recorder round, observation states and original timestamps. Its `captured_at` is taken after copying the monitor and supplies the age reference. An absent round is `none`; a failed round retains the previous completed-read time without presenting its observations as fresh. Without a database this recorder snapshot has no recorded round, while the fresh device capture remains available.

A local document, configuration or point failure is retained and other reads continue. Transport, timeout or trust failures stop subsequent device requests; planned points after a point failure are marked `not_attempted`. Failure before point discovery leaves no fresh point observations and records the capture error. Selected stored areas still export, with the earlier recorder snapshot kept separately. A device 401 passes through `in_session`, revokes the session and refuses the download.

**Files and delivery.** Every selection is one JSON file unless time series and CSV are both selected. That combination adds one CSV per time-series table in a ZIP archive. Both formats use `Sink`; ZIP uses `ZipWriter::new_stream`, stored entries and `large_file(true)`, producing ZIP64 local-header fields and data descriptors. Schema 4 adds the circuit configuration record and the candidate circuit codes to the series export. The JSON file contains `{format, schema_version, header, <area>…, integrity}`; its final `integrity` member follows all selected JSON datasets.

The direct streaming endpoints retain their original cancellation and backpressure behaviour. `download_with` acquires one of `MAX_RUNNING` (1) slots before starting `run`; another download receives 409 `export_busy`. The slot is held through capture, database reading and streaming. The response waits for the selected fresh capture, snapshot preparation and table counts. Pre-stream failures return an ordinary JSON error, including 503 `export_database` with its cause. The response supplies `Content-Type`, an attachment named `meiertobler-export-<date>-<time>.json` or `.zip`, and a body delivered through `ChannelBody`. A `CHANNEL_CHUNKS` channel provides backpressure. During capture, `run` selects against `chunks.closed()`, so a disconnected client cancels even a device read waiting for the shared lock, gap or HTTP response, and releases the export slot. Streaming likewise ends when the body channel closes.

**Snapshot.** Database exports use one pooled connection marked `close_on_drop`, preventing a connection with an open transaction from returning to the pool. MySQL and MariaDB use `REPEATABLE READ` followed by `START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY`; PostgreSQL uses `ISOLATION LEVEL REPEATABLE READ READ ONLY`. Counts and table batches share that snapshot, excluding rows inserted afterwards. The export issues no explicit table-lock statement and rolls back the transaction when finished.

**Browser settings.** The job request carries the selection, optional CSV flag, CSRF token and (when requested) browser preferences as form fields. Browser preferences include the current language and the locally saved overview from `meiertobler-ui.view`. Status and file requests keep these settings out of the URL. The service checks the session, request origin, CSRF token and body size. It accepts supported language and level codes and validates the layout object. Invalid preferences return `export_bad_preferences`. The browser downloads the prepared attachment through the native download manager.

**Allowlist.** `TABLES` lists every table with every column of its schema and a decision per column: `Export`, `Helper` (read to page or decode, not written) or `Exclude` with its reason. The `SELECT` names the columns that are not excluded, so an excluded column is never read. A unit test compares the lists with the `CREATE TABLE` statements of the recorder, the energy store and the view store plus the columns `migrate` adds (`CHANGE_LOG_ADDED_COLUMNS`), and a store test compares them with `information_schema` of the running database, so a new column without a decision fails a test. `Kind::Name` columns hold a JSON string (user names and identities) and are decoded as `change_log` reads them (`recorder::decode_actor`); `Kind::Json` columns are a JSON value in the JSON file and the stored text in the CSV file; `Kind::Time` columns add the `_iso` column; `energy_quarter` adds `amount_unit` from the consumer of the row (`Consumer::heater`).

**Privacy projection.** `shape` processes every `change_log` row. For another or unidentified owner, it parses `items` as `SettingItem` entries and replaces layout contents through `hide_layouts`. For these owners, items that cannot be parsed safely become `UNREADABLE_ITEMS`, a secret marker, before JSON or CSV serialization. Event time and user remain available. The exporting user's own layout and readable public items retain their contents. The stored owner counts as the exporting user only when `actor_identity` is JSON text of a string equal to his identity; the fallback decoding of `decode_actor` serves the output only.

**Reading.** `Pager::page` selects up to `BATCH_ROWS` (5000) rows by primary key using `WHERE (k1, k2) > (?, ?) ORDER BY k1, k2 LIMIT ?`, retaining the last key for the next page. It consumes the SQL result row by row with `fetch`, renders one row and passes it directly to `Sink::write`. Before streaming table data, the task obtains `COUNT(*)`, `MIN` and `MAX` inside the snapshot. The header records these counts; each pass checks its written row count against them. Selected tables are read once for JSON. The time-series tables are read again when CSV is requested because ZIP entries are written sequentially. Pending output is flushed at `FLUSH_BYTES` (1MB) and after each table; one record can exceed this threshold. `PEAK_PENDING` records pending-buffer size for the tests. Rows and file size have no export cap. The test hook `SNAPSHOT_GATE`, which holds an export after its snapshot has read, and its wait exist only with the cargo feature `test-support`; the Dockerfile builds of the store tests pass `--features test-support`, `npm run check` passes `meiertobler-ui/test-support`, and the product build has neither the gate nor the wait. There is no environment variable and no HTTP control for it. A streaming failure is logged and sent through the body channel; an interrupted JSON document is incomplete and an interrupted ZIP archive lacks its central directory.

## 7. Deployment View

![Deployment](deployment.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml deployment
node "Docker host in the home network" {
  node "reverse-proxy" as proxy
  node "meiertobler-ui\n(mwaeckerlin/scratch, user somebody)" as ui
  node "SmartGuard simulator" as simulator
  database "postgres or mariadb\n(volume)" as db
}
node "SmartGuard 2.0" as device
proxy --> ui : 8080
ui --> db
ui --> device : configured device URL
ui --> simulator : HTTPS 8443\nwithout a device URL
@enduml
```

</details>

Production deployments can mount the service's SmartGuard login as `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`, the database password as `MYSQL_PASSWORD_FILE` or `POSTGRES_PASSWORD_FILE`, and the OpenID Connect client secret as `OIDC_CLIENT_SECRET_FILE`. Without a configured SmartGuard login, the first successful interface sign-in supplies recording credentials. Persist the history database and the separate key in `DATA_DIR` to reuse them after a restart. The former `DATABASE_URL`, `DATABASE_URL_FILE`, `DATABASE_PASSWORD_FILE`, `SMARTGUARD_USERNAME` and `SMARTGUARD_PASSWORD` settings now prevent startup with migration instructions. `OIDC_JWKS_FILE` pins the provider's signing keys; the keys and the SmartGuard certificate fingerprint `SMARTGUARD_CERT_SHA256` are public data.

The metrics listener binds `0.0.0.0:<METRICS_PORT>` inside the container, beside port 8080, and needs no published port: in the development/coder deployment, Prometheus reaches it on a network of the two services as `tasks.home_meiertobler-ui:8619`. `METRICS_TOKEN_FILE` is a Docker secret, by default `/run/secrets/meiertobler_ui_metrics_token`; Prometheus reads the same token with `authorization.credentials_file`.

## 8. Cross-cutting Concepts

### 8.1 Errors

The backend returns failures as `{"code", "message", "params"}` with the corresponding HTTP status. The frontend translates the code and shows the technical message and status in details. If the browser loses a GET before receiving an answer, it retries once after a second. The browser does not repeat a timeout, an HTTP error or a POST.

Separately, the device client retries a connection failure once after 500ms, including DNS lookup failures. It excludes certificate-trust failures and keeps the device queue lock across the retry. This also applies before a POST, while no request has reached the device; a connection dropped after establishment does not repeat that write. Device failures distinguish certificate errors, timeouts, connection failures and HTTP statuses (401, 403, 404, 416, 501, other 4xx and 5xx). Status 416 maps to `device_not_available`.

### 8.2 Device Deviations

`catalogue::interpret` returns a reading for every input: `null` and −273.15 produce a missing reading, and an invalid type produces an invalid reading. An out-of-range value or unknown option keeps its value with a note. Other accepted deviations are recorded here and in the datapoint's `remarks`.

Measured deviation: the document types 2053 (utility lock status) as Integer 0/1, and the device answers `{"value": true}` or `{"value": false}`, as the document's examples show for command 2052. `interpret` keeps the boolean. Tiles, tables, graphs and the change log display the translated option label, such as Disabled or Enabled. Without documented options, they use the translated Yes or No. `Reading::number` maps a boolean to 1 or 0, so the recorder stores the same number whichever form the device sends. A number 0 or 1 for a boolean datapoint is also interpreted as a boolean. Writes still use the documented type for validation.

### 8.3 Translations

The flat dictionaries `crates/i18n/de.json`, `fr.json`, `it.json` and `en.json` provide all four languages. Datapoint names use `dp:<German name>` and option labels use `opt:<documented label>`. Original explanatory help uses 83 `help.<unit>.<id>` keys shared by corresponding model entries. The keys `ui.*` are the texts of `ui-kit`, listed in `ui_kit::KEYS`. The frontend installs the four dictionaries with `ui_kit::text::install`, which keeps the user's choice in local storage under `meiertobler-ui.language`. Browser language selection and a saved user choice select the dictionary. Browser `Intl` formatting supplies localized numbers, dates and relative times for de-CH, fr-CH, it-CH and en-GB.

### 8.4 Base path

`BASE_PATH` nests every route below the prefix. The server writes the prefix into the `<base>` element of the page; the frontend reads it from there for the API, the links and the router, and loads its script and WebAssembly relative to it. The cookie path is the prefix.

### 8.5 Charts

The components of `ui_kit::charts` render line, bar, scatter and stacked bar plots as SVG, and state timelines as HTML. Each SVG chart has a stable `chart-frame`. `drawing_size` observes that frame and changes to the base font, and requests a measurement before and after printing. Its observers and print listeners are disconnected on replacement or unmount. The viewBox width follows the card content divided by the root-font scale. A logical 14-unit SVG font therefore renders at the shared Small size, 0.875rem. Tick density follows the available plot width. On wide screens a dashboard chart occupies two reading-card columns.

Curve names, line samples and values appear in the legend below the plot. The time cursor updates the legend on hover or keyboard inspection. The chart menu contains series switches and opens the data table. The layout stores a tile’s title, ordered readings, display (`values` or `history`) and `daily_extrema` preference by stable tile ID. The same title can therefore be used twice. Daily extrema for current readings use a separate 24-hour window even when the user selects a longer chart period. In a chart with several units the series share a time window and each unit has a separate scale.

Plot backgrounds use `--plot`. Both themes supply `--series-1` through `--series-11`, `--reference` and the shared text colours. A constant series with sufficient recorded coverage appears as a named dashed line. If it would widen the measured range by more than a quarter (`REFERENCE_REACH`), its name and value appear below the plot. Scatter plots use the same rule. Two sensors can share a curve when at least 95% of their paired readings fall within the configured threshold.

The line renderer splits a series at gaps before reducing the number of points it draws. Within each continuous segment, it retains the endpoints and the lowest and highest readings in each group, in chronological order. An isolated reading has its own visible mark. Tables retain the values used by the chart.

Projected bars use the consumer's colour with a light fill and a dashed outline. Positive and negative amounts stack separately from zero. State timelines position each segment by its timestamps. The card width determines whether the state name fits beside the track or goes above it. Rows with an unchanged state remain folded.

### 8.6 Failed datapoint reads

The server's device cache keeps the outcome of the latest datapoint read by device login, component and ID. The authenticated `GET /api/problems` reports the most recent failures for that session's device login with their code, parameters and time. A successful observation clears its last error. Login refusals end the session. A restart clears the cache. The Errors page fetches the list and translates each cause.

The frontend's `KNOWN` cache separately keeps each successful datapoint answer with its read time. A write read-back updates it with the timestamp of the server observation, including when the device reports a different value. The next read can compare the two observations using the same clock. A later read failure can show the previous measurement with its cause, read time and an age updated every 30s.

### 8.7 Monitoring

Metric names carry the prefix `meiertobler_` and their unit (`_celsius`, `_seconds`, `_watts`); counters end in `_total`. Labels are `circuit` (`50`, `60`, `70`, `hot_water`, `heating_buffer`, `cooling_buffer`, `heat_pump_<n>`), `heat_pump` (instance), `reason`, `source`, `mode`, `status`, `state`, `limit`, `code`, `text`, `unit`, `datapoint` and `version`. Datapoint ids appear only in `meiertobler_device_error` (`code`) and `meiertobler_reading_missing` (`datapoint`), so actual and setpoint values from different datapoints join on `circuit`. The label values come from fixed lists and the catalogue; the alarm number of 1168 is the only device value in a label, one series per heat pump while the alarm is active. `metrics::has_missing_flag` limits missing-sensor labels to the existing monitoring inputs, using the graph, status, heater and setpoint constants and model-specific counter parts. All previous missing-sensor labels and named metric families remain available. The complete recording and `Monitor` snapshot retain every readable catalogue point, independently of that label inventory. The largest installation renders fewer than 500 series. [README.md](README.md#monitoring) lists every family.

## 9. Architecture Decisions

| Decision | Reason |
| --- | --- |
| Backend proxy, no browser access to the device | The device provides no CORS access; the backend applies the selected certificate policy and device authentication. |
| Fingerprint or no certificate check, no CA option | decided on 2026-12-01; the device certificate carries no alternative name, so the operator either pins the fingerprint or accepts every certificate |
| One request at a time, 250ms gap | the manufacturer document specifies no rate limit; the [SmartGuard integration for Home Assistant](https://github.com/martins-netizen/ha-meiertobler-smartguard/blob/5b4bd7a6674ea67d75400ba19a6ead156a7a5b97/custom_components/meiertobler_smartguard/api.py) reads its polling sequence one request at a time |
| History in PostgreSQL, MariaDB or MySQL through SQLx 0.9 `Any` | decided on 2026-11-29; the same SQL serves all three, only the placeholders differ |
| History answers of at most `HISTORY_MAX_POINTS` per series | raw samples up to two days, 15-minute aggregates beyond, the buckets since the last aggregation computed from the raw samples, longer series averaged with minimum and maximum kept |
| Login rate limit by the entry `TRUSTED_PROXIES` from the right of `X-Forwarded-For` | a proxy appends the address it saw; the entries before it come from the client |
| OpenID Connect implemented with `jsonwebtoken` and `reqwest` | the common OpenID Connect crate depends on `chrono`, which the audit of the family flags; the flow needs discovery, PKCE, one token request and one signature check |
| One SmartGuard login of the service with OpenID Connect | the device knows one login; the identity provider decides who may use it |
| No pooling of device connections | a dropped connection never reuses a dead socket; the gap between requests dominates the cost |
| Settings history with a row per value, `since` and `seen` | an unchanged value adds nothing, and `seen` gives the start of the span of a change from outside |
| Change log entries with a random key, no auto-increment | PostgreSQL and MySQL name auto-increment differently; the portable SQL needs none |
| Every retention without limit by default | decided on 2026-11-29; the aggregation runs regardless, only the deletion waits for a retention |
| Dialog values in the database, before the variables | decided on 2026-11-29; `SETTINGS_DIALOG=false` lets an operator keep the configuration in the variables alone |
| Estimated energy from power 1049, stored per quarter hour | the catalogue has no energy counter; stored buckets preserve calculated history after raw retention and avoid reintegrating the entire stored period for each report |
| Energy calculations in `catalogue` | server and frontend share settings validation; `tariffs` supplies the embedded template data and canonical identities |
| Electrical energy per heating/cooling circuit | one eligible circuit gets the interval in full. For several circuits the recorder uses flow × temperature difference, temperature difference alone, earlier supply cooling during heating pauses, or equal shares, in that order. Each kWh enters the total once. |
| Projection fitted per report from the stored buckets of 365 days | a few recorded hours already give a degree-hour or a mean-power model, more give regressions and profiles; fitting at report time needs no stored model and follows every new bucket |
| MeteoSwiss climate normals embedded | the energy settings select the installation's station and the service can project consumption offline |
| Fixed Swiss clock rule without a time-zone database | calculations use UTC+1/UTC+2 and the last Sundays of March and October; historical rule changes are not represented, and the rule must be maintained if Swiss clock rules change |
| Energy settings as complete documents, with changes logged per field | nested tariff lists are stored together; field differences identify each change, while long log values are abbreviated to fit the existing columns |
| Shared crate `ui-kit` in this repository | one implementation for reusable interface elements; meiertobler-ui consumes the same public components that another application can adopt, so a change of the kit is tested here first |
| View keyed by the identity of the sign-in, stored as its SHA-256 | a SmartGuard login and an identity-provider subject of the same name stay apart; the key has a fixed length whatever the name |
| Only the changes against the default of a level are stored | a card that a later version adds to the default appears for every user, marked new for a user with own changes |
| Display levels without a server check | the levels choose what the page shows; who may write stays decided by the session and `OIDC_ADMIN_GROUP` |
| Security and wiring settings only as variables | addresses, secrets, trust, OpenID Connect, base path, cookie flag, proxies and the login rate limit decide who reaches the device; a session must not change them |
| Metrics on a second port, outside `BASE_PATH`, off by default | decided on 2026-12-01 with development/coder; the reverse proxy routes the path prefix to port 8080 without authentication, so a metrics route there would be public |
| A bearer token always, from a Docker secret | decided on 2026-12-01 with development/coder; the metrics show the state of the house, and a container that shares a network with the service reads nothing without the token |
| Metrics from the snapshot of the recorder round | a scrape never adds device requests; the device stays at one request at a time with its gap |
| Text exposition without a client library | four line types; no further dependency for the audit |
| Alarm rules, thresholds and Telegram in the development/coder deployment | one place for thresholds; Alertmanager deduplicates, sends resolve messages, silences, and fires when meiertobler-ui itself is down |
| No room deviation metric | the catalogue has no room temperature and no flow setpoint of a circuit |

## 10. Quality Requirements

| Quality | Scenario | Test |
| --- | --- | --- |
| Correctness of writes | an out-of-range value never reaches the device | `tests/e2e/write.spec.ts`, `crates/server/tests/proxy.rs` |
| Robustness | -273.15 °C, a boolean for 2053, a slow answer and a dropped connection end in a state, not a crash | `pages.spec.ts`, `failures.spec.ts` |
| Security | no request without session, no POST without CSRF token, a set fingerprint is enforced | `proxy.rs`, `login.spec.ts` |
| Security | without the token of `METRICS_TOKEN_FILE`, `/metrics` answers 401; port 8080 never returns the exposition, with or without `BASE_PATH` | `crates/server/tests/metrics.rs`, `metrics.spec.ts` |

## 11. Risks and Technical Debt

### 11.1 Vendored dependency

Leptos 0.8 depends on the unmaintained `paste` macro. The `paste` replacement in `lib-rust` supplies the `pastey` fork under that package name; [SECURITY-WORKAROUNDS.md](SECURITY-WORKAROUNDS.md) records the version, patch and review deadline.

### 11.2 Undocumented device behaviour

The manufacturer document specifies neither error responses nor a request rate limit. The fake's behavior follows the device measurement recorded on 2026-11-29, with firmware 1.15.4.

### 11.3 Undocumented semantics for monitoring

The document does not say whether 1026 «Sollwert Heizen aus WP» is the target of the condenser outlet 1009, gives no value list for 1114 on model 1007 and no meaning for the alarm numbers of 1168. A rule comparing 1009 with 1026 can therefore check only the low direction, because on model 1007 nothing shows the hot water charging that raises the flow above the heating setpoint; a Telegram message can name an alarm number only.

## 12. Glossary

| Term | Meaning |
| --- | --- |
| SmartGuard 2.0 | the Meier Tobler controller of the heat pump installation |
| Datapoint | a value of the API, addressed by unit and number |
| Unit | the controller or one instance of a subsystem (circuit, buffer, hot water, circulation, heat pump) |
| Recorder | the part of the service that samples the history |
| COP | coefficient of performance, heating power divided by electrical power |
| Bucket | 15 minutes of UTC time, used for history aggregates and stored energy |
| HT/NT | Hochtarif and Niedertarif; the tariff type of a dual-rate sheet in `tariffs-2026.json` |
| Projection | energy estimated for elapsed time without usable power data and for the time from now to the end of the range, from models fitted to recorded quarter hours |
| Degree hours | 18 − T for an hourly mean outdoor temperature T ≤ 15°C (heating) or T − 21 for T ≥ 24°C (cooling), an hourly adaptation of the Eurostat degree-day thresholds |
| Scrape | one `GET /metrics` request of Prometheus |
| Metric family | the samples of one metric name with their `# HELP` and `# TYPE` lines |
| StateSet | one sample per possible state, 1 for the current state and 0 for the others |
| Display level | «Einsteiger», «Standard» or «Profi»; what the pages show and which editors they offer, chosen by each user |
| Identity | the key of a sign-in: `device:<SmartGuard username>` or `oidc:<subject>` |
| View | the display level and the changes of the overview of one identity |

The energy cost pages name each tariff concept with one word per language. Stored identifiers keep their code names.

| German (UI) | English | French | Italian | Definition | Source |
| --- | --- | --- | --- | --- | --- |
| Stromprodukt | electricity product | produit d’électricité | prodotto elettrico | The product of the utility that the customer chooses, such as KlimaGold, KlimaSilber or KlimaBronze. | Stadtwerk Winterthur, Tarifsammlung Strom 2026, pages 7–8; `TemplateChoice::product` |
| Doppeltarif | dual-rate tariff | double tarif | doppia tariffa | A tariff with separate prices for Hochtarif and Niedertarif. Winterthur assigns it according to the installed meter's ability to distinguish tariff times. | Tarifsammlung Strom 2026, page 8; Tarifordnung Stadt Winterthur Art. 3; `TariffPeriod::time_of_use` |
| Einfachtarif | single-rate tariff | tarif simple | tariffa unica | A tariff with one price at all times. Winterthur applies it to meters that cannot distinguish tariff times. | Tarifordnung Stadt Winterthur Art. 3 Abs. 2; `Sheet::single` |
| Hochtarif | high tariff | heures pleines | alta tariffa | The configured high-tariff time windows of a Doppeltarif and the price applied during those windows. | Tarifordnung Stadt Winterthur Art. 3 Abs. 1; `TariffPeriod::high_windows`, `Component::price` |
| Niedertarif | low tariff | heures creuses | bassa tariffa | All times of a Doppeltarif outside the Hochtarif windows, including the entered low tariff days, and their price. | Tarifordnung Stadt Winterthur Art. 3 Abs. 1; `TariffPeriod::low_dates`, `Component::price_low` |
| Tarif | tariff | tarif | tariffa | A Stromprodukt together with its metering type, as the template selection «Tarif» offers it, for example «KlimaBronze, Doppeltarif». | `TemplateChoice::tariff` and `TemplateChoice::product` |
| Tarifperiode | tariff period | période tarifaire | periodo tariffale | The prices, windows and fees valid from a local date until the next tariff period starts. | `TariffPeriod` in `crates/catalogue/src/energy.rs` |
| Preisbestandteil | price component | composante du prix | componente del prezzo | One price line in Rp./kWh, such as energy, grid usage or a levy; their sum is the consumption price. | Tarifsammlung Strom 2026, page 8; `Component` |
| Grundgebühr | fixed fee | frais fixes | costo fisso | A fixed amount in CHF per month or year, such as Grundpreis or Messtarif, independent of the consumption. | Tarifsammlung Strom 2026, page 8; `Fee` |
| Grundgebühren, nicht verteilt | unallocated fixed fees | frais fixes non répartis | costi fissi non ripartiti | The fixed fees that no consumer carries under the fee allocation setting; a row of its own after the consumers. | `ReportRow::fees_unallocated_chf` |
| Nicht zugeordnet (Altbestand) | Unassigned (historical) | Non attribué (historique) | Non assegnato (storico) | Preserved historical energy rows with the former pool consumer code. New calculation assigns no energy to that code. | `Consumer::Pool` |
| Warmwasser | hot water | eau chaude | acqua calda | Hot-water preparation, listed separately from its electric immersion heater. | `Consumer::HotWater` |
| Hochrechnung | projection | extrapolation | proiezione | Energy use and costs estimated for periods without usable power readings and for future time up to the end of the selected range. Each consumer's projected series is labelled «‹Verbraucher›: Hochrechnung». | `Projection`, `ConsumerCost::projected_kwh` |
