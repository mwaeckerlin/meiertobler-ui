# Architecture of meiertobler-ui

Reader: the developer and the operator of meiertobler-ui. The structure follows arc42.

## 1. Introduction and Goals

meiertobler-ui gives the owner of a Meier Tobler SmartGuard 2.0 a web interface for every datapoint of its local API, reading and writing, with graphs of the history. The user story is the first section of [FEATURES.md](FEATURES.md).

| Goal | Measure |
| --- | --- |
| Complete | every datapoint and endpoint of the manufacturer document is read, every writable one written |
| Safe for the heating | no value reaches the device unchecked; every write is confirmed and read back |
| Gentle on the device | one request at a time with a minimum gap |
| Honest messages | an unreachable device, a timeout, a certificate mismatch, a refused login and a refused value each have their own message |

## 2. Architecture Constraints

- 100% Rust in the product: Axum backend, Leptos frontend as client-side WebAssembly, charts as SVG drawn by the components.
- The image starts from `mwaeckerlin/scratch`, runs unprivileged on port 8080 and contains neither shell nor Node.js nor Python.
- The device speaks only HTTPS with TLS 1.3 and Basic Auth, with a certificate of a private CA that names the device only in its common name.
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
owner --> proxy : HTTPS, browser
owner --> idp : sign-in
proxy --> ui : HTTP 8080
ui --> idp : OpenID Connect
ui --> device : HTTPS TLS 1.3,\nBasic Auth
ui --> db : history
@enduml
```

</details>

The browser talks only to meiertobler-ui and, for an OpenID Connect sign-in, to the identity provider. meiertobler-ui talks to the SmartGuard with the login of the session; with OpenID Connect, and for the recorder, with the login of the service from its secrets.

## 4. Solution Strategy

- **One catalogue** (`crates/catalogue/datapoints.json`, from the manufacturer document) drives the pages, the validation of writes, the interpretation of answers, the series of the graphs and the fake device.
- **The backend is the only client of the device.** It accepts only units and datapoints of the catalogue, validates before it sends, and turns every failure into a code with parameters.
- **Sessions without an own account.** The SmartGuard checks the login; the backend keeps it in memory under a random session id in an `HttpOnly; SameSite=Strict` cookie (`Secure` unless `SESSION_COOKIE_SECURE=false`), and every POST after the login carries the CSRF token of the session. The login itself has no session and so no token; it accepts only `application/json`, which a foreign form cannot send without a CORS preflight that this service never permits. With OpenID Connect the identity provider checks the user, and the service uses its own SmartGuard login.
- **History by sampling.** The recorder reads the graph datapoints every interval into raw samples and folds them into 15-minute aggregates.

## 5. Building Block View

![Building blocks](building-blocks.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml building-blocks
package "meiertobler-ui (one binary)" {
  [frontend\nLeptos, WebAssembly] as frontend
  [app\nroutes, sessions, CSRF] as app
  [device\nqueue, timeout, errors] as device
  [trust\nCA and fingerprint] as trust
  [recorder\nsampling, SQL] as recorder
  [catalogue\ndatapoints, validation] as catalogue
  [i18n\nde, en] as i18n
}
frontend --> app : JSON over HTTP
frontend ..> catalogue
frontend ..> i18n
app --> device
app ..> catalogue
recorder --> device
device --> trust
@enduml
```

</details>

| Block | Responsibility |
| --- | --- |
| `crates/catalogue` | parses the catalogue; unit addressing; `validate` before a write; `interpret` of an answer into a value, a missing sensor or an invalid answer; the series of the graphs |
| `crates/server/src/app.rs` | HTTP routes, login, sessions, CSRF, the discovery of the parts in use, security headers, the embedded frontend |
| `crates/server/src/device.rs` | the HTTPS client: one request at a time, minimum gap, timeout, classification of every failure |
| `crates/server/src/trust.rs` | certificate check by CA with the common name, by fingerprint, or both |
| `crates/server/src/oidc.rs` | OpenID Connect: discovery, PKCE, state and nonce, token exchange, ID token check against the keys of the issuer |
| `crates/server/src/recorder.rs` | sampling rounds, settings rounds, schema creation, raw samples, aggregation and retention, the history query, the settings history, the change log, the stored values of the settings dialog |
| `crates/server/src/operating.rs` | the operating settings of the dialog: their variables, defaults and checks, and the order dialog, variable, default |
| `crates/frontend` | the pages, the editors, the charts, the error messages |
| `crates/i18n` | German and English texts, datapoint names and option labels |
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
User -> f : value, Speichern
f -> f : validate
User -> f : Bestätigen
f -> a : POST /api/units/1/1/datapoints/5201\nx-csrf-token
a -> a : session, CSRF, validate
a -> d : POST {"value": 21.5}
d -> s : POST …/1/1/datapoints/5201
s --> d : 200
a -> d : GET (read-back)
d -> s : GET …/1/1/datapoints/5201
s --> d : {"value": 21.5}
a --> f : written, reading, confirmed
f --> User : Gespeichert. Der SmartGuard meldet jetzt: 21.5 °C
@enduml
```

</details>

A 401 of the device ends the session; a refused status answers `value_refused` and the old value stays. With a database, the write holds the settings lock of the store from before the POST until its entry is in the change log, so a settings round of the recorder never reads between them:

1. A GET reads the current value, and `observe_setting` logs a change made elsewhere since the last round first; a failed GET is logged on the server and the write goes on, a 401 ends the session.
2. The POST writes, a GET reads back.
3. `record_write` logs the write with its user and its outcome: `confirmed` with the written value, `differs` with the value the device reports and the value sent in `requested_reading`, `readback_failed` with the value sent. The logged value becomes the newest row of `settings_history`, and the next round finds it unchanged.

A failed log entry is written to the server log; the answer only carries `change_log_failed`.

The settings lock is a lock of the process. One instance of the service writes to one database; two instances on one database could log a change twice or as «extern».

### 6.2 OpenID Connect

«Anmelden» opens `<base>auth/login`. The service reads the discovery document and the keys of the issuer (kept for an hour), keeps state, nonce and PKCE verifier in memory for 10 minutes, sets the cookie `oidc_flow` (`SameSite=Lax`, it must survive the return from the provider) and sends the browser to the authorization endpoint. `<base>auth/callback` accepts only the state of this browser's cookie, exchanges the code with the client secret and the verifier, checks issuer, audience, expiry, nonce and signature of the ID token, and the `groups` claim when `OIDC_REQUIRED_GROUP` is set. It reads the identity of the SmartGuard with the login of the service, creates the session and answers with a page that moves on to `<base>`: a navigation from the own site carries the `SameSite=Strict` session cookie, the redirect chain from the provider would not. Every refusal moves on to `<base>?login_error=<code>`, which the login page names.

### 6.3 Recorder round

Every `RECORDER_INTERVAL` the recorder reads each series of the parts in use and stores them with one timestamp; every hour it reads the configuration again, aggregates every complete 15-minute bucket once (a watermark in `history_meta` marks the last one) and, where a retention is set, deletes raw samples, aggregates, settings history and change log entries older than it. Without a retention nothing is deleted.

Every `SETTINGS_INTERVAL`, after a sampling round, the recorder reads every writable datapoint of the controller and of the parts in use, one at a time under the settings lock, and hands each value to `observe_setting`:

| Stored newest row | Read value | Result |
| --- | --- | --- |
| none | any | first row (`since` = `seen` = read time), no change |
| newer than the read | any | dropped: a write through the tool stored a newer value meanwhile |
| same value | equal (numbers within 1e-6) | `seen` moves to the read time |
| other value | differs | new row, and a change `outside` between the old row's `seen` and the read time |

A missing or invalid answer is no value of a setting and is skipped.

### 6.4 Settings dialog

`operating::resolve` computes the values in effect from the dialog values, then the variables, then the defaults, each checked by `operating::parse`, the same check the start applies to the variables, against the bounds of each field (`operating::FIELDS`, listed in the README); `resolve` also refuses a `SESSION_MAX_AGE` below `SESSION_IDLE_TIMEOUT`. A refusal is an `OperatingError` with the setting, the reason and the bounds, which the API sends as the code `setting_<reason>` with these parameters for the frontend to translate. At start the service reads the dialog values from `operating_settings` and ignores one that fails the check. A change through `POST /api/operating` (CSRF, `may_configure` of the session) is checked, stored with its user, logged in `change_log` under the part `service`, and `AppState::apply_dialog` puts it into effect: the device client takes the new timeout and gap with its next request, and the request in front of the queue, which waits out the gap while it holds the device lock, is woken by the change and waits for the new gap only, the sessions their new timeouts with their next request, and `operating_changed` wakes the recorder, which waits for the interval in effect. With `SETTINGS_DIALOG=false` or without a store, `apply_dialog` uses no dialog values and the API refuses changes.

## 7. Deployment View

![Deployment](deployment.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml deployment
node "Docker host in the home network" {
  node "reverse-proxy" as proxy
  node "meiertobler-ui\n(mwaeckerlin/scratch, user somebody)" as ui
  database "postgres or mariadb\n(volume)" as db
}
node "SmartGuard 2.0" as device
proxy --> ui : 8080
ui --> db
ui --> device : 443
@enduml
```

</details>

Every secret comes from a Docker secret file: the SmartGuard login of the service (`SMARTGUARD_USERNAME_FILE`, `SMARTGUARD_PASSWORD_FILE`), the database address or its password alone (`DATABASE_URL_FILE`, `DATABASE_PASSWORD_FILE`), and the OpenID Connect client secret (`OIDC_CLIENT_SECRET_FILE`); `OIDC_JWKS_FILE` is not secret but pins the provider's keys. The SmartGuard certificate trust (`SMARTGUARD_CA_FILE`, `SMARTGUARD_CERT_SHA256`) is public data.

## 8. Cross-cutting Concepts

### 8.1 Errors

The backend answers every failure as `{"code", "message", "params"}` with the HTTP status of its kind. The frontend turns the code into the sentence of the user's language and shows the message and status below it. A GET that fails in the network before an answer (the browser drops the requests in flight when the network interfaces change) is sent once more after a second; a timeout, an HTTP error and every POST are not repeated. Device failures are classified from the TLS error (certificate), the timeout, the connection, and the status code (401, 403, 404, 501, other 4xx, 5xx).

### 8.2 Device Deviations

`catalogue::interpret` never fails: `null` and −273.15 are «missing», a boolean for an integer becomes 0 or 1 with a note, a value out of range or an unknown option keeps a note, anything else is «invalid».

### 8.3 Translations

One flat key file per language (`crates/i18n/de.json`, `en.json`); datapoint names and option labels have the keys `dp:<German name>` and `opt:<German label>`.

### 8.4 Base path

`BASE_PATH` nests every route below the prefix. The server writes the prefix into the `<base>` element of the page; the frontend reads it from there for the API, the links and the router, and loads its script and WebAssembly relative to it. The cookie path is the prefix.

### 8.5 Charts

The charts are SVG with a fixed `viewBox`; colours come from the series tokens `--series-1` … `--series-8` of the stylesheet in a light and a dark step, reference lines from `--reference`, text from the text tokens. Long series are averaged to 800 points per line.

## 9. Architecture Decisions

| Decision | Reason |
| --- | --- |
| Backend proxy, no browser access to the device | the device has a private CA, no CORS, and credentials must not reach the browser |
| CN check beside the CA chain | the device certificate carries no alternative name; a fingerprint is the alternative without a name |
| One request at a time, 250 ms gap | the document names no limit; the Home Assistant integration polls strictly sequentially |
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
| Security and wiring settings only as variables | addresses, secrets, trust, OpenID Connect, base path, cookie flag, proxies and the login rate limit decide who reaches the device; a session must not change them |

## 10. Quality Requirements

| Quality | Scenario | Test |
| --- | --- | --- |
| Correctness of writes | an out-of-range value never reaches the device | `tests/e2e/write.spec.ts`, `crates/server/tests/proxy.rs` |
| Robustness | -273.15 °C, a boolean for 2053, a slow answer and a dropped connection end in a state, not a crash | `pages.spec.ts`, `failures.spec.ts` |
| Security | no request without session, no POST without CSRF token, trust never off | `proxy.rs`, `login.spec.ts` |

## 11. Risks and Technical Debt

- **11.1 Vendored `paste`.** Leptos 0.8 depends on the unmaintained `paste`; `vendor/paste` is its maintained fork `pastey` under the old name; see [SECURITY-WORKAROUNDS.md](SECURITY-WORKAROUNDS.md).
- **11.2 Undocumented device behaviour.** The document names no error answers and no rate limit; the behaviour of the fake follows the measured device of 2026-11-29 (firmware 1.15.4).

## 12. Glossary

| Term | Meaning |
| --- | --- |
| SmartGuard 2.0 | the Meier Tobler controller of the heat pump installation |
| Datapoint | a value of the API, addressed by unit and number |
| Unit | the controller or one instance of a subsystem (circuit, buffer, hot water, circulation, heat pump) |
| Recorder | the part of the service that samples the history |
| COP | coefficient of performance, heating power divided by electrical power |
