# Tests

Reader: the developer of meiertobler-ui. Every feature of [FEATURES.md](FEATURES.md) has its tests here, each with its execution ID of `tests/run.mjs`.

## Running

```sh
npm test
```

`npm test` runs every test that has not passed on its current inputs; the result of each test stays in `artifacts/journal.json` until a file it depends on changes. `npm run test:list` lists every test with its position, ID, state and prerequisites. `node tests/run.mjs --from <id|position> --to <id|position>` runs a range, `--only <prefix>` a group (`npm run test:unit`, `test:store`, `test:e2e`, `test:audit`, …), `--force` every selected test again. An interrupted run resumes with the tests that have not passed. The heavy groups build images and start the compose stack `tests/compose.yml` under the project name `meiertobler-ui-test-<checkout>` on free ports; the runner removes the stack, its volumes and the test images' containers at the end, also after a failure.

Prerequisites: `image:build` for `image:contract`, `store:*` and every `e2e:*` test. Browser tests run in the variants `chromium` and `firefox`, each with its own ID `e2e:<browser>:<file>:<title>`.

## e2e frontend

- **F2** `tests/e2e/login.spec.ts` › F2 login with the SmartGuard login opens the overview — good login, cookie `HttpOnly` and `SameSite=Strict`, no password in browser storage
- **F2** `tests/e2e/login.spec.ts` › F2 a refused login shows the reason and stays on the login — bad password
- **F2** `tests/e2e/login.spec.ts` › F2 logout ends the session — logout, reload, `/api/session` 401
- **F2** `tests/e2e/login.spec.ts` › F2 an idle session expires and the login says so — idle timeout of 4s, reason on the login page
- **F2** `tests/e2e/login.spec.ts` › F2 a login the device no longer accepts ends the session with the reason — device answers 401
- **F2**, **F10** `tests/e2e/login.spec.ts` › F10 an unreachable device is named, and login attempts are rate limited — device down, fourth attempt refused
- **F3** `tests/e2e/pages.spec.ts` › F3 every unit page reads every datapoint of the catalogue — every part, enabled and disabled, and another heat pump model; row count equals the catalogue, every row read from the device
- **F3** `tests/e2e/pages.spec.ts` › F3 values are shown with unit, range and every device quirk as a state — boolean for 2053, −273.15 °C, kW, range text
- **F4** `tests/e2e/pages.spec.ts` › F4 the system page shows identity, versions and the configuration of every unit — identity, firmware 1.15.4, 1101 = 1007, enabled and disabled parts, navigation without disabled parts, other model page
- **F5** `tests/e2e/write.spec.ts` › F5 a number is validated, confirmed, written and read back — out of range refused with nothing sent; 21.5 written, POST body checked, read back, kept after reload
- **F5** `tests/e2e/write.spec.ts` › F5 an option is chosen from the list of the document — option list and order, write of 5004
- **F5** `tests/e2e/write.spec.ts` › F5 a switch writes a boolean — 3106 true
- **F5** `tests/e2e/write.spec.ts` › F5 cancel sends nothing
- **F5**, **F10** `tests/e2e/write.spec.ts` › F5 a value the device refuses is reported and the old value stays
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in postgres — every graph drawn from PostgreSQL history, crosshair, table, periods
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in mariadb — the same with MariaDB, address without password plus `DATABASE_PASSWORD_FILE`
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in mysql — the same with MySQL 8
- **F6**, **F7**, **F9** `tests/e2e/graphs.spec.ts` › F7 F9 graphs without recorder show the values since the page opened — live graphs, tiles, alarm
- **F10** `tests/e2e/failures.spec.ts` › F10 an answer slower than the timeout is reported as such
- **F10** `tests/e2e/failures.spec.ts` › F10 a dropped connection is reported as an unreachable device
- **F10**, **F12** `tests/e2e/login.spec.ts` › F10 a certificate that does not match the trust is named
- **F11** `tests/e2e/login.spec.ts` › F11 the interface switches between German and English
- **F16**, **F17**, **F18** `tests/e2e/oidc.spec.ts` › F16 F18 sign-in through Authentik opens the overview below the base path — real Authentik 2026.8.4 in the stack, user in group Home, cookie path `/meiertobler/` without `Secure`, links and unit pages below the prefix
- **F16** `tests/e2e/oidc.spec.ts` › F16 a user outside the group Home is refused by Authentik — policy binding at the provider
- **F16** `tests/e2e/oidc.spec.ts` › F16 the service refuses a user without the required group — `OIDC_REQUIRED_GROUP` on a provider without binding
- **F16** `tests/e2e/oidc.spec.ts` › F16 a tampered state is refused
- **F16** `tests/e2e/oidc.spec.ts` › F16 an expired session shows the login with the reason
- **F16** `tests/e2e/oidc.spec.ts` › F16 logout ends the session here and at the provider — end-session endpoint of Authentik, local session 401
- **F17** `tests/e2e/login.spec.ts` › F2 F17 login with the SmartGuard login opens the overview — default cookie with `Secure` and path `/`

## e2e backend/API

- **F2**, **F12** `crates/server/tests/proxy.rs` › trust_by_pin_and_by_ca_with_the_common_name — pin, CA with CN=6151, wrong name, wrong pin, other CA, both (ID `rust:unit`)
- **F2** `crates/server/tests/proxy.rs` › login_session_cookie_logout_and_rate_limit — cookie flags, CSRF on logout, rate limit, no password in answers
- **F2** `crates/server/tests/proxy.rs` › session_expires_when_idle
- **F2** `crates/server/tests/proxy.rs` › forged_forwarded_addresses_share_the_limit — a forged first entry of `X-Forwarded-For` does not escape the limit; the entry of the proxy counts
- **F5** `crates/server/tests/proxy.rs` › every_writable_datapoint_writes_and_refuses_its_boundary — all 32 writable datapoints: a valid value at the boundary written and read back, the value beyond refused and never sent; 2052 as a boolean, as the device takes it
- **F1**, **F3** `crates/server/tests/proxy.rs` › reads_interpret_what_the_device_sends — 2053, −273.15, unknown datapoints and units never reach the device, 404 of the device
- **F4** `crates/server/tests/proxy.rs` › units_follow_their_configuration — 17 configurations, 1101 = 1007
- **F5** `crates/server/tests/proxy.rs` › writes_are_validated_sent_and_read_back — CSRF, every refusal reason, nothing sent on refusal, body and content of the POST, each type, refused value
- **F10** `crates/server/tests/proxy.rs` › device_failures_are_told_apart — timeout, dropped connection, 401 ends the session, unreachable device
- **F13** `crates/server/tests/proxy.rs` › requests_are_paced_one_at_a_time
- **F8**, **F9** `crates/server/tests/proxy.rs` › history_without_recorder_is_inactive
- **F17**, **F18** `crates/server/tests/proxy.rs` › base_path_and_cookie_flags — `Secure` and path `/` by default; below `/meiertobler/` without `Secure`, nothing outside the prefix, `<base>` of the page
- **F16** `crates/server/tests/proxy.rs` › oidc_mode_disables_the_form_and_refuses_a_foreign_state — login form refused, forged state, unreachable provider
- **F15** `crates/server/tests/proxy.rs` › reads_interpret_what_the_device_sends, device_failures_are_told_apart, writes_are_validated_sent_and_read_back — the fake answers like the measured device and simulates 401, 404, a refused value, a slow answer and a dropped connection; it records every request

## contract/data-flow

- **F8** `crates/server/tests/store.rs` › raw_samples_aggregation_and_retention — raw query, 15-minute minimum, average, maximum, no bucket twice, raw and aggregate retention (IDs `store:postgres`, `store:mariadb`, `store:mysql`)
- **F7**, **F8** `crates/server/tests/store.rs` › aggregate_view_includes_the_latest_samples — the buckets since the last aggregation come from the raw samples
- **F8** `crates/server/tests/store.rs` › schema_survives_a_reconnect
- **F8** `crates/server/tests/store.rs` › password_from_its_own_secret_file — address without password plus `DATABASE_PASSWORD_FILE` opens PostgreSQL and MariaDB; both together are refused without showing the password
- **F8** `crates/server/tests/store.rs` › recorder_samples_the_fake_into_history — discovery, series of the parts in use only, a round from the fake into the database, the history answer with a gap for the missing sensor

## image/compose contract

- **F14**, **F12** `tests/run.mjs` › image:contract — not root, no shell, entrypoint, size, start without trust fails and names both settings
- **F14** `tests/run.mjs` › compose — both compose files are valid

## unit backend

- **F1** `crates/catalogue/src/lib.rs` › catalogue_holds_the_document, unit_paths, validation_of_each_type, interpretation_tolerates_the_device (ID `rust:unit`)
- **F7** `crates/catalogue/src/graphs.rs` › keys_round_trip, counters_per_model, recorded_series_follow_enabled_units
- **F12**, **F13** `crates/server/src/settings.rs` › durations, trust_is_required_and_named, device_address_must_be_https, recorder_needs_both_files
- **F16**, **F17**, **F18** `crates/server/src/settings.rs` › base_path_and_cookie, oidc_needs_its_settings_and_the_device_login
- **F16** `crates/server/src/oidc.rs` › pkce_challenge_of_rfc_7636, issuers_compare_without_trailing_slash, error_codes_reach_the_login_page
- **F2** `crates/server/src/session.rs` › session_lifecycle, idle_and_absolute_timeouts, credentials_never_print, rate_limit_per_client
- **F8** `crates/server/src/recorder.rs` › placeholders_per_dialect, secrets_lose_their_line_end
- **F7** `crates/server/src/recorder.rs` › long_series_are_thinned — at most `HISTORY_MAX_POINTS` per series, minimum and maximum kept
- **F12**, **F13** `crates/server/src/settings.rs` › database_address_never_prints — `Debug` redacts the database address; defaults of `TRUSTED_PROXIES` and `HISTORY_MAX_POINTS`; durations above 1000 years name their setting
- **F16** `crates/server/src/oidc.rs` › hmac_is_never_accepted, pending_sign_ins_are_bounded
- **F11** `crates/i18n/src/lib.rs` › both_languages_have_the_same_keys_and_no_empty_text, placeholders_match, swiss_spelling, interface_texts_differ_between_languages, every_catalogue_name_and_label_is_translated, format_replaces_placeholders

## unit frontend

- **F11** `tests/i18n.mjs` › every key the frontend uses and every backend error code has a text in both languages (ID `i18n`)
- **F1**, **F14** `tests/docs.mjs` › every setting in the README table, every feature with a test, version in CHANGELOG and Cargo.toml, workarounds before their review date (ID `docs`)

## security

- **F14** `tests/run.mjs` › audit:cargo — `cargo audit --deny warnings` on `Cargo.lock`
- **F14** `tests/run.mjs` › audit:npm — `npm audit` of the test tooling
