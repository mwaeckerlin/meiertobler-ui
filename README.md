# meiertobler-ui

Web interface for the Meier Tobler SmartGuard 2.0 heat pump controller: every datapoint of its local API read and written, with graphs of the history.

![Overview](doc/screenshots/overview.png)

The SmartGuard 2.0 offers a local HTTPS API with 184 datapoints, but no interface of its own beyond the page that sets its login. meiertobler-ui is that interface: one container in the home network that logs in with the SmartGuard login, shows every value of the installation, changes every writable setting with validation and read-back, and records the history the device does not keep.

- [Features](FEATURES.md) · [Tests](TESTS.md) · [Architecture](ARCHITECTURE.md) · [Changelog](CHANGELOG.md) · [Bugs](BUGS.md) · [Security workarounds](SECURITY-WORKAROUNDS.md)

## Usage

| Temperatures | Heating curve |
| --- | --- |
| ![Temperatures](doc/screenshots/temperatures.png) | ![Heating curve](doc/screenshots/heating-curve.png) |
| **Compressor** | **Dark theme** |
| ![Compressor](doc/screenshots/compressor.png) | ![Dark theme](doc/screenshots/overview-dark.png) |
| **Parts** | **Write dialog** |
| ![Parts](doc/screenshots/unit.png) | ![Write dialog](doc/screenshots/write.png) |
| **Changes** | **Settings dialog** |
| ![Changes](doc/screenshots/changes.png) | ![Settings dialog](doc/screenshots/settings.png) |

**Phone**

<img src="doc/screenshots/phone.png" alt="Phone" width="320">

- **Login:** the SmartGuard login, or OpenID Connect
- **Übersicht:** faults, current values, graphs
- **Parts:** one page per part of the installation, every datapoint, writable ones editable with confirmation and read-back
- **Änderungen:** every change of a setting with time, old and new value, user
- **System:** identity, versions, configuration, settings dialog
- **Languages:** German, English

## SmartGuard Login

The SmartGuard opens its API only after a login is set (manufacturer document, pages 6 and 7): press the upper Wi-Fi button of the SmartGuard with a pin, join the Wi-Fi `SmartGuard_<GDI>` with the key on its QR label, open `http://192.168.8.1`, enter a username and a password of at least 12 characters with upper and lower case, digits and special characters at the bottom of the page and save it with the floppy symbol. This login is the one for meiertobler-ui.

## Operation

### Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `SMARTGUARD_URL` | `https://meier-tobler` | Address of the SmartGuard; only `https://` |
| `SMARTGUARD_CA_FILE` | none | PEM file of the CA that issued the SmartGuard certificate (issuer CN=IssuingCADevices) |
| `SMARTGUARD_CERT_SHA256` | none | SHA-256 fingerprint of the SmartGuard certificate, 64 hex digits, colons allowed |
| `SMARTGUARD_TLS_NAME` | host of `SMARTGUARD_URL` | Name the certificate must carry as common name or DNS name when `SMARTGUARD_CA_FILE` is set; the real device carries `6151`, its global device ID |
| `SMARTGUARD_TIMEOUT` | `10s` | Timeout of every request to the SmartGuard |
| `SMARTGUARD_MIN_GAP` | `250ms` | Minimum gap between two requests; the service sends one request at a time |
| `SESSION_IDLE_TIMEOUT` | `30m` | A session ends after this time without a request |
| `SESSION_MAX_AGE` | `12h` | A session ends this long after its login |
| `LOGIN_RATE_LIMIT` | `10` | Login attempts allowed per client address within `LOGIN_RATE_WINDOW` |
| `LOGIN_RATE_WINDOW` | `15m` | Window of the login rate limit |
| `CLIENT_ADDRESS_HEADER` | none | Header that carries the client address behind a reverse proxy, for example `X-Forwarded-For`; without it the peer address counts |
| `TRUSTED_PROXIES` | `1` | Number of reverse proxies that append to `CLIENT_ADDRESS_HEADER`; the service counts the entry this many places from the right, the first one a client cannot forge |
| `HISTORY_MAX_POINTS` | `1000` | Most points per series in one history answer; longer series are averaged with their minimum and maximum kept |
| `SMARTGUARD_USERNAME_FILE` | none | Secret file with the username the recorder logs in with |
| `SMARTGUARD_PASSWORD_FILE` | none | Secret file with the password the recorder logs in with |
| `DATABASE_URL` | none | History database: `postgres://user:password@host/database` or `mysql://user:password@host/database` (also `mariadb://`) |
| `DATABASE_URL_FILE` | none | Secret file with the same address; set this or `DATABASE_URL` |
| `DATABASE_PASSWORD_FILE` | none | Secret file with the database password, for an address without one; the service inserts it URL-encoded. An address that holds a password as well stops the start |
| `BASE_PATH` | `/` | Path prefix the service answers below, for example `/meiertobler/`; a reverse proxy passes it on without stripping it |
| `SESSION_COOKIE_SECURE` | `true` | Whether the session cookie carries `Secure`; `false` only where the interface is served over plain HTTP |
| `PUBLIC_URL` | none | Origin the browser uses, for example `https://swarm-01`, without a path; required with OpenID Connect |
| `OIDC_ISSUER_URL` | none | Issuer of OpenID Connect, for example `http://swarm-01/auth/application/o/meiertobler/`; when set, users sign in there and the SmartGuard login form is gone |
| `OIDC_CLIENT_ID` | none | Client ID at the identity provider |
| `OIDC_CLIENT_SECRET_FILE` | none | Secret file with the client secret |
| `OIDC_SCOPES` | `openid profile email` | Scopes the service asks for |
| `OIDC_REQUIRED_GROUP` | none | Group the `groups` claim must contain, as a second check beside the policy of the identity provider |
| `OIDC_JWKS_FILE` | none | File with the signing keys of the provider (its JWKS document); when set, ID tokens are checked against these keys instead of the keys read from `jwks_uri` |
| `OIDC_ADMIN_GROUP` | none | Group whose members may change the settings dialog; without it every signed-in user may |
| `RECORDER_INTERVAL` | `60s` | Interval of the recorder; also the refresh of the overview |
| `SETTINGS_INTERVAL` | `15m` | Interval in which the recorder reads every writable datapoint for the change log |
| `RECORDER_RAW_RETENTION` | empty, without limit | How long every sample is kept |
| `RECORDER_AGGREGATE_RETENTION` | empty, without limit | How long the 15-minute minimum, average and maximum are kept |
| `CHANGES_RETENTION` | empty, without limit | How long the settings history and the change log are kept |
| `SETTINGS_DIALOG` | `true` | Whether the settings dialog is on; `false` hides it, refuses changes and ignores its stored values, so only the variables apply |
| `RUST_LOG` | `info` | Log level |

Durations are written `250ms`, `10s`, `30m`, `12h`, `30d` or `10y`. The service listens on port 8080 in its container. At least one of `SMARTGUARD_CA_FILE` and `SMARTGUARD_CERT_SHA256` is required; without them the service does not start and names both.

### Settings Dialog

«System» › «Einstellungen öffnen» changes these settings while the service runs: `RECORDER_INTERVAL`, `SETTINGS_INTERVAL`, `RECORDER_RAW_RETENTION`, `RECORDER_AGGREGATE_RETENTION`, `CHANGES_RETENTION`, `HISTORY_MAX_POINTS`, `SMARTGUARD_MIN_GAP`, `SMARTGUARD_TIMEOUT`, `SESSION_IDLE_TIMEOUT` and `SESSION_MAX_AGE`. A value from the dialog takes precedence over its variable, the variable over the default. The dialog shows for each setting the value in effect and where it comes from, checks a new value like the variable, puts it into effect at once, and «Auf Variable zurücksetzen» lets the variable apply again, or «Auf Vorgabe zurücksetzen» the default where no variable is set. The values live in the history database, so the dialog is off without one; `SETTINGS_DIALOG=false` switches it off as well. Addresses, secrets, the certificate trust, OpenID Connect, `BASE_PATH`, `SESSION_COOKIE_SECURE`, `TRUSTED_PROXIES` and the login rate limit stay with their variables. With the SmartGuard login every logged-in user may change the settings; with OpenID Connect the members of `OIDC_ADMIN_GROUP`, or every signed-in user when it is not set. Every change enters the change log with its user.

Every operating setting, from the dialog or from its variable, stays within bounds that keep the service usable; a value outside them is refused with its reason, and the service does not start with such a variable:

| Setting | Bounds | Why |
| --- | --- | --- |
| `RECORDER_INTERVAL`, `SETTINGS_INTERVAL` | 1s to 1d | a shorter interval keeps the device busy, a longer one records nothing useful |
| `RECORDER_RAW_RETENTION`, `RECORDER_AGGREGATE_RETENTION`, `CHANGES_RETENTION` | empty (without limit), or at least 1d | a shorter retention erases the history and the change log, including who changed what |
| `SMARTGUARD_TIMEOUT` | 1s to 5m | a shorter timeout fails every request, a longer one leaves the user waiting |
| `SMARTGUARD_MIN_GAP` | 0s to 60s | a longer gap stops every request to the device, the login included |
| `SESSION_IDLE_TIMEOUT`, `SESSION_MAX_AGE` | at least 1m, and `SESSION_MAX_AGE` not below `SESSION_IDLE_TIMEOUT` | a shorter session ends at its next request, so nobody could sign in |
| `HISTORY_MAX_POINTS` | 10 to 100000 | fewer points show no curve, more slow the browser down |

A changed request gap applies at once, also to a request that waits out the old one.

One instance of the service writes to one database. The service keeps a write and the reading of the settings apart within its own process; two instances on the same database could log the same change twice or attribute it to nobody.

### Change Log

«Änderungen» lists every change of a setting, newest first: the time, the part, the datapoint, the old and the new value, and the user. A write through this interface enters the log with the user who wrote it (the SmartGuard username, or `preferred_username` or `email` from OpenID Connect): with the written value once its read-back confirms it, with the value the device reports where that differs from the value sent, or with the value sent and the note that the read-back failed. Right before the write the service reads the current value from the device, so a change made elsewhere since the last read of the settings enters the log first and the write names the value it really replaces. Every `SETTINGS_INTERVAL` the recorder reads every writable datapoint of the controller and of every part in use and stores each value with the time of its read; a value that differs from the last stored one enters the log as «extern», with the span between the last read of the old value and the first read of the new one. The log needs the history database and the recorder login, like the history.

The history is recorded only when both a database (`DATABASE_URL` or `DATABASE_URL_FILE`) and the recorder login (`SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`) are set. Without them the graphs show the values read since the page opened. The default interval of 60 seconds leaves room: one round reads about 40 datapoints on an installation like the measured one (37 with two circuits, the buffers and one heat pump), which takes about 10 seconds at the gap of 250 milliseconds, and the requests of the browsers queue behind it.

### OpenID Connect

With `OIDC_ISSUER_URL`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET_FILE` and `PUBLIC_URL` set, users sign in through the identity provider with the authorization code flow and PKCE; the service checks state, nonce, issuer, audience and the signature of the ID token against the keys of the provider. The SmartGuard login form disappears, and the service talks to the device with its own login from `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`, which are then required. The redirect URI to register at the provider is `PUBLIC_URL` + `BASE_PATH` + `auth/callback`, for example `http://swarm-01/meiertobler/auth/callback`. An issuer over plain HTTP is accepted, for an identity provider inside a closed network.

In Authentik: create an OAuth2/OpenID provider (confidential client, signing key set, the scopes `openid`, `profile` with the `groups` claim, `email`), an application with it, and bind the group that may enter (for example «Home») to the application. `OIDC_REQUIRED_GROUP` repeats that check in the service. «Abmelden» ends the session of the service and then opens the `end_session_endpoint` of the provider.

### Device Certificate

The SmartGuard answers only HTTPS (TLS 1.3) with a certificate from a private CA (C=CH, O=MeierTobler, CN=6151, issuer CN=IssuingCADevices). The certificate names the device only in its common name, so a check against the address `meier-tobler` alone would fail. The service therefore offers two checks, alone or together:

- **Fingerprint** (`SMARTGUARD_CERT_SHA256`): the certificate must be exactly this one. The check needs no name and ends when the device gets a new certificate.
- **CA** (`SMARTGUARD_CA_FILE` with `SMARTGUARD_TLS_NAME=6151`): the certificate must be signed by the CA and carry the name. It survives a new certificate of the same CA.

Read the fingerprint of the device from inside the home network:

```sh
openssl s_client -connect meier-tobler:443 -tls1_3 </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256
```

Verification is never switched off. A certificate that matches neither check ends every request with the message «Das Zertifikat des SmartGuard passt nicht zur eingestellten Vertrauensstellung».

### Deployment

```yaml
services:
  meiertobler-ui:
    image: mwaeckerlin/meiertobler-ui
    ports:
      - "127.0.0.1:8080:8080"
    environment:
      SMARTGUARD_URL: https://meier-tobler
      SMARTGUARD_CERT_SHA256: "<fingerprint>"
      SMARTGUARD_USERNAME_FILE: /run/secrets/smartguard_username
      SMARTGUARD_PASSWORD_FILE: /run/secrets/smartguard_password
      DATABASE_URL_FILE: /run/secrets/database_url
    secrets: [smartguard_username, smartguard_password, database_url]
    read_only: true
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    restart: unless-stopped
  database:
    image: postgres
    environment:
      POSTGRES_USER: recorder
      POSTGRES_PASSWORD_FILE: /run/secrets/database_password
      POSTGRES_DB: history
    secrets: [database_password]
    volumes:
      - database:/var/lib/postgresql
secrets:
  smartguard_username:
    file: secrets/smartguard_username
  smartguard_password:
    file: secrets/smartguard_password
  database_url:
    file: secrets/database_url
  database_password:
    file: secrets/database_password
volumes:
  database:
```

`secrets/database_url` holds `postgres://recorder:<password>@database/history`. Where every secret holds one value, set `DATABASE_URL=postgres://recorder@database/history` and give the password alone in `DATABASE_PASSWORD_FILE`, the same file the database reads. For MariaDB or MySQL, replace the `database` service with the `mariadb` or `mysql` image (`MARIADB_USER` or `MYSQL_USER`, `…_PASSWORD_FILE`, `…_DATABASE`, volume `/var/lib/mysql`) and write `mysql://recorder:<password>@database/history`, or `mysql://recorder@database/history` with `DATABASE_PASSWORD_FILE`. The service creates its tables on start; the tests run against PostgreSQL, MariaDB and MySQL 8.

The session cookie carries the `Secure` flag, so browsers send it only over HTTPS (and to `localhost`): put the service behind a reverse proxy with TLS, such as `mwaeckerlin/reverse-proxy`, and set `CLIENT_ADDRESS_HEADER=X-Forwarded-For` there. Behind a proxy that serves the interface below a path, set `BASE_PATH` to that path and let the proxy keep it.

### Security trade-offs

- **Login in server memory.** The service keeps the SmartGuard login of every session in its memory, because every request to the device needs it. A restart ends every session. Nothing of it reaches a log, the browser or a disk.
- **Login rate limit.** 10 attempts in 15 minutes per address slow down guessing without locking out a user who mistypes. Behind a reverse proxy without `CLIENT_ADDRESS_HEADER` all users share the address of the proxy and therefore one limit. A proxy like `mwaeckerlin/reverse-proxy` appends the address it saw to `X-Forwarded-For`, after whatever the client sent, so the service counts the last entry (or the entry `TRUSTED_PROXIES` places from the right behind a chain of proxies). Set the header only behind a proxy that writes it, because a client could otherwise send any address.
- **Timeout.** 10 seconds is the timeout the Home Assistant integration uses against the device. A longer timeout lets a hanging device block the queue of every user that long.
- **Cookie without `Secure`.** `SESSION_COOKIE_SECURE=false` lets the session cookie travel over plain HTTP, where anybody on the network path can read and reuse it. It is meant for a closed network only.
- **Issuer over HTTP.** The service accepts an `http://` issuer. Then the discovery document, the signing keys, the client secret, the authorization code and the ID token all travel over the same unencrypted connection, so whoever can change that traffic can also replace the keys the signature is checked against, and sign in as anybody. An `http://` issuer is safe only on a network that no untrusted party can reach, such as the overlay network of the swarm. `OIDC_JWKS_FILE` pins the signing keys: forged keys then fail, while the client secret and the code still travel readable.
- **One origin for several services.** Served below a path such as `http://swarm-01/meiertobler/`, the interface shares its origin with every other service of that host. A script of any of them can call this interface in the user's browser and read the CSRF token from `/meiertobler/api/session`. A host name of its own isolates the interface.
- **Login request.** The login carries no CSRF token, because there is no session yet; it needs the JSON content type, which a form of a foreign site cannot send without the browser asking this service first.
- **Session timeouts.** 30 minutes idle and 12 hours in total limit how long a forgotten browser keeps access to the heating.
- **Security headers.** Every answer carries a content security policy that allows only the service's own scripts and WebAssembly, `X-Frame-Options: DENY`, `nosniff` and `no-referrer`; API answers are not cached.

## Development

The product is Rust only: an Axum backend (`crates/server`), a Leptos frontend compiled to WebAssembly and built into the binary (`crates/frontend`, `crates/frontend/static`), the datapoint catalogue (`crates/catalogue`), the translations (`crates/i18n`) and the fake SmartGuard for the tests (`crates/fake`). Everything builds in the image; the host needs Docker, Node.js and the Playwright browsers.

```sh
npm install
npm run setup:browsers
npm test
```

| Command | Effect |
| --- | --- |
| `npm run build` | builds the image `mwaeckerlin/meiertobler-ui` |
| `npm start` | starts it with the settings of the environment |
| `npm run lock` | writes `Cargo.lock` from the build container |
| `npm run build:doc` | renders the PlantUML diagrams of the documents |
| `npm test` | runs every test that has not passed on its current inputs ([TESTS.md](TESTS.md)) |
| `npm run test:list` | lists every test with its ID and state |
| `npm run test:clean` | removes a test stack left behind |

`crates/catalogue/datapoints.json` is the catalogue of the manufacturer document; [its README](crates/catalogue/README.md) names the source.

## Internals

- **The browser never talks to the device.** The backend accepts only datapoints and parts the catalogue names, validates every write, sends one request at a time and classifies every failure; the frontend translates the code of a failure into a sentence.
- **The API has no history.** The device answers 404 for every history, statistics or event path tried and 501 for the datapoint listings, so the recorder samples the graph datapoints into a database.
- **Device answers that differ from the document** are interpreted, not rejected: 2053 sends a boolean where the document names an integer, a missing sensor reads −273.15 °C, and a datapoint may be refused or not offered on an installation.
- **Paths.** Controller datapoints lie below `/api/v1/1001/<serial>/datapoints/<id>`, the parts below `/api/v1/1001/<serial>/<subsystem>/<instance>/…`. The path scheme 100000 + id on the controller that the Home Assistant integration uses answers 403 on the measured device and is not used.
