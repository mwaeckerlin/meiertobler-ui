# Bugs

## Fixed in 1.0.15

### A chart moved the drop target while a card was being dragged

On a narrow dashboard, charts grew as their readings arrived. The card followed the pointer, but a different row could move under it before release. The dashboard now holds the row heights during the drag. Moving the grip to the edge scrolls the page. The insertion marker shows where the card will land.

### The chart editor lost the circuit number and showed an empty selection

The installation name «Heizen/Kühlen» appeared without the number 60, so searching for 60 found nothing. The editor now includes the circuit number in its search. Opening a built-in status chart also used to show zero selected series while the chart displayed several. The editor starts with the series displayed by that chart.

## Fixed in 1.0.10

### The heat pump appeared to be heating the hot water while the tank heater was on

On heat pumps without an explicit hot water status, the cost report used the rise in tank temperature to infer the use of the heat pump. The tank’s electric immersion heater can also cause that rise. When it was on during the temperature comparison, the heat pump electricity now appears under Unassigned. Its consumption stays in the total.

### A background refresh interrupted keyboard use in a chart

When a new history response replaced the chart, the selected time jumped back to the latest reading and a focused series switch lost focus. The chart now restores the selected time and focused control if the refresh replaced that control while it was in use.

## Fixed in 1.0.9

### The phone menu and SmartGuard name took separate rows with a wider system font

At 390 pixels and double text size, the menu and brand fitted on the first row with Noto Sans. With DejaVu Sans the brand dropped below the menu. The header now shares the remaining width between the menu padding and the surrounding gaps. The device status and account keep their own row below.

Opening the status or account menu on the same phone exposed another problem. Each panel required more width than the phone provided. The panels now fit the window. On a narrow phone the navigation gives «Raumtemperatur» the full width of the link and places its icon above it when needed.

### The period selector cut off «30 Tage» on a narrow phone

At 320 pixels the overview tried to fit all four period buttons on one row. Only the first button reserved enough space for its label. The selector now uses two columns when space is tight and gives each label its full width on larger screens.

## Fixed in 1.0.8

### Device details could move Open settings during a click

On System, the controller identity, versions and recorder status loaded above Open settings. The link moved by 160 pixels during a press in Firefox and Chromium. It now sits beside the page title, above the export form and device details.

### Enlarged text overlapped the overview controls

With text enlarged to 200%, Customize overview covered the title on a 390-pixel phone. At 1024 and 1280 pixels the period selector covered the description of the recorded data. The title, description and controls now have room to wrap into separate rows.

### Export choices extended beyond the screen at large text sizes

At 768 pixels with text enlarged to 200%, the introduction occupied 416 pixels and left too little room for the export choices. Some choices extended 67 pixels beyond the screen. The introduction and choices now stack when their text needs that space.

### A row disappearing above a chart interrupted the first click on Data series

On a 430-pixel phone, the grid card became 30 pixels shorter when the controller reported that the SmartGuard operating mode was unavailable. The energy card grew by 92 pixels when the first hourly cost report arrived. A new fault message also moved the charts down. These updates still appear immediately. A pressed chart control stays in place until the reader releases it or drags away.

## Fixed in 1.0.7

### A live reading moved the chart table during a click

A note about a changed room temperature setpoint pushed the Table control 50 pixels down while the mouse button was held. Releasing the button over the note left the table closed. The overview continues reading the installation while a chart control is pressed. It keeps the control under the pointer and draws the latest readings after release. The mouse wheel still scrolls the page.

### Heating limits overlapped on narrow charts

At 400 pixels, the normal and reduced minimum flow temperature labels covered each other. The chart looked for a free position in fixed steps and could reuse an occupied position. It now measures the text and keeps each name closer to its own line than to any other temperature. Where all names fit, each has a small background that keeps the readings from crossing its letters. Otherwise, the legend lists each name and temperature. On a phone with large text, each name gets the full width of its legend entry. Each limit line stays at its own temperature. Two fingers can zoom the page from the plot.

### Download moved when the installation reported its status

On a 390-pixel phone, the first status reading could reach the page while the user held down Download. The header changed height by 48 pixels, which moved the button away from the pointer before release. The loading indicator now takes the same space as the healthy status symbol. If a fault needs more space, the header can show the account button as an icon so the fault message stays visible. The account menu shows the full user name. The pressed button stays in place until release, and dragging outside it cancels the click.

## Fixed in 1.0.6

### Some tariff prices disappeared after selecting a city tariff

In Chromium, applying a tariff could leave the price, name and tax fields with zero width and height. The tariff group remained visible. Its individual rows and fields each measured their own width for layout. The fields now use the width of their group. They remain editable when a tariff changes the number of fields.

### The header switched to the phone menu on a desktop

With DejaVu Sans at the default text size, the links, device status and account needed more horizontal space than the header allowed at 1280 pixels. A vertical scrollbar reduced the available width further. The desktop header now uses less padding between page links. On phones, the menu and account buttons also use less horizontal padding while retaining their height.

## Fixed in 1.0.5

### Values at the ends of two curves could overlap

Firefox measured an endpoint value with its old text outline at 25 pixels high. Two equal readings could place their labels just 21 pixels apart. The chart now draws plain text and leaves at least 28 pixels between their baselines at the standard font size. The spacing scales with the font.

### The download failed in a read-only container without a database

An export needs a writable file while the service prepares the download. A database-free container with a read-only root filesystem had no writable data directory. It could show current readings but could not assemble their export. The image now declares `/data` as a volume. Docker supplies the writable directory even when no database or named data volume is configured.

### Download moved during a click on the System page

The device identity and version cards expanded as their readings arrived. In Firefox this moved Download below the pointer between pressing and releasing the mouse button. The service received no export request. The export now appears directly below the System heading, above both cards.

### Earlier temperature readings disappeared after a change of recording interval

A recording with five-minute samples followed by three-second samples showed only the recent temperature curve. The stored measurements were intact. The chart took the median interval across the whole period and classified the older five-minute steps as outages. Each older reading then started a new line segment. A segment containing a single point had no visible stroke.

The chart keeps readings on both sides of an interval change, breaks the line at known interruptions and draws an isolated measurement as a dot.

## Fixed in 1.0.4

### Abbreviation explanations missing from energy totals and the export notice

The totals inside and below the energy cost chart and its bar tooltips displayed CHF without its expansion. The System notice about exports without a database also displayed CSV and JSON as plain text. These texts now use the existing glossary through SVG titles and HTML abbreviation elements and retain their original wording and amounts.

Regression: the existing chart typography case checks the CHF expansion in the drawn totals, the series totals below the chart and a bar tooltip. The existing export-without-database case checks the CSV and JSON expansions in the notice.

### Energy comparison table split words and amounts on phones

The actual 390-pixel dark view split consumer names, column headings, totals and percentages across short lines. Its 30rem table minimum allowed the global word-breaking rule to compress seven comparison columns. The table now takes its minimum width from its complete contents and uses the existing horizontal scroll area. All columns, amounts and right alignment remain available at the selected font size. Printed consumer rows align translated labels and right-aligned values in shared columns, so paper needs no horizontal scrolling. Incomplete-price notes stay below their amount. Status dots now belong to readings and the part-status cells; unassigned energy cells retain their text, dash and accessible label without a repeated status dot.

Regression: the existing F7 F24 F30 font/theme/print-media case checks all seven columns and unchanged row contents, text-run line counts, reachable first and last columns, and labelled unknown cells at desktop and phone widths in both themes and normal/doubled base font. Print-media assertions retain the same row contents, match every value label to its column, and check complete row width, shared numeric alignment and the existing font size. A dedicated negative source variant restores only the original 30rem table minimum; status markers remain corrected, so failure reaches the text-wrapping assertion.

### Full recording expanded monitoring labels

The recorder inventory now contains every readable catalogue point. The generic missing-sensor loop also exposed each newly recorded point as a Prometheus label combination; the largest-installation regression measured 526 series against its unchanged limit below 500. The missing-sensor family now uses its established monitoring input inventory. Every previous flag and named family is retained, while complete recording and monitor/export snapshots remain unchanged. No extra device request is added.

Regression: the unchanged `metrics::tests::cardinality` and the new complete flag-inventory/snapshot case. Negative proof disables only that label filter.

### Incomplete current-readings export

The former current area contained only the recorder monitor inventory. The fresh capture now reads the complete discovered catalogue inventory before opening a database transaction. Raw answers, interpreted states and individual times are retained; the old monitor representation remains under `recorder_snapshot`. The full-inventory, raw-mode, failure, cancellation and credential-redaction regressions are written.

### Chart controls overflowed narrow cards

The plot's 30rem SVG minimum width also applied to the small series colour marker. Its grid column expanded, pushing names beyond the card. The open selection preceded the drawing, and fixed 640/360-unit geometry scaled labels according to the window rather than each card.

The chart renderers now measure their card and base font. The plot follows its title, with compact series controls below it. The colour marker has its own dimensions. Long names wrap; selection lists scroll within their area. Full names and totals stand below a plot that uses the available card width. An open series selection shows the names once in its controls, with hover and keyboard focus identifying the related curve. Tooltip text wraps inside the card. Chart values, gaps, reference controls, projection markers, tables and stored choices are retained.

Regression: the F7 F30 responsive-card case and F7 F24 F30 font/theme/print-media case in `tests/e2e/graphs.spec.ts`, plus the existing history-withheld resizing case in `tests/e2e/overview.spec.ts`.

### Recording omitted readable datapoints

The recorder selected only graph datapoints, omitting readable values such as Panasonic model 1007 datapoint 1114 «Heizen/Kühlen/Warmwasser (Betriebsmodus)». It now reads all catalogue datapoints of the controller and active parts, including settings. Model and instance matching and duplicate suppression remain in effect. Existing data is preserved, and newly included points acquire history from their first read. Mode codes retain their numeric values without an invented heating-state mapping.

Regression: `recorded_series_follow_enabled_units` covers model-specific selection, formerly omitted points, a catalogue addition and duplicate units.

### Export download button

The System page hid Download until the user selected an area. It also enabled the button as soon as a preliminary check ended, even while the server was still reading the installation. A second click could report that an export was already running without showing its progress.

Download now stays in place. While the job runs, System shows its phase, completed measurements or rows, and transfer progress. Returning to System resumes the same job. If the browser blocks an automatic download, the user can retrieve the prepared file from the displayed link. A delayed click in another tab cannot replace it.

The F34 browser tests in `tests/e2e/export.spec.ts` cover a dropped start confirmation, temporary gateway errors, a second tab, blocked automatic downloads and the contents of both JSON and ZIP downloads. The session and file-ownership cases in `crates/server/tests/proxy.rs` check the same job through the service API.

### Unsupported house/pool allocation and apparent zero circuit consumption

Earlier reports grouped circuits as house and pool and offered a house-baseload split. They also treated temperature differences as measured shares without a flow measurement. The report lists each circuit individually. A recorded operating state can identify a single active circuit. For simultaneous operation the report shows the possible range and, where the historical measurements support it, a separate estimate. Fixed fees retain their own allocation. Historical data and settings remain readable.

Regression: catalogue, API/database and browser cases preserve every total, reject temperature-only circuit shares, preserve historical configuration and distinguish unknown consumption from a genuine zero.

### README write-confirmation capture

The README capture tried to fill a datapoint's numeric editor while that editor was still closed. It now opens the row's Edit action before entering the proposed value, following the same path as an interface user.

Regression: `npm run screenshots` must reach the actual write confirmation, capture it with its datapoint row, confirm the write and observe its successful read-back before continuing.

### Energy projections and retained circuit history

An installation with 13.4h of recordings showed an annual estimate of 37,398kWh for CHF 16.47. Both circuits received equal shares, coverage read 0%, and its only tariff period began on the recording’s first day. The earlier implementation left projected energy before that tariff unpriced, fell back to mean power throughout the year for short histories, used temperature-only or equal circuit shares, omitted future time and rounded 0.17% coverage to zero.

Reports now identify assumed or missing tariffs, use the supported degree-hour fit through the origin for short histories, retain uncertain shares separately, include future time and show coverage below 1% as «< 1%». Calculation version 4 preserves earlier stored buckets where remaining raw coverage cannot support recalculation; retained amounts can therefore reflect earlier assignment methods.

Sources: `crates/catalogue/src/energy.rs`, `assign` and `costs`; `crates/catalogue/src/projection.rs`, `observed` and `linear`; `crates/frontend/src/energy.rs`, `ReportView` and `report_stacks`.

Regressions retain tariff, degree-hour, coverage and timing obligations. The changed catalogue cases `simultaneous_circuits_keep_their_combined_energy_unassigned_even_with_known_temperatures`, `exclusive_circuit_assignment_requires_every_relevant_state_to_be_current_and_documented`, `a_report_keeps_shared_energy_unassigned_at_its_actual_tariff` and `historical_consumer_rows_and_unallocated_fees_retain_every_amount_in_the_total` protect assignment and totals. Projection tests exclude wholly or partly historical pool fit intervals from a false zero forecast.

### Known circuits beside unassigned energy

An earlier report hid circuits without their own assigned energy. A later house/pool grouping and baseload split still gave unsupported shares and apparent zero circuit values. The report now lists the actual consumers directly and preserves common or indeterminate energy separately. A circuit’s assigned amounts stay visible; an unknown amount is marked as unknown, including individual intervals of a mixed period. Known fixed fees remain visible in both the table and cost chart even without power readings.

Historical consumer rows, saved settings, tariff controls, heater controls and total amounts remain available. Current calculations use no house/pool grouping, pool-circuit selection or separate house-baseload split. Physical manufacturer datapoints retain their names and values.

Regression: the catalogue assignment, legacy, mixed-interval and fee cases, the real database/API case `the_energy_settings_list_real_circuits_and_shared_energy_remains_unassigned`, and the browser case «F24 circuit allocations, fixed fees and totals follow the recorded consumers».

### Recording after sign-in

Signing in displayed live readings but did not start history recording. The store opened only when a separate recorder login was configured.

Configured database access now opens the store independently. The first successful SmartGuard sign-in supplies the recorder login unless secret-file credentials are configured. The password is encrypted in the database with a separate persistent key, so recording can resume after restart without another sign-in.

Regression: `crates/server/tests/store.rs`: the_first_sign_in_starts_the_recording_and_the_login_survives_a_restart, a_refused_stored_login_pauses_until_the_next_sign_in_and_can_be_removed, docker_secrets_exclude_the_stored_login. These Rust cases build application states over the test database and a local fake SmartGuard.

### HTTP device addresses

`SMARTGUARD_URL=http://meier-tobler` stopped startup with "is no https address; the SmartGuard answers only https". The device also accepts plain HTTP on port 80.

`SMARTGUARD_URL` accepts `http://` and `https://`. `SMARTGUARD_CERT_SHA256` has no effect over HTTP, and the log states this.

Regression: `crates/server/src/settings.rs`: device_address_is_http_or_https; `crates/server/tests/proxy.rs`: an_http_address_works_and_the_fingerprint_has_no_effect_there.

### Read-back cache

A failed refresh could restore a reading older than a confirmed write. The write's read-back updated the visible row but left the last-known cache unchanged.

Successful device reads and actual write read-backs now update the same cache, including a read-back that differs from the request. An unconfirmed requested value never replaces a measurement.

Regression: the three F5 F10 cases in `tests/e2e/write.spec.ts` for a confirmed read-back, a differing read-back and a refused or unreadable write.

### Reading age

After a failed read, the age of the last known reading stopped increasing. It had been calculated only when the error appeared.

The age now updates every 30s. The time of the successful read remains visible.

Regression: `tests/e2e/failures.spec.ts`: F10 the age of the last known value grows on an open page, and the time of its read stays.

### Fingerprint parsing

A 64-byte fingerprint containing a multibyte character passed the length check. Parsing then sliced through that character and could panic.

The parser checks for hexadecimal characters before splitting the string into pairs. It still accepts mixed case, colon separators and surrounding whitespace.

Regression: `crates/server/src/settings.rs`: a_fingerprint_with_a_character_of_two_bytes_is_refused_without_a_panic; it also retains valid mixed-case, colon-separated and surrounding-whitespace forms.

### Address diagnostics

Startup errors and rejected settings could print credentials embedded in device addresses. Public device errors and retry warnings also included reqwest's request address.

Startup diagnostics omit user information, query parameters and fragments. Rejected settings use fixed reasons. Device errors remove the request address before formatting the remaining cause chain.

Regression: the two address-diagnostic cases in `crates/server/src/settings.rs`; `crates/server/src/device.rs`: a_failed_call_names_no_user_information_or_query_of_the_address_in_its_error_or_its_log.

### Login input

A failed login emptied the password field, including when the device was unreachable.

The form now retains the entered username and password after failure.

Regression: `tests/e2e/login.spec.ts`: F2 a refused login shows the reason and stays on the login; F2 an unreachable device leaves the typed login in the form.

### Unavailable datapoints

An operating-mode card displayed a status 416 error as a large value with a red marker.

Unavailable datapoints now have no overview card or state-timeline row. Status 416 also removes the row from the component page; Errors retains the cause. Other permanent refusals keep an unavailable row with details.

Regression: `tests/e2e/overview.spec.ts`: F6 a datapoint the device refuses is not available; the Errors case in `tests/e2e/ui.spec.ts`.

### Grid-state translations

The Smart Grid status displayed the raw option "None".

Option labels documented in English now have translations in every interface language.

Regression: `tests/e2e/overview.spec.ts`: F6 F3 a state the device names in English reads in the words of the user; `crates/i18n/src/lib.rs`: labels_the_device_documents_in_english_are_translated.

### Blocking-signal display

The blocking signal for the heat pump displayed a developer note and a warning marker.

The Boolean response to datapoint 2053 is accepted as the expected device format. Its inactive value reads "Deaktiviert" with the normal status marker.

Regression: `tests/e2e/overview.spec.ts`: F6 F3 the utility lock reads Deaktiviert in the form the device sends it; `tests/e2e/pages.spec.ts`: F3 values are shown with unit, range and every device quirk as a state.

### State timeline

Labels were clipped, bar text matched its background, and values read in the same round began at different positions. The timeline also lacked a time axis, while its label column occupied too much width.

The timeline now uses a grid with wrapping labels and contrasting bar text. Bars begin at the round's first reading, a time axis identifies the period, and labels move above the bars below 48em.

Regression: the F7 tests of `tests/e2e/overview.spec.ts`.

### Timeline headers

The table under "Zustände" had no header row.

It now names the state, value, start and end columns in every language: "Zustand", "Wert", "Von" and "Bis" in German.

Regression: `tests/e2e/overview.spec.ts`: F7 the table of the state timeline has a header row in every language.

### Axis precision

Tick labels repeated, for example "4 4 4 5 6 6", because their decimal precision did not match the axis step.

Tick precision now follows the step.

Regression: `tests/e2e/overview.spec.ts`: F7 the ticks of every axis differ from each other.

### Contrast and sizing

Muted text, links and the primary button failed the 4.5:1 contrast requirement in the light theme. At a 400px viewport width, chart text shrank to 7.5px.

The initial correction darkened the colour tokens and gave charts a minimum width, with scrolling within their cards. Current layout requirements are in [DESIGN.md](DESIGN.md).

Regression: `tests/e2e/overview.spec.ts`: F3 F6 F7 every text … reaches 4.5:1 in both themes; nothing … is cut off.

## Fixed in 1.0.3

### Refused sessions

Concurrent requests could produce different login reasons after the device refused a session. The first 401 response removed the session; later requests with the same cookie received `no_session` instead of `device_login_refused`. Depending on response order, the login page displayed "Bitte melden Sie sich an" rather than "Der SmartGuard nimmt die Anmeldung dieser Sitzung nicht mehr an". The Chromium case `F2 a login the device no longer accepts ends the session with the reason` exposed this failure in the pipeline.

The server now retains the identifier of a refused session, as it does for expired sessions. Later requests with that cookie receive `device_login_refused`, regardless of response order.

Regression: `crates/server/src/session.rs`: a_refused_session_names_the_refusal_to_every_later_request; `crates/server/tests/proxy.rs`: device_failures_are_told_apart; `tests/e2e/login.spec.ts`: F2 a read that meets the session after the refusal names the refusal.

### Expiry-test readiness

`F16 an expired session shows the login with the reason` clicked "System" when the overview heading appeared, while the component list was still loading. In one Firefox run on arm64, the identity was still missing after 30s.

The cause of that individual failure remains unconfirmed. The same sign-in and click passed in 26 local repetitions: 20 in Chromium and 6 in Firefox. The test now waits for the navigation to list the components, as the other SmartGuard login tests do.

Regression: the same test.

## Fixed in 1.0.1

### Expired-session reasons

The 30s cleanup removed expired sessions from memory. A later request treated the cookie as unknown, so the login page gave no expiry reason. With the normal idle timeout, cleanup always happened first.

Cleanup now retains an expired session's identifier without its login for the maximum session lifetime.

Regression: `crates/server/src/session.rs`: a_swept_session_still_reads_as_expired; `tests/e2e/oidc.spec.ts`: F16 an expired session shows the login with the reason.

### Stored timeout conflicts

A stored `SESSION_MAX_AGE=1h` was valid with a 30m idle timeout. It prevented startup after `SESSION_IDLE_TIMEOUT` changed to 2h.

Startup now skips and logs the stored values that fail validation, then applies the remaining settings. A rejected increase in the idle timeout also names the idle-timeout setting correctly.

Regression: `crates/server/src/operating.rs`: `a_stored_value_that_no_longer_fits_the_variables_does_not_stop_the_start` and `a_raised_idle_timeout_names_the_idle_timeout`.

### F19/F20 review

#### Unsafe setting limits

The settings dialog and environment variables accepted an idle timeout of 0s, a device timeout of 1ms and a request gap of 1000y. The gap held the device lock and delayed every request, including login. Stored values survived a restart.

The [operating-setting bounds](README.md#operating-settings-reference) now apply to both sources. Changing the request gap wakes a waiting request and applies the new gap without changing request order.

Regression: `crates/server/src/operating.rs`, bound tests; `crates/server/tests/proxy.rs`, a_shorter_gap_applies_to_a_waiting_request; `crates/server/tests/store.rs`, the_settings_dialog_takes_precedence_and_can_be_switched_off.

#### Retention limits

A retention period of 1s erased the change log, including who changed each value, and the measurement history.

A configured retention period now keeps at least one day.

Regression: `operating.rs`: a_set_retention_keeps_at_least_a_day; `tests/e2e/changes.spec.ts`: F20 the settings dialog changes an interval….

#### Previous write value

A write took its previous value from the last settings round. This missed a later change made on the device panel, and writing the cached value back produced no log entry.

The write now reads the current device value first and records an external change before recording its own change.

Regression: `store.rs`: a_write_names_the_value_it_replaces_on_the_device.

#### Unconfirmed-write attribution

A write whose read-back failed or differed from the request was later logged as "extern", without its user.

The service now logs the write immediately with its user and outcome.

Regression: `store.rs`: writes_the_device_does_not_confirm_are_logged_with_their_user.

#### Setting-error translations

The settings dialog displayed the server's English refusal message.

The server now returns an error code, setting and bounds. The frontend translates them into the interface language.

Regression: `store.rs`: the_settings_dialog_takes_precedence_and_can_be_switched_off; `changes.spec.ts`: F20 the settings dialog changes an interval….

#### Change-log values

Values without a known datapoint appeared in debug notation, such as `Some(Number(20.0))`.

The change log now formats these values with `i18n::plain_value`.

Regression: `crates/i18n/src/lib.rs`: values_without_a_datapoint_read_as_plain_values.

#### Reset labels

The reset action read "Auf Variable zurücksetzen" even when no environment variable was set.

In that case it now reads "Auf Vorgabe zurücksetzen".

Regression: `changes.spec.ts`: F20 the settings dialog changes an interval….

#### Database-error disclosure

When a write could not be added to the change log, its database error reached the browser.

The server now logs the error internally. The response carries `change_log_failed`, and the interface displays a translated message.

Regression: `store.rs`: a_write_missing_from_the_change_log_says_so_without_the_database_error.

### Earlier findings

#### Timeout formatting

A device timeout displayed "nicht innerhalb von 3.0 Sekunden". The frontend had inserted numeric error parameters as raw JSON.

`failure_text` now formats numeric parameters as numbers and whole numbers without decimal places.

Regression: `tests/e2e/failures.spec.ts`: F10 an answer slower than the timeout is reported as such.

#### Base-path entry

At `BASE_PATH`, the address ending in a slash, such as `/meiertobler/`, returned `{"code":"not_found"}`. This broke the start page and the return from OpenID Connect sign-in because the nested router's `nest()` omitted that address.

The router now serves the interface there.

Regression: `crates/server/tests/proxy.rs`: base_path_and_cookie_flags; `tests/e2e/oidc.spec.ts`: F16 F18 sign-in through Authentik opens the overview below the base path.

#### Identity-provider navigation

The OpenID Connect "Anmelden" link stayed on the login page because the frontend router treated `auth/login` as an application page.

The link now has `rel="external"`, so the browser requests the address from the server.

Regression: `tests/e2e/oidc.spec.ts`: F16 the service refuses a user without the required group.

#### Value-note sizing

The "EVU-Sperre Status" card displayed "Deaktiviert (das Gerät sendet Ja/Nein statt einer Zahl)" in the large value font.

The note now appears below the value in smaller type.

Regression: `tests/e2e/graphs.spec.ts`: F7 F9 graphs without recorder show the values since the page opened.

#### Interrupted browser reads

After a network-interface change, Chromium could cancel in-flight reads with `net::ERR_NETWORK_CHANGED`. Every row then reported "Diese Oberfläche antwortet zurzeit nicht".

A read that fails at the network layer before receiving a response is now retried once after 1s.

Regression: `tests/e2e/failures.spec.ts`: F10 a read the browser loses in the network is sent once more.

#### Chart pointer state

The crosshair and tooltip disappeared whenever the overview redrew its charts, including at each recorder interval and each live reading, although the pointer had not moved. Each redraw started with empty pointer state.

Charts now keep the pointer position by chart title. After a redraw, the crosshair selects the nearest time in the new data and remains until the pointer leaves. Leaving the overview clears the stored positions.

Regression: `tests/e2e/graphs.spec.ts`: F7 F8 graphs from the recorder history in postgres, mariadb and mysql, and F7 F9 graphs without recorder show the values since the page opened, each in Chromium and Firefox.

#### Same-second ordering

Before the F19 release, changes recorded within one second could appear in an arbitrary order.

Each entry's key now begins with its insertion time in microseconds.

Regression: `crates/server/tests/store.rs`: the_settings_dialog_takes_precedence_and_can_be_switched_off.

#### Older-page button

Before the F19 release, the "Ältere" button displayed program text. A comparison in its `disabled` attribute prematurely closed the tag in the view macro.

The expression now uses braces.

Regression: `tests/e2e/changes.spec.ts`: F19 a write through the interface appears in the changes with its user.

## Fixed in 1.0.57

### Recorder compilation

The shared recorder migration omitted the codecs for existing SmartGuard readings and change-log authors. The application retains those codecs and their stored format. The server build and recorder and export tests cover the retained paths.

## Fixed in 1.0.58

### The startup screen waited for the SmartGuard and offered a premature retry

The application waited for the device discovery and view preference requests before showing its pages. The server ran device reads for browser GETs, and the startup stylesheet displayed a retry after 12 seconds. Signed-in pages now use their verified browser cache and the server's latest observations. The server refreshes those observations independently, and the startup panel offers a retry after a failed load.

Regression coverage: `tests/e2e/startup.spec.ts` and `crates/server/tests/proxy.rs`.
