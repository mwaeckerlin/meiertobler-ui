# Tests

Reader: the developer of meiertobler-ui. Every feature of [FEATURES.md](FEATURES.md) has its tests here, each with its execution ID of `tests/run.mjs`.

## Running

```sh
npm test
```

`npm test` runs every test that has not passed on its current inputs; the result of each test stays in `artifacts/journal.json` until a file it depends on changes. `npm run test:list` lists every test with its position, ID, state and prerequisites. `node tests/run.mjs --from <id|position> --to <id|position>` runs a range, `--only <prefix>` a group (`npm run test:unit`, `test:store`, `test:e2e`, `test:audit`, …) and may be given several times, `--force` every selected test again, `--repeat <n>` every selected browser test n times in one run (one failed repetition fails the test). An interrupted run resumes with the tests that have not passed. The heavy groups build images and start the compose stack `tests/compose.yml` under the project name `meiertobler-ui-test-<checkout>` on free ports; the runner removes the stack, its volumes and the test images' containers at the end, also after a failure.

Prerequisites: `image:build` for `image:contract`, `store:*` and every `e2e:*` test. Browser tests run in the variants `chromium` and `firefox`, each with its own ID `e2e:<browser>:<file>:<title>`.

## e2e frontend

- **F2** `tests/e2e/login.spec.ts` › F2 login with the SmartGuard login opens the overview — good login, cookie `HttpOnly` and `SameSite=Strict`, no password in browser storage
- **F2** `tests/e2e/login.spec.ts` › F2 a refused login shows the reason and stays on the login — bad password
- **F2** `tests/e2e/login.spec.ts` › F2 logout ends the session — logout, reload, `/api/session` 401
- **F2** `tests/e2e/login.spec.ts` › F2 an idle session expires and the login says so — idle timeout of 1m, the shortest a setting allows; after 95s, past the sweep, the login page names the reason
- **F2** `tests/e2e/login.spec.ts` › F2 a login the device no longer accepts ends the session with the reason — device answers 401
- **F2** `tests/e2e/login.spec.ts` › F2 a read that meets the session after the refusal names the refusal — a read of the browser itself ends the session at the server (401 `device_login_refused`), then the click on «Alle Werte neu lesen» sends every read on a session that is gone; the login page still names the refusal
- **F2**, **F10** `tests/e2e/login.spec.ts` › F10 an unreachable device is named, and login attempts are rate limited — device down, fourth attempt refused
- **F3** `tests/e2e/pages.spec.ts` › F3 every unit page reads every datapoint of the catalogue — every part, enabled and disabled, and another heat pump model; row count equals the catalogue, every row read from the device
- **F3** `tests/e2e/pages.spec.ts` › F3 values are shown with unit, range and every device quirk as a state — boolean for 2053, −273.15 °C, kW, range text
- **F4** `tests/e2e/pages.spec.ts` › F4 the system page shows identity, versions and the configuration of every unit — identity, firmware 1.15.4, 1101 = 1007, enabled and disabled parts, navigation without disabled parts, other model page
- **F5** `tests/e2e/write.spec.ts` › F5 a number is validated, confirmed, written and read back — out of range refused with nothing sent; 21.5 written, POST body checked, read back, kept after reload
- **F5** `tests/e2e/write.spec.ts` › F5 an option is chosen from the list of the document — option list and order, write of 5004
- **F5** `tests/e2e/write.spec.ts` › F5 a switch writes a boolean — 3106 true
- **F5** `tests/e2e/write.spec.ts` › F5 cancel sends nothing
- **F5**, **F10** `tests/e2e/write.spec.ts` › F5 a value the device refuses is reported and the old value stays
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in postgres — every graph drawn from PostgreSQL history, crosshair, the crosshair still there after the next drawing of the charts, table, periods
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in mariadb — the same with MariaDB, address without password plus `DATABASE_PASSWORD_FILE`
- **F6**, **F7**, **F8** `tests/e2e/graphs.spec.ts` › F7 F8 graphs from the recorder history in mysql — the same with MySQL 8
- **F6**, **F7**, **F9** `tests/e2e/graphs.spec.ts` › F7 F9 graphs without recorder show the values since the page opened — live graphs, tiles, alarm, the note of 2053 below its value
- **F10** `tests/e2e/failures.spec.ts` › F10 an answer slower than the timeout is reported as such — the message names the timeout in whole seconds («3 Sekunden»)
- **F10** `tests/e2e/failures.spec.ts` › F10 a read the browser loses in the network is sent once more — the browser aborts the first read of 5201 as on a network change; the row shows the value and no message
- **F10** `tests/e2e/failures.spec.ts` › F10 a dropped connection is reported as an unreachable device — the fake drops the connection of this one datapoint only, so the recorders of the other variants do not take the drop
- **F10**, **F12** `tests/e2e/login.spec.ts` › F10 a certificate that does not match the trust is named
- **F11** `tests/e2e/login.spec.ts` › F11 the interface switches between German and English
- **F16**, **F17**, **F18** `tests/e2e/oidc.spec.ts` › F16 F18 sign-in through Authentik opens the overview below the base path — real Authentik 2026.8.4 in the stack, user in group Home, cookie path `/meiertobler/` without `Secure`, links and unit pages below the prefix
- **F16** `tests/e2e/oidc.spec.ts` › F16 a user outside the group Home is refused by Authentik — policy binding at the provider
- **F16** `tests/e2e/oidc.spec.ts` › F16 the service refuses a user without the required group — `OIDC_REQUIRED_GROUP` on a provider without binding
- **F16** `tests/e2e/oidc.spec.ts` › F16 a tampered state is refused
- **F16**, **F2** `tests/e2e/oidc.spec.ts` › F16 an expired session shows the login with the reason — idle timeout of 1m; the wait of 95s lets the sweep of every 30s run, the login still names the expiry
- **F16** `tests/e2e/oidc.spec.ts` › F16 logout ends the session here and at the provider — end-session endpoint of Authentik, local session 401
- **F17** `tests/e2e/login.spec.ts` › F2 F17 login with the SmartGuard login opens the overview — default cookie with `Secure` and path `/`
- **F19** `tests/e2e/changes.spec.ts` › F19 a write through the interface appears in the changes with its user — two writes on PostgreSQL, «Zuletzt geändert … von ‹user›» under the field, «Verlauf» opens the filtered log, old → new with unit, user
- **F19** `tests/e2e/changes.spec.ts` › F19 a change on the device appears as outside after the next settings round — a change on the panel of the fake, «extern» with the span «zwischen …»
- **F20** `tests/e2e/changes.spec.ts` › F20 the settings dialog changes an interval at once, shows its source and resets to the variable — «aus der Variable», «Vorgabe» with an empty field and the placeholder «unbefristet», a refused interval and a refused retention of 1s with the German sentence of their reason, «aus dem Dialog», the system page shows the new interval, «Auf Vorgabe zurücksetzen» for a setting without variable, reset to the variable, the change in the log with its user
- **F20** `tests/e2e/changes.spec.ts` › F20 with SETTINGS_DIALOG=false the dialog is hidden and the API refuses changes — MySQL variant with the dialog off: «System» names the reason, no fields, POST answers 403 `settings_dialog_off`
- **F16**, **F19**, **F20** `tests/e2e/oidc.spec.ts` › F16 F19 F20 the change log names the OIDC user, and only OIDC_ADMIN_GROUP may change the settings — the Authentik user `home-user` in the change log below the base path; outside the group `Admins` the fields are disabled and POST answers 403 `settings_forbidden`
- **F16**, **F20** `tests/e2e/oidc.spec.ts` › F16 F20 a member of OIDC_ADMIN_GROUP changes the settings — the Authentik user `admin-user` in the groups Home and Admins saves an interval, sees it in the log with his name and resets it

## e2e backend/API

- **F2**, **F12** `crates/server/tests/proxy.rs` › trust_by_pin_and_by_ca_with_the_common_name — pin, CA with CN=6151, wrong name, wrong pin, other CA, both (ID `rust:unit`)
- **F2** `crates/server/tests/proxy.rs` › login_session_cookie_logout_and_rate_limit — cookie flags, CSRF on logout, rate limit, no password in answers
- **F2** `crates/server/tests/proxy.rs` › session_expires_when_idle
- **F2** `crates/server/tests/proxy.rs` › forged_forwarded_addresses_share_the_limit — a forged first entry of `X-Forwarded-For` does not escape the limit; the entry of the proxy counts
- **F5** `crates/server/tests/proxy.rs` › every_writable_datapoint_writes_and_refuses_its_boundary — all 32 writable datapoints: a valid value at the boundary written and read back, the value beyond refused and never sent; 2052 as a boolean, as the device takes it
- **F1**, **F3** `crates/server/tests/proxy.rs` › reads_interpret_what_the_device_sends — 2053, −273.15, unknown datapoints and units never reach the device, 404 of the device
- **F4** `crates/server/tests/proxy.rs` › units_follow_their_configuration — 17 configurations, 1101 = 1007
- **F5** `crates/server/tests/proxy.rs` › writes_are_validated_sent_and_read_back — CSRF, every refusal reason, nothing sent on refusal, body and content of the POST, each type, refused value
- **F10** `crates/server/tests/proxy.rs` › device_failures_are_told_apart — timeout, dropped connection of one path while another path still answers, 401 ends the session and every later request of that cookie, a session read, a datapoint and the latest changes, answers `device_login_refused`, unreachable device
- **F13** `crates/server/tests/proxy.rs` › requests_are_paced_one_at_a_time
- **F13**, **F20** `crates/server/tests/proxy.rs` › a_shorter_gap_applies_to_a_waiting_request — a request that waits out a gap of a day goes on as soon as the gap is set to 0
- **F8**, **F9** `crates/server/tests/proxy.rs` › history_without_recorder_is_inactive
- **F17**, **F18** `crates/server/tests/proxy.rs` › base_path_and_cookie_flags — `Secure` and path `/` by default; below `/meiertobler/` without `Secure`, nothing outside the prefix, the page with its `<base>` at `/meiertobler/`, `/meiertobler/?login_error=…`, `/meiertobler` and a page path below
- **F16** `crates/server/tests/proxy.rs` › oidc_mode_disables_the_form_and_refuses_a_foreign_state — login form refused, forged state, unreachable provider
- **F15** `crates/server/tests/proxy.rs` › reads_interpret_what_the_device_sends, device_failures_are_told_apart, writes_are_validated_sent_and_read_back — the fake answers like the measured device and simulates 401, 404, a refused value, a slow answer and a dropped connection; it records every request

## contract/data-flow

- **F8** `crates/server/tests/store.rs` › raw_samples_aggregation_and_retention — raw query, 15-minute minimum, average, maximum, no bucket twice, raw and aggregate retention (IDs `store:postgres`, `store:mariadb`, `store:mysql`)
- **F7**, **F8** `crates/server/tests/store.rs` › aggregate_view_includes_the_latest_samples — the buckets since the last aggregation come from the raw samples
- **F8** `crates/server/tests/store.rs` › schema_survives_a_reconnect
- **F8** `crates/server/tests/store.rs` › password_from_its_own_secret_file — address without password plus `DATABASE_PASSWORD_FILE` opens PostgreSQL and MariaDB; both together are refused without showing the password
- **F8** `crates/server/tests/store.rs` › recorder_samples_the_fake_into_history — discovery, series of the parts in use only, a round from the fake into the database, the history answer with a gap for the missing sensor
- **F8** `crates/server/tests/store.rs` › retention_is_unlimited_without_a_setting — without a retention, samples and 15-minute values stay after 20 years, and the aggregation still runs
- **F19** `crates/server/tests/store.rs` › settings_history_and_change_log — first read, unchanged value, change from outside with its span, write through the tool with its user, a recorder read older than the write dropped, no second entry, the same value written again, newest first, filters, pages, parts and datapoints of the log, latest change per datapoint, a boolean, retention only when set (IDs `store:postgres`, `store:mariadb`, `store:mysql`)
- **F19** `crates/server/tests/store.rs` › writes_through_the_tool_and_changes_outside_reach_the_change_log — the settings round of the recorder against the fake, a write through the API with its user, no outside entry for it, a panel change of the fake seen as outside, `/api/changes` with filters and keys, `/api/changes/latest`
- **F19** `crates/server/tests/store.rs` › a_write_names_the_value_it_replaces_on_the_device — stored 17.5, the panel sets 22, the user writes 17.5: the change on the panel, then the write 22 → 17.5; a write of 25 then replaces 17.5
- **F19** `crates/server/tests/store.rs` › writes_the_device_does_not_confirm_are_logged_with_their_user — a device that reports another value (`differs`, with the value sent), a read-back that times out (`readback_failed`); neither appears again as outside
- **F19** `crates/server/tests/store.rs` › a_write_missing_from_the_change_log_says_so_without_the_database_error — `change_log_failed`, no database message in the answer
- **F19** `crates/server/tests/store.rs` › a_settings_round_and_a_write_at_the_same_time_log_the_write_once — the write starts while the round waits for a slow read, waits for the round and is logged once
- **F8**, **F19**, **F20** `crates/server/tests/store.rs` › a_database_of_version_1_0_0_opens_with_its_history — the schema and data of 1.0.0 open, the history stays, version 2, the new tables work
- **F20** `crates/server/tests/store.rs` › dialog_values_are_stored_and_logged — values stored, replaced and removed, each change in the log under `service` with its user
- **F20** `crates/server/tests/store.rs` › the_settings_dialog_takes_precedence_and_can_be_switched_off — variable and default as sources, a refused value as code with setting, value and bounds, every lockout value refused and none stored, CSRF, the dialog value in effect at once for the recorder interval and the device timeout, reset to the variable, the changes in the log newest first with old and new value; with the dialog off stored values ignored and 403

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
- **F2** `crates/server/src/session.rs` › a_swept_session_still_reads_as_expired — after the sweep the login leaves memory and the session reads as expired, a logout reads as unknown, the id is kept no longer than a session may last
- **F2** `crates/server/src/session.rs` › a_refused_session_names_the_refusal_to_every_later_request — after a refusal every later touch of the id reads as refused, also after the sweep and a second refusal, an unknown id stays unknown, the id is kept no longer than a session may last
- **F8** `crates/server/src/recorder.rs` › placeholders_per_dialect, secrets_lose_their_line_end
- **F7** `crates/server/src/recorder.rs` › long_series_are_thinned — at most `HISTORY_MAX_POINTS` per series, minimum and maximum kept
- **F12**, **F13** `crates/server/src/settings.rs` › database_address_never_prints — `Debug` redacts the database address; defaults of `TRUSTED_PROXIES`, `HISTORY_MAX_POINTS`, `SETTINGS_INTERVAL`, `CHANGES_RETENTION` and `SETTINGS_DIALOG`; durations above 1000 years name their setting
- **F20**, **F8** `crates/server/src/operating.rs` › dialog_before_variable_before_default, every_retention_is_unlimited_by_default, the_dialog_is_checked_like_the_variables
- **F20**, **F2**, **F13** `crates/server/src/operating.rs` › sessions_last_at_least_a_minute, device_timeout_between_a_second_and_five_minutes, request_gap_at_most_a_minute, intervals_between_a_second_and_a_day, a_set_retention_keeps_at_least_a_day — every bound at both sides, `SESSION_MAX_AGE` not below `SESSION_IDLE_TIMEOUT`
- **F20** `crates/server/src/operating.rs` › a_stored_value_that_no_longer_fits_the_variables_does_not_stop_the_start — the stored `SESSION_MAX_AGE=1h` with the later variable `SESSION_IDLE_TIMEOUT=2h` and an invalid stored value are left out, the rest of the dialog applies (`usable_dialog`, which the start uses); a_raised_idle_timeout_names_the_idle_timeout
- **F16**, **F20** `crates/server/src/oidc.rs` › the_admin_group_decides_who_may_change_the_settings — member, other user, token without groups, exact name, no group set
- **F19** `crates/i18n/src/lib.rs` › values_without_a_datapoint_read_as_plain_values — numbers, yes/no, text and nothing without debug notation
- **F16** `crates/server/src/oidc.rs` › hmac_is_never_accepted, pending_sign_ins_are_bounded
- **F11** `crates/i18n/src/lib.rs` › both_languages_have_the_same_keys_and_no_empty_text, placeholders_match, swiss_spelling, interface_texts_differ_between_languages, every_catalogue_name_and_label_is_translated, format_replaces_placeholders

## unit frontend

- **F11** `tests/i18n.mjs` › every key the frontend uses and every backend error code has a text in both languages (ID `i18n`)
- **F14** `tests/cause.test.mjs` › a failed store run names the panicking test and its message, a run without a panic names its last error line or the exit code (ID `runner`)
- **F1**, **F14** `tests/docs.mjs` › every setting in the README table, every feature with a test, version in CHANGELOG and Cargo.toml, workarounds before their review date (ID `docs`)

## security

- **F14** `tests/run.mjs` › audit:cargo — `cargo audit --deny warnings` on `Cargo.lock`
- **F14** `tests/run.mjs` › audit:npm — `npm audit` of the test tooling
