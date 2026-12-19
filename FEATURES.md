# Features

Reader: users, operators and developers of meiertobler-ui. The interface covers the Meier Tobler SmartGuard 2.0 local API and records history in PostgreSQL, MariaDB or MySQL. [TESTS.md](TESTS.md) lists the tests for each feature.

## User story

![User story](user-story.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml user-story
state "Login" as Login
Login : {{salt\n{\n  <b>SmartGuard\n  Benutzername | "installer   "\n  Passwort     | "************"\n  [Anmelden]\n  Sprache\n  (X) Deutsch | () Français | () Italiano | () English\n}\n}}
state "Übersicht" as Overview
Overview : {{salt\n{\n  SmartGuard | Übersicht | Temperaturanpassung | ^Anlagenteile^ | Energiekosten | Änderungen | Fehler | System | [Keine Störung] | [installer]\n  <b>Übersicht | [+] | [24 Stunden] | [7 Tage]\n  Aussentemperatur IST 5.2 °C | Warmwasser 48.5 °C | Energiekosten 1.80 CHF\n  Vorlauftemperatur | [Diagrammoptionen] | [Verschieben]\n  Vorlauf 36.2 °C | Rücklauf 31.0 °C\n}\n}}
state "Anlagenteil" as Unit
Unit : {{salt\n{\n  <b>50 FBH Haus | In Betrieb\n  Heiz-/Kühlkreis 50\n  {# Datenpunkt | Wert | Bereich\n  Raumtemperatur SOLL Heizen | "21.5" [Speichern] | 5.0 … 30.0 °C }\n}\n}}
state "Temperaturanpassung" as Shift
Shift : {{salt\n{\n  <b>Temperaturanpassung\n  Heiz-/Kühlkreis 50 · 50 FBH Haus\n  Heizen | [−0.5 K] | +1.0 K | [+0.5 K] | [Übernehmen]\n  Kühlen | [−0.5 K] | 0.0 K | [+0.5 K] | [Übernehmen]\n}\n}}
state "Bestätigung" as Confirm
Confirm : {{salt\n{\n  Von 20.0 °C auf 21.5 °C setzen?\n  [Bestätigen] | [Abbrechen]\n}\n}}
state "System" as System
System : {{salt\n{\n  <b>Daten exportieren\n  Wähle die Daten für deinen Download.\n  [ ] Aktuelle Messwerte\n  [ ] Messreihen\n  [ ] Protokoll\n  [ ] Benutzerkonfiguration\n  [ ] Messreihen zusätzlich als CSV\n  [Herunterladen]\n  Wähle mindestens einen Bereich aus.\n  Identität | Versionen | Aufzeichnung\n  In Betrieb | Nicht in Betrieb\n  Alle Wärmepumpen-Modelle\n}\n}}
state "Änderungen" as Changes
Changes : {{salt\n{\n  Herkunft ^Alle^ | Bereich ^Alle Bereiche^ | Datenpunkt ^Alle Datenpunkte^\n  {# Zeit | Bereich | Datenpunkt | Änderung | Benutzer\n  29.11.2026 20:14 | Heiz-/Kühlkreis 50 | Raumtemperatur SOLL Heizen · 5201 | 21.0 °C → 22.5 °C | installer\n  zwischen 19:50 und 20:05 | Heiz-/Kühlkreis 50 | Raumtemperatur SOLL Kühlen · 5202 | 17.5 °C → 23.0 °C | <external> }\n  [Neuere] | Seite 1 von 1, 2 Einträge | [Ältere]\n}\n}}
state "Einstellungen" as Settings
Settings : {{salt\n{\n  <b>Anlagenteile\n  Verwendung | ^Automatisch · Schwimmbad^\n  Poolsteuerung | ^Automatisch · Extern^\n  <b>Aufzeichnung\n  Intervall der Aufzeichnung\n  "60s  " | aus der Umgebungsvariable\n  [Umgebungsvariable verwenden]\n  <b>Energiekosten\n}\n}}
state "Kontomenü" as Account
Account : {{salt\n{\n  <b>installer · Profi\n  Sprache\n  (X) Deutsch | () Français | () Italiano | () English\n  Darstellung\n  () Einsteiger | () Standard | (X) Profi\n  Änderungen\n  Fehler\n  System\n  Einstellungen\n  [Abmelden]\n}\n}}
[*] --> Login : SmartGuard login
state "Identitätsdienst (OpenID Connect)" as Provider
Provider : {{salt\n{\n  Username | "home-user"\n  Password | "********"\n  [Log in]\n}\n}}
[*] --> Provider : OpenID Connect
Login --> Provider : retry OpenID Connect
Provider --> Overview : signed in at the start page
Provider --> Login : refused, wrong group, foreign state
Login --> Overview : login accepted
Login --> Login : login refused
note left of Login
login refused, device unreachable, trust failure, rate limit, language
end note
Overview --> Overview : Kurve ablesen, Diagrammmenü, Datenreihen wählen oder Tabelle öffnen
Overview --> Account : user name
Account --> Account : language or level (applies at once)
Account --> Overview : Escape or click elsewhere
Account --> Changes : Änderungen
Account --> System : System
Account --> Settings : Einstellungen
Account --> Login : Abmelden
Overview --> Overview : Kachel am Griff verschieben (F28)
Overview --> Unit : Anlagenteile
Overview --> Shift : Temperaturanpassung
Shift --> Shift : −0.5 K / +0.5 K, Übernehmen (written, read back)
Shift --> Changes : Verlauf of a shift
Unit --> Confirm : Speichern with a valid value
Unit --> Unit : Bearbeiten (editor opens), invalid value (message, nothing sent), Bearbeiten below the level then Zu Profi wechseln
Confirm --> Unit : Bestätigen (written, read back) / Abbrechen
System --> Unit : link of a unit, disabled unit or other model
Overview --> Changes : Änderungen
Unit --> Changes : Verlauf of a datapoint
Changes --> Unit : navigation
System --> System : Auswahl ändern
System --> System : Herunterladen
System --> System : Export fehlgeschlagen
note bottom of System
F34: Auswahl ändern
CSV nur mit Messreihen
Ohne Datenbank: Messreihen, Protokoll und CSV gesperrt

F34: Herunterladen
Fortschritt anzeigen, Auswahl und Herunterladen während des Exports sperren.
JSON oder ZIP mit JSON und fünf CSV-Dateien

F34: Export fehlgeschlagen. Grund: ‹Grund›
Auswahl ändern oder erneut herunterladen
end note
Settings --> Settings : Sprache, Darstellung und Heizkreispräferenzen automatisch speichern
Settings --> Settings : Servereinstellungen und Tarife bei gültiger Eingabe speichern
Unit --> Overview : Übersicht
Overview --> Login : session expired, device refuses the login
Unit --> Login : session expired, device refuses the login
@enduml
```

</details>

## F1 Datapoint catalogue

The interface knows every datapoint the manufacturer document «SmartGuard Netzwerk und Datenzugangspunkte» (stamp «11-2025») describes: 184 datapoints, 152 of them read-only and 32 writable, of the controller, the heating/cooling circuits 50, 60 and 70, the heating buffer, the hot water heater, the cooling buffer, the hot water circulation and the seven heat pump models with nine cascade instances each, plus the identity, versions and configuration answers. Name, type, unit, minimum, maximum, enum labels and access of every datapoint come from this list and from nowhere else.

## F2 Login and session

The sign-in page includes Wi-Fi setup help with the SmartGuard button and QR label, the device setup address and Meier Tobler’s video guide. After sign-in, the navigation remains visible as the content scrolls. On Overview and Energy costs the period controls stay visible too.

Without OpenID Connect (F16), the user logs in with the username and password he set over the Wi-Fi of the SmartGuard; there is no account of the interface itself.

- The login page shows «Benutzername», «Passwort», the button «Anmelden» and, below them, the language choice of F11: «Deutsch», «Français», «Italiano» and «English» as four choices, each named in its own language. The service checks the login by reading the identity of the SmartGuard with it.
- An accepted login opens the overview. A refused login shows «Der SmartGuard hat den Benutzernamen oder das Passwort abgelehnt …». After any failed login attempt the form keeps the typed username and password in this browser, and the server stores neither.
- Sessions have no time limit by default. The operator can set an idle timeout, an absolute timeout or both; an empty field or variable means no limit. Requests, including automatic reads from an open page, count as activity for the idle timeout. The session ends on «Abmelden», a configured timeout or a SmartGuard refusal of its login, for example after a password change. The login page names the reason, also when several requests meet the refusal at once.
- The backend keeps session credentials in memory. A successful SmartGuard sign-in can also supply the separate recorder credentials, whose password is encrypted in the database (F8). Logging out, session expiry and a refused interface sign-in leave usable recording credentials and recording unchanged. The browser saves no password in browser storage. It authenticates with a session cookie that scripts cannot read and that cross-site requests do not send.
- More than 10 login attempts from one client address within 15 minutes are refused with «Zu viele Anmeldeversuche von dieser Adresse …»; limit and window are settings. Behind a reverse proxy the address is the one the proxy saw; an address a client writes into the request does not count.

## F3 Reading

Every recognised part of the installation has a page. «Profi» shows all the part’s catalogue datapoints, including settings for other circuit uses and datapoints without a reading. The other display levels show the applicable datapoints.

- The page names the part, the label the SmartGuard holds for it and whether it is in use on this installation.
- Three tables group readings, states and writable settings. Each row shows the datapoint name, value, unit and documented range. At «Profi» the datapoint number appears beside its name (F29).
- Writable datapoints have a compact «Bearbeiten» action beside the value. It opens the editor and focuses its field when the current display level permits editing. Below the required level, it opens an explanation with «Zu ‹Stufe› wechseln». Only that explicit choice changes the level and opens the same field. Dismissing the explanation preserves the level and value. The adjacent history action remains available when the change log is active (F19).
- Every row shows the browser's last reading for this session when available. It fetches the current server observation when the page opens and follows updates over WebSocket. While the WebSocket does not deliver that datapoint, the row reads the server cache at the configured recording interval.
- A missing sensor value (−273.15°C) or no value has its own missing-reading message. A boolean supplied for the documented integer point 2053 uses its translated option label without a type warning. Out-of-range values and unknown options keep their value with an explanatory note.
- A datapoint rejected or not offered by the SmartGuard has no tile or state-timeline row. Status 416 appears as an unavailable, read-only entry on the part’s page at «Profi» and in System diagnostics (F10). Other permanent refusals show unavailable text with technical details. A failed tile shows unavailable text and its cause below the value.
- A failed read can retain the last successful reading, including a confirmed or differing write read-back, with its cause, actual read time and an age that updates while the page stays open. An unconfirmed requested value never becomes a measurement.

For datapoints with explanatory text, an information button at the end of the label opens help in the selected language. The texts retain documented model limits and distinguish read-only values from writable settings. At «Einsteiger» the help shows its first paragraph and offers «Mehr dazu» if the text has further paragraphs. At «Standard» and «Profi» it shows the whole text. The help of a writable datapoint ends with «Ändern mit dem Stift neben dem Wert, ab Stufe ‹Stufe›.». Where the help links to a setting, the link takes the user to that row, highlights it and opens its editor. Below the required display level it opens the note of «Bearbeiten». An address with `#dp-‹Nummer›` also opens that row.

## F4 System page

The navigation stands in the header of F27. Its pages follow the display level (F29):

- At every level the main navigation shows «Übersicht», «Temperaturanpassung» when a controllable circuit is available, and «Energiekosten». At «Standard» and «Profi» it also shows the installed parts.
- The account menu shows «Einstellungen» and «Abmelden» at every level. At «Standard» and «Profi» it also shows «Änderungen», «Fehler» and «System». Each entry has an icon.

The links to parts in use stand in the header in the order the SmartGuard reports them when they fit. At narrower widths «Anlagenteile» opens their list. When the main navigation no longer fits, «Menü» opens a panel below the header with the main links and the parts in use (F27). The panel uses as many columns as its width allows. Choosing a page, pressing Escape or clicking elsewhere closes either menu. A page omitted at the selected level remains reachable by its address. The active link marks the current page. The closed component group marks the current part when its individual links are inside the dropdown. The System page groups the seven heat pump models in expandable sections with nine instance links per model.

The page «System» shows the identity (device type, global device ID, serial number) and the versions (hardware, firmware, parameters) of the SmartGuard, the heat pump model that datapoint 1101 names, and the configuration of the controller, every fixed part and the nine instances of that heat pump model, split into «In Betrieb» and «Nicht in Betrieb». The navigation lists only the parts in use; the pages of the others stay reachable from this page. «Alle Wärmepumpen-Modelle» links the pages of all seven models and nine instances each. «Aufzeichnung» says whether the history is recorded, its interval, the time of the last sample, of the last read of the settings and of the last aggregation, and the reason of the last failed round. The serial number for every request comes from the identity and is never configured.

## F5 Writing

Confirmation, validation errors and write results use a shared popover at Save, outside the table's normal layout. Escape cancels an open confirmation; after it closes, keyboard focus returns to its button. The value and unit columns remain separate, with numeric values aligned to the right.

Every writable datapoint has an editor in its row, which «Bearbeiten» opens under its value (F3), fitting its type: a number field with minimum, maximum and its unit beside it; a list of the options of the document; a switch for yes/no; each followed by «Speichern». The field starts in the column of the value.

- «Speichern» stays inactive while the field holds the value the SmartGuard reported (a number written otherwise, such as 17,50 for 17.5, counts as the same); it becomes active as soon as the value differs.
- «Speichern» checks the value against type, range and options. An invalid value shows the reason, for example «Der Wert liegt über dem Maximum 30.0.», and nothing is sent.
- A valid value asks «‹Name› von ‹alt› auf ‹neu› setzen?» with «Bestätigen» and «Abbrechen». «Abbrechen» sends nothing.
- «Bestätigen» writes the value, reads it back and shows «Gespeichert. Der SmartGuard meldet jetzt: ‹Wert›», or the value the device reports instead, or the reason the read-back failed.
- A value the SmartGuard refuses shows «Der SmartGuard hat den Wert abgelehnt (Status ‹n›). Der bisherige Wert gilt weiter.»
- The service checks every value again before it sends it, so no request of a browser reaches the device unchecked.

## F6 Overview

The overview shows current measurements, operating states, costs and recorded history. Reading cards appear above history charts, in two groups without headings.

The page head holds «Übersicht», with recording the period buttons of F7, the plus button for adding a card (F28) and the line that names the source of the charts. Below it stand the line of the levels (F29) and the fault banner «Störungen: Aktive Störung: ‹Liste›». The banner stands only while the controller (fault inputs 1004 to 1006) or a heat pump (alarm 1168) reports a fault; every other state stands in the status of F27.

At «Standard» the dashboard contains the following cards.

1. Current readings:
   1. Outdoor temperature (controller datapoint 1115) appears large in the left area, with the minimum and maximum stacked on the right. On narrow cards the minimum and maximum sit below the current temperature. The extremes cover the selected period and include stored extremes from aggregated history.
   2. Hot water shows tank temperature 1001 of unit 3/1 or, on installations without that unit, temperature 1021 of the heat pump.
   3. The energy card shows the costs or the consumption for the selected period. «Energiekosten» shows the calculation and the two energy graphs.
   4. Each heat pump in use shows its heating power (1050) and electrical power (1049). When the measured electrical power is positive, «Effizienz» shows the heat delivered per kilowatt of electricity with a multiplication sign.
2. Installation status:
   1. One card per circuit in use (F22).
   2. Electricity grid shows the reported grid signal (2703), utility blocking status (2053) and the operating mode (1106) where available. The start of a recorded interruption appears in the history (F27).
3. Temperature, power, compressor, heating curve and operating state charts (F7) share a group below the current readings.

At «Einsteiger», outdoor temperature, hot water temperature where available and measured flow temperature for each active circuit appear as current readings and history charts. Circuit cards identify the component by its device or personal name. At «Profi» the default cards match «Standard». Cards and charts display plain labels and values.

The overview reads the values of its cards again every recorder interval (default 60s), with or without recording. A datapoint the SmartGuard refuses or does not offer has no row; a failed read shows «nicht verfügbar» with its reason. The dot before the title of a card takes the worst state of its values. While the parts load, the page says «Die Konfiguration der Anlage wird gelesen …», while the history loads «Der Verlauf wird geladen …»; a failed read of the parts, the recorder state or the history shows its message (F10). The ticks of every axis differ from each other and carry their unit, and every text of the overview and the data pages reaches a contrast of 4.5:1 in both themes and stays inside its card at 1280 and at 400 pixels.

## F7 Graphs

For each graph, series of parts not in use or without values are left out. A chart names the heat pump in its title only where the installation has several.

1. Temperatures: «Aussen und Wärmepumpe» with outdoor 1115 and condenser inlet 1008 and outlet 1009 of the heat pump; per circuit in use flow 1001 and return 1002, the room setpoints 5201 and 5202 and the flow limits 5222 to 5225; «Warmwasser» with 1001 of the hot water heater («Speicher B40»), 1021 of the heat pump and the setpoint 1131; «Speicher» with 1001 of the buffers 2/1 («Heizpuffer B30») and 4/1 («Kühlpuffer B36»).
2. Power: electrical power 1049 and heating power 1050 in kW, labelled with their resolution of whole kilowatts, and the coefficient of performance 1050/1049 derived from them. With recording, «Energie pro Tag» and «Kosten pro Tag» of F23 can be added to the overview (F28); they draw the stacks of the page «Energiekosten»: each consumer's recorded amount, «Grundgebühren, nicht verteilt» and on top the projection of each consumer and of those fees, «‹Verbraucher›: Hochrechnung», so their totals agree with that page.
3. Compressor per day: running hours and switching cycles of each local day, from the daily differences of 1033 and 1038 (on models that split the counters, of their parts times their factors).
4. Heating curve: flow temperature against outdoor temperature as dots, with the limits 5223, 5224 and 5225 by the rule of F30. Where a pool and a building circuit are present, the overview offers their flow temperatures on the same outdoor-temperature axis.
5. The state timeline draws each available series on its own row, including series with one state throughout the recorded period (F30). A bar starts at its first reading and ends at a change of state or a gap in the recording. Each state has the same colour across rows. The legend lists each state once with its colour. The row labels wrap and carry the full name as a tooltip. Narrow cards place the name above the track and wider cards place it beside the track. The text in a bar has a contrast of at least 4.5:1 in both themes. The chart table lists every interval in the columns «Zustand», «Wert», «Von» and «Bis».
6. The cards of F6.

The plot appears directly below its title. Line, bar and scatter charts share the plot and axis components. The horizontal caption has a fixed row. A vertical caption and a unit share the same position at the left edge. Long captions show their full text in a tooltip. Additional panels and wrapped tick values have room for their scales. Measured lines end in a dot with the last value where it fits. The chart menu opens series controls or the data table where available.

In the chart editor, choose time or the first selected series as the horizontal axis. Reorder the selected series to change which measurement or state appears there. Several vertical series can share that axis. Measured quantities use their units, and states use their names. On a time axis, each recorded state or binary series has its own visible track throughout its known intervals, including a constant state. Quantities use numerical scales. The chart remembers the axis in the user profile.

The energy and cost cards offer a distribution for the selected period. It shows each selected consumer's amount and share out of 100 percent. Amounts with different signs appear in the legend and table without a pie. When there are no shares to show, the distribution stays available in the card chooser and returns to its saved position once the selected period has shares.

For numerical histories the legend pairs a colour and line style with the name, latest value and unit. Stacked energy charts show the amounts by consumer in their data tables. Hovering or focusing a selected series identifies its curve. Long names wrap. The controls show the number of selected and available series and let the reader remove a series from the drawing and scale.

Constant readings use dashed references. The chart menu offers the scale limits, room targets and individual hot-water sensors. The settings follow the user profile.

The unit appears above the vertical axis. The crosshair lists each selected series at the inspected time, including folded sensors and off-scale references. An unavailable measurement reads «Kein Messwert». The crosshair marks each available value on its curve and keeps its position across updates. «Tabelle» has one column per series. Bars and dots expose their values on hover. The four recording periods are «24 Stunden», «7 Tage», «30 Tage» and «1 Jahr». Periods up to two days use raw samples; longer periods use 15-minute averages, including the newest buckets. `HISTORY_MAX_POINTS` limits each response series to 1000 points by default, with longer series downsampled. A late answer for an earlier period does not replace the latest selection. Every drawing measures its own card and adapts its geometry and tick density when that card changes size. Labels retain the shared Small text size, including with an enlarged base font. The legend lists names and values with their series markers. The energy charts distinguish projected portions in the bars. A popup over the drawing shows the inspected time and values without moving the chart, its legend or neighbouring cards. Open disclosures and the pointer position survive chart updates and resizing; series, limits and separate-sensor choices retain their stored keys. Printing requests fresh card measurements, hides the pointer tooltip and expands the scrollable series list.

In the overview heading, the arrows shift the chart window by its selected length. The date between them shows the last day of the window. Its popup accepts a date and offers «Zu heute springen». «Eigener Zeitraum» accepts the start and end of a custom window.

## F8 History recording

The database opens whenever `MYSQL_HOST` or `POSTGRES_HOST` and the corresponding database settings are configured. Recording uses the configured SmartGuard secret-file pair or adopts the first successful SmartGuard interface sign-in. For an adopted login, the username and encrypted password are stored in the database, with a separate key at `DATA_DIR/recorder.key`. Existing usable recorder credentials remain unchanged by later sign-ins. A SmartGuard 401 pauses stored credentials until a successful sign-in replaces them. Operator-configured secret files take precedence and are never replaced by a sign-in.

With usable credentials, the service reads every documented readable datapoint of the controller and active parts, including settings, using the recorder interval (default 60s). The catalogue determines the selection without a separate list of graph datapoints. Duplicate unit entries produce one read per datapoint. Device response times, the request gap and concurrent reads determine how long a round takes. It stores first readings, changes and keepalive readings (default 15m), with recorded timing rules, in PostgreSQL, MariaDB or MySQL. For Panasonic model 1007 it also records datapoint 1114 «Heizen/Kühlen/Warmwasser (Betriebsmodus)» as its original numeric code. The manufacturer gives no code list; recording this value does not assign it a meaning or change the energy allocation. Newly included datapoints acquire history from their first read; existing records remain available. Short-range charts reconstruct unchanged values; 15-minute averages are weighted by covered time and retain minimum and maximum. Recording and aggregate retention are unlimited by default and can be set independently. Database maintenance and rediscovery of parts become due hourly and run at an actual recording round. Only signed-in sessions can read history. `npm start` retains the database and separate recording key in their existing volumes, so recording can resume after restart without another sign-in.

## F9 Live Graphs

The server reads the SmartGuard on its recording interval with the configured device login and with each distinct device login of an active session. A login used by the recorder shares that observation, and a configured recorder continues when the browser closes. Ordinary browser reads return the server's observations without sending requests to the SmartGuard. Every signed-in view opens as soon as the application session is verified. Available browser data appears first, then responses from the server and later observations. The startup retry action appears after a failed load.

The browser receives each completed observation round on the signed-in WebSocket connection. The overview updates recorded charts and current readings, the component tables update their displayed readings, and the current energy report and open operating history update in place. These updates keep fixed historical periods and pending inputs. The overview continues to read the server cache when WebSocket updates stop arriving.

The server also observes the parts accessible from System, including inactive parts and the other heat-pump models. It refreshes those observations at the configured settings interval.

Without a database or without a recorder login, nothing is recorded; the overview says «Ohne Aufzeichnung: die Grafiken zeigen die Werte seit dem Öffnen dieser Seite.» and draws the values it read since the page opened.

## F10 Error messages

When the heating system is offline, the orange header status identifies the outage. The server returns its last successful readings with their original timestamps. If the server becomes unreachable, the header turns red and the open browser tab shows its cached readings. Heating controls are disabled during both outages. A single failed datapoint shows its own error while the heating system remains reachable. On recovery the interface resumes live reads.

Every failed request explains its cause from the user's perspective: the SmartGuard is unreachable, timed out, has a certificate mismatch, refused the login or value, or does not provide a datapoint; the interface itself can also be unreachable or the user's device offline. Technical details remain available. A GET lost by the browser before an answer is retried once after a second; only a second failure displays its message. The browser never repeats a write. The backend's connection retry is described in F13.

Errors lists the latest observed failed read per datapoint, with component, name and ID, cause and time. A successful read removes that entry. The page loads the current list when opened, and restarting the service clears it. Login refusals end the session instead; component-configuration failures remain on their corresponding pages. Status 416 means that the installation does not provide the datapoint and does not establish that its entire component is absent or disabled.

## F11 Languages

From startup, SmartGuard uses the first language in the browser’s preferences that it supports. Regional variants such as fr-CA select the corresponding language. If the browser offers none of the four languages, SmartGuard opens in German. Choosing «Deutsch», «Français», «Italiano» or «English» on the login page or in the account menu (F27) takes effect immediately and saves the choice in this browser. Both selectors show the language name and icon. A screen reader announces the field in the current language. Numbers and dates follow de-CH, fr-CH, it-CH or en-GB. German uses Swiss spelling and the documented datapoint names and option labels.

On controller and unit pages, the help button sits next to the datapoint name. Hover over an abbreviation, tap the name or focus it with the keyboard to read its meaning. Printed tables include the meaning below the name. Expert mode also shows the datapoint number and API path. The range column lists the known bounds or options and stays empty for readings without a documented range.

Readers can also point to an abbreviation in a heading, card, status message, help text, energy report or chart label to see its meaning in their language. The dictionaries contain the glossary. It recognises whole words, including «EVU» in «EVU-Sperre». Unit symbols such as kWh, kW, °C and K, the model name OERTLI SI-GEO+PRO, the word «SOLL» and the tariff codes GR, NNA, NNB and ES keep their original spelling.

## F12 Device trust

The operator can give the SHA-256 fingerprint of the certificate of the SmartGuard. With it, the certificate must be exactly that one, and any other certificate ends the request with the message of F10. Without it, the service trusts every certificate. It records this in the log when started with an `https://` address or when an `http://` address selects HTTPS. The device address accepts `https://` (default `https://meier-tobler`) and `http://`. On a nonstandard port an `http://` address uses plain HTTP. The log reports when a certificate fingerprint has no effect on that connection. The settings of the removed CA option, `SMARTGUARD_CA_FILE` and `SMARTGUARD_TLS_NAME`, have no effect; the service starts, and the log names each one that is still set.

## F13 Device Requests

The service sends one request at a time to the SmartGuard, with a minimum gap between two requests (default 250 milliseconds) and a timeout on every request (default 10 seconds). The browser never talks to the device.

For an `http://` device address on the standard port, the service checks for a SmartGuard over HTTPS without a proxy or sign-in credentials. If the HTTPS port refuses the connection, the service can use HTTP. A confirmed HTTPS connection continues over HTTPS. With a configured certificate fingerprint, the service uses HTTPS and checks the certificate.

If the backend cannot establish the connection, including a DNS failure, it retries once after 500ms while retaining queue order. Certificate-trust failures are excluded. This also applies before a write, while no request has reached the device. It never repeats a write after an established connection drops.

## F14 Container image

The service is one container image, `mwaeckerlin/meiertobler-ui`, without shell, running as an unprivileged user on port 8080, published on port 8467 of the host by default, with the interface built in. The pipeline tests and publishes it for amd64 and arm64.

The pipeline divides the complete test inventory across native runners for both architectures, with a 20-minute limit per job. It builds each application and fixture image once per architecture and shares their source-bound archive with the test jobs. Publication requires every test result for both architectures and uses the tested image IDs without rebuilding. The existing push, hourly schedule and manual triggers, parent-image and source-change detection, age-based rebuild and dated/versioned tags remain in effect.

## F15 Fake SmartGuard

With `SMARTGUARD_URL` unset or empty, `npm start` runs the simulator on the private Compose network. Sign in to the web interface with `demo` as both username and password. The simulator has its own database and recording key. Setting `SMARTGUARD_URL` in the environment or the Compose `.env` file selects the specified device and its existing volumes.

For tests, `smartguard-fake` serves every documented endpoint with Basic Auth over TLS 1.3, using a CA created at startup. It stores writes and reproduces measured device responses: 403 on controller paths using 100000 + id, 501 on datapoint listings, a boolean for 2053, status 416 on 1106 and −273.15°C on 1002 of circuit 60. Its control interface sets or clears a datapoint refusal and simulates refused logins, missing datapoints, refused values, slow answers, dropped connections for every request or a selected path, and changes made on the device panel; it also sets the configuration of a part, so a test can enable another heat pump model after setting 1101 (F25). Tests in the same process can also use its plain-HTTP endpoint.

## F16 OpenID Connect

An operator can let the users sign in through the identity provider of the organisation (Authentik) instead of the SmartGuard login.

- With OpenID Connect configured, opening the interface while signed out takes the user directly to the identity provider. After sign-in, the interface opens the requested page with its parameters and fragment. Only the identity provider accepts login credentials. The service refuses requests to its SmartGuard login endpoint.
- The service uses its own SmartGuard login, shared with the recorder and supplied through `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`. Without both files, OpenID Connect startup fails and names the required settings.
- The identity provider decides who enters, for example only the group «Home». The service can check a group a second time; then a user without it sees «Ihr Konto gehört nicht zur Gruppe, die diese Oberfläche verlangt.»
- A sign-in that this browser did not start, or that is older than 10 minutes, is refused with «Diese Anmeldung wurde nicht in diesem Browser begonnen oder ist abgelaufen.» An identity provider that cannot be reached, a refused sign-in and an answer that fails the check of issuer, audience, nonce or signature each show their reason and allow the user to retry.
- «Abmelden» ends the application session and starts sign-in through the identity provider again. An active provider session opens the dashboard directly. Otherwise the provider asks the user to sign in. When the application session expires, sign-in starts again automatically and returns to the requested page.
- The session timeouts of F2 apply; the header shows the name the identity provider gives.

## F17 HTTP Session Cookie

The session cookie carries the flag `Secure` by default. An operator who serves the interface over plain HTTP inside a closed network switches it off.

## F18 Base path

The interface answers below a path prefix such as `/meiertobler/`, with the prefix kept in every address: pages, styles, scripts, WebAssembly, API, sign-in and cookie. Without a prefix it answers at `/`.

## F19 Change log

The heating change history shows the datapoint name and number, when it changed, its previous and new values, and the user for changes made through this interface.

- The recorder reads every writable datapoint of the controller and of every part in use at its own interval (default every 15 minutes, a setting of the operator) and stores each value with the time of its read. The first read and every new value are stored; an unchanged value adds nothing.
- A value written through this interface enters the change log with time, component, datapoint, old value, new value and user (the SmartGuard username or identity-provider name). The old value is read immediately before writing; a change made elsewhere since the last settings check enters the log first. A different read-back records the device's reported value and the requested value with «gesendet: ‹Wert›; der SmartGuard meldet einen anderen Wert». A failed read-back records the requested value with «gesendet; erneutes Lesen fehlgeschlagen». The next settings check does not duplicate the logged write as an external change.
- A value that changed elsewhere (on the panel of the device, in another app) enters the change log after the next read of the settings, with the span between the last read of the old value and the first read of the new one, and `<external>` instead of a user (F33).
- «Änderungen» lists heating-system changes newest first, 50 per page, with «Neuere», «Ältere» and the page count. «Zeit», «Bereich», «Datenpunkt», «Änderung» and «Benutzer» show each change directly. Values retain their unit or option label. «Herkunft» lists the recorded origins of device changes. «Bereich» lists the installation's areas. «Datenpunkt» offers the datapoints with a change in the selected area.
- When the change log is available, each writable datapoint has a compact «Verlauf» action beside its value. Its hover and keyboard-focus description includes the last recorded change with its time and user, when an entry exists. The action opens the log filtered to that datapoint. An empty history is explained in the filtered log.
- The settings history and the change log are kept without limit by default; an operator can set a retention, after which older entries are deleted.
- Without a database, «Änderungen» explains that change recording is not configured. With a database, interface writes and recorder-credential changes can enter the log; periodic device-setting reads also require usable recorder credentials. A write whose change cannot be stored still counts; its confirmation says «Der Wert ist gespeichert, fehlt aber im Änderungsprotokoll. Die Ursache steht im Protokoll des Servers.», and the cause goes to the log of the server only.

## F20 Settings dialog

The operator changes operating settings without restarting the service. Saved operating overrides take precedence over environment variables and defaults. `SETTINGS_DIALOG=false` disables operating-setting changes and ignores saved operating overrides; personal preferences and energy settings remain available.

- «Einstellungen» starts with «Anlagenteile» (F36). Language and display level are in the account menu (F27). The dashboard add dialog adds cards and restores the current level’s default layout (F28).
- The operating groups are «Aufzeichnung», «Aufbewahrung», «Grafiken», «Verbindung zum SmartGuard», «Anmeldung in dieser Oberfläche» and «Weitere Einstellungen». The recording credentials appear with their status and the available action, followed by «Energiekosten» (F24). At «Einsteiger», «Alle Einstellungen» opens every group without changing the level. «Einstellungen» in the account menu opens `/settings?all` at every level. Section addresses such as `/settings#energy` also reveal every group (F29, A39).
- «Einstellungen» has one field per operating setting: the recorder interval, the repeat-storage setting for unchanged readings, the interval of the settings read (F19), the three retentions (every sample, the 15-minute values, the change log), the most points per curve, «Temperaturfühler zusammenfassen bis» with the unit «Kelvin» (`CHART_TOGETHER_THRESHOLD`, F30), the gap between two requests to the SmartGuard, the timeout toward it, and the idle and absolute session timeouts. Addresses, secrets, the certificate trust, OpenID Connect, the base path, the cookie flag, the reverse proxies and the login rate limit are not in the dialog.
- Each field shows its name, environment variable, effective value and source: «im Dialog gespeichert», «aus der Umgebungsvariable» or «Vorgabe». A saved override also shows the environment value or default that would apply after removing it. Empty retention and session-timeout fields show «unbefristet». Each setting has an information button with paragraphs or lists explaining its meaning, format, range, default and when changes take effect. Duration examples include `250ms`, `10s`, `5m`, `12h`, `30d` and `10y`; each field retains its own bounds.
- Settings form groups of lines under headings. Each group reads from top to bottom. Wider screens place whole groups in columns. The full-width name and its superscript information button stand above the control, followed by its reset action, source and environment variable where applicable. Units appear beside their fields. A field stored in the dialog has an accent bar at its start. A changed draft field uses the warning colour and a refused field uses the error frame (F33). The page uses 0.875rem, 1rem and 1.25rem text.
- Automatic saving (F33) validates the requested changes using the same rules as environment configuration. A rejection appears beside the affected field in the selected language. Accepted operating values apply after saving; a changed `CHART_TOGETHER_THRESHOLD` reaches the charts without a new sign-in (F30). «Umgebungsvariable verwenden» marks an override for removal so the environment value applies after the automatic save; «Vorgabe verwenden» does the same when no environment value is set.
- Recording and settings-check intervals range from 1s to 1d; `RECORDER_KEEPALIVE` ranges from 1m to 1d and defaults to 15m; a configured retention ranges from 1d to 1000y. SmartGuard timeout ranges from 1s to 5m, request gap from 0s to 60s, session timeouts from 1m to 1000y when set, maximum points per curve from 10 to 100000, and `CHART_TOGETHER_THRESHOLD` from 0 to 5 kelvin, a decimal with a point or a comma, default 0.5. Both session timeouts default to no limit; maximum session age must be at least the idle timeout when both are set. A shorter gap also applies to a request waiting out the previous gap. Environment values use the same bounds, and an invalid value prevents startup.
- The values of the dialog are kept in the database and survive a restart. Session-limit changes apply to existing sessions from their next request. Retention changes apply at the next database maintenance. `HISTORY_MAX_POINTS` limits chart responses by averaging consecutive points while retaining group minima and maxima; it does not delete stored measurements.
- With SmartGuard login, every signed-in user may change operating settings. With OpenID Connect, `OIDC_ADMIN_GROUP` can limit changes to its members. Other users can read the values, see the permission explanation and cannot submit a change.
- Logged server changes are grouped into one audit entry per save, with the user and each changed setting (F33). The audit API and System data export retain these entries. Browser-only preferences and automatic view bookkeeping do not create entries.
- With `SETTINGS_DIALOG=false`, System explains that operating settings are disabled, their fields are hidden, submitted operating changes are refused and saved operating overrides are ignored. Environment values and defaults apply. Personal preferences and energy settings remain available. Without a history database, the operating-settings group explains that requirement.

- The settings page shows whether the recorder uses configured credentials, an adopted account, waits for the first SmartGuard sign-in or has paused after the stored credentials were rejected. Users allowed to configure settings can delete stored recording credentials. The current round may finish; afterwards, recording waits for the next successful sign-in. Configured secret-file credentials remain. The change log records old and new usernames for adoption, replacement and removal, and only a changed marker for the password.

- When recorder credentials cannot be persisted, System and the settings page show the actual storage problem and instructions for the operator. Distinct messages cover a missing data directory, a key file that cannot be created or written, an invalid or unreadable key file, and a failed database save. A successful interface login still opens the overview. The interface can still read existing history when the database is available.

## F21 Room temperature shift

The user adjusts the room temperature setpoint of a heating/cooling circuit without searching for its datapoint on the circuit page.

- The navigation shows «Temperaturanpassung» after «Übersicht». The page shows room-temperature corrections for building circuits. It offers the pool water setpoint 5801 for a pool controlled internally with a working sensor. Externally triggered pools have no temperature control on this page. Settings let the user select the pool control type or detect it from the device description.
- Above the sections, a note says it can take around a day before the effect of an adjustment becomes clear. Plus raises the desired temperature; minus lowers it.
- Each section has two controls in this order: "Heizen" for the heating room temperature setpoint correction (5203), and "Kühlen" for the cooling correction (5204). Each shows its datapoint help (F3) and the action «Verlauf» beside its heading, whose tip names the last recorded change (F19), a sentence identifying the heating or cooling setpoint, the proposed value between the −0.5K and +0.5K buttons, "Übernehmen" and the value reported by the SmartGuard.
- The page, its result messages and the F22 tile show corrections in K with a sign and one decimal place, for example +1.0K, 0.0K or −1.5K. The F19 change log keeps its existing format without a leading plus sign. The proposed value starts at the reported device value. The buttons change it in 0.5K steps; a value set between steps on the device moves to the next step in the selected direction. The documented range is −5 to +5K. The button towards a reached limit is disabled.
- "Übernehmen" is enabled while the proposed value differs from the reported value. It uses the F5/F13 write path: the server validates against the catalogue, writes to the device and attempts a read-back. When a database is configured, F19 records the time, circuit, datapoint, previous and new values, and user. A popover at the button shows confirmation, a different read-back, a failed read-back, device refusal or an F10 error. An accepted write with a read-back updates the reported value to that read-back. When read-back fails, the previous reported value remains. A refused write retains the proposed value for another attempt.
- A shift the SmartGuard refuses or does not offer on a circuit has no control. A failed read shows its reason instead of the buttons.
- Every signed-in user may shift the room temperature, as in F5. A request without a valid session or without the token of its session is refused and reaches neither the device nor the change log.
- The page fits a window of 400 px without sideways scrolling and keeps a contrast of 4.5:1 in both themes.

## F22 Circuit state on the overview

The user sees on the overview what each circuit is doing right now.

- The overview (F6) has one card per active circuit. It uses the circuit number and name supplied by SmartGuard or the user's chosen name. The operating mode is set on the circuit page under datapoint 5004.
- A building card shows the effective heating target, calculated from 5201 plus 5203, and rereads both at the recording interval. An external pool card shows the flow temperature and flow target 5803 alongside its operating state. For an internally controlled pool it also shows the water setpoint.
- A datapoint the SmartGuard refuses has no row. A failed read shows «nicht verfügbar» with its reason under the value (F10), and the dot of the card turns to the colour of the error.
- Below 30em the card spans the whole width, and every text stays inside it at 400 px.

## F23 Energy costs

«Energiekosten» shows the estimated electricity use and cost of the heating and cooling circuits, hot water and immersion heaters for the selected period. The table shows totals and shares. The bar charts show when consumption and costs occurred, with light-blue dashed portions for the projection. Their data tables show the amounts by consumer. «Kostenanpassung» recalculates the projection for the entered values (F24).

The household enters the price components and fixed fees of its tariff in «Einstellungen». The calculation uses the recorded power readings and the projections described in F24. Electricity meter readings and a supplier's bill remain separate sources.

When no tariff is configured, a short note below the totals links directly to the energy settings. A configured tariff can have a price of zero.

**Energy.** The documented catalogue provides electrical power in whole kilowatts, with no energy counter. Each series uses the recorder interval and keepalive saved for its recording time. A recorded value holds until the next one if that arrives within their sum. While no following value has arrived, it can provisionally hold within that same allowance. If the allowance is exceeded, only the original recording interval counts and the rest is a gap. A missing value contributes no recorded energy; F24 projects the energy of that time separately. Coverage describes usable power data within the elapsed part of the selected period. Calculated quarter-hour energy is retained without a time limit after its raw readings expire. Limited power precision and changes between readings affect the estimate.

**Heating circuits (F24).** The report lists each circuit under its installation name. Select the name to open its operating history for the report period.

The operating history follows consecutive responses when the selected range exceeds the server's point limit. A state that continues into the following response appears as one interval. Longer selections retain individual transitions where raw readings survive and show the recorded quarter-hour intervals for earlier data. The history retains gaps in the recording.

Documented operating status 1154 on models 1004 and 1008 takes priority. Status 4 identifies hot water. Heating (2) and cooling (5) use the corresponding circuit states (5003). Status 3 identifies pool operation without giving a circuit number. During defrosting, the preceding assignment applies for up to one hour. Where the pump provides no documented operating status, the estimate for hot water uses the tank temperature rise over ten minutes (default threshold 3 K/h). If the tank’s immersion heater ran in that interval, the rise could come from either source. The total includes this electricity. The immersion heater’s own on-time remains separate. F24 describes how the recorder divides heating and cooling between circuits.

The two immersion heaters remain separate consumers. Their recorded on-time multiplied by the configured rating-plate power estimates electricity use. The report needs that power to calculate consumption and cost. Changing the temperature-rise threshold recalculates buckets from remaining raw samples; a bucket with less new coverage retains its stored rows, as do older buckets before the remaining raw history. Changing heater power changes reports immediately. Physical manufacturer datapoints and stored history remain available.

**Costs.** A tariff period starts at local midnight on «Gültig ab» and ends when the next tariff period starts. Editing an existing tariff period changes reports for its dates. Time before the first tariff period is priced with that period's prices (A30). Without any tariff period the energy stays visible, and its costs are marked incomplete; a missing price never counts as free energy. The sum of the entered price components in Rp./kWh is the consumption price. With the dual-rate tariff, the high tariff applies on the selected weekdays from each window's start up to its end; the low tariff applies otherwise and throughout dates entered as low tariff days. There is no automatic holiday calendar. Windows follow Swiss local time with summer time. Each price component records taxable, exempt or unconfirmed VAT treatment. For net prices, the configured percentage (default 8.1%) applies to taxable and provisionally to unconfirmed price components, while exempt price components stay unchanged. The report flags that unconfirmed assumption until the user confirms the price component's treatment. The tariff period consistently uses gross or net amounts; all fixed fees receive VAT with net prices. Monthly fixed fees are spread over their month's days, yearly fixed fees over their year's days: up to now as costs, even when power readings are missing, and from now to the end of the range as projected costs (F24). Fixed fees can remain in «Grundgebühren, nicht verteilt», follow each day's estimated energy shares, recorded and projected (default; F24; days without energy remain unallocated), or follow fixed percentages adding up to 100. A day's fixed fees are spread by time across that day's report intervals, preserving totals for the same range and instant. Dynamic prices, demand charges and control of utility blocking periods are outside this calculation.

**Page «Energiekosten»** (navigation tab after the parts of the installation):

1. Heading «Energiekosten».
2. The sticky period control is shared with «Übersicht». It offers «24 Stunden», «7 Tage», «30 Tage» (default), «1 Jahr» and «Eigener Zeitraum». The arrows move one period in either direction. The date between them is the last displayed day. Its popup lets the user choose a date or select «Zu heute springen». A custom range keeps its length when moved.
3. «24 Stunden» shows hours, the seven- and thirty-day periods show days, and «1 Jahr» shows the months of the selected calendar year. Today covers the last 24 hours (F26). A new custom range covers the last seven days. Custom ranges use hours up to two days, days up to 92 days, months up to 1100 days and years thereafter.
4. The table shows each consumer with a consumption or cost value. It displays the units after the amounts, the rounded shares among the displayed consumers and the row «Summe» for the installation. A recorded zero appears as zero. If the recorder cannot supply a report, the page names the reason.
5. Two stacked bar charts display cost in CHF and electricity use in kWh. The popup shows the selected bar's total and «Tabelle» shows the amounts by consumer. Projected portions have a light fill and a dashed outline. A consumer's recorded portions stay empty in intervals without usable data. Separately billed fixed fees may appear in gaps. Positive and negative segments stack on the corresponding side of zero. A chart without values shows the empty-state text without axes.
6. «Kostenanpassung» follows the graphs, with one group per consumer that can be simulated (F24).
**Group «Energiekosten» of «Einstellungen» (F24):**

Tariff periods, «Verteilung der Grundgebühren» and «Zuordnung des Verbrauchs» form sections. Each section and its fields read from top to bottom. On wider screens, «Preisbestandteile», «Zeiten des Hochtarifs» and «Grundgebühren» can stand beside one another. A thin line separates successive price components, windows and fixed fees. Each label uses the full width above its field. Units such as «Rp./kWh», «CHF», «%», «K/h» and «kW» stand beside their fields. Labels, fields, explanations and actions within a group share the same left edge.

1. Heading «Energiekosten», introduction, and for a user without the right to change settings the note of F20; the fields are then disabled.
2. Choose Zürich, Genève, Basel, Lausanne, Bern, Winterthur, Luzern, St. Gallen, Lugano or Biel/Bienne, then the tariff, captioned like «KlimaBronze, Doppeltarif». Choose the electricity product and single-rate or dual-rate tariff shown on your bill. Separate consumption for the high tariff and low tariff identifies a dual-rate tariff. The help of «Tarif» says this. Winterthur lists KlimaGold, KlimaSilber and KlimaBronze, the dual-rate tariff first; each single-rate choice states that it applies only with a meter that cannot distinguish tariff times (Winterthur tariff regulation, Art. 3 para. 2). Winterthur counts holidays as normal tariff days, so its template adds no low tariff days. The 2026 [tariff inventory](crates/catalogue/tariffs-2026.json) records the supplier sources. Check the supplier, meter, annual consumption band and conditions against your own documents: Luzern has both ewl and CKW supply areas, and interruptible tariffs can require a separate meter and an eligible installation. The page displays the relevant supplier area, profile and product conditions. Applying a template fills only the current tariff period's price components, high tariff windows and whether prices include VAT; its name, VAT percentage and manually entered fixed fees stay unchanged. Its date stays too, with one exception: a tariff period just added with «Tarifperiode hinzufügen», whose proposed date of 2026 nobody changed, starts on 2026-01-01, the first day of the published 2026 tariffs, when it is filled from a template for the first time, unless another tariff period starts from 2026-01-01 up to its date. A stored tariff period and every date the user chose, today's included, keep their date. Templates add no fixed fees, whether monthly, annual, metering or capacity. Other supplies use manual entry. Dynamic profiles fill their published fixed price components and identify prices to enter manually. CKW Home dynamic has a changing grid price. AIL Casa & PMI dinamica has changing energy and grid prices for four daily bands, published by 18:00 on the previous day. The interface calculates a single-rate or a dual-rate tariff; it does not automatically reproduce AIL's four changing daily prices. Complete and check the required manual prices against your actual tariff documents. The template's published minima and maxima are limits, not rates to apply. Each explicitly required manual price has an assigned add-line action and a line-present indication, including the CKW municipal concession levy alongside dynamic energy/grid prices. A null price component already included in another price, such as SIG system services, adds no missing-price requirement. Adding it creates a visible zero-price line; zero and negative prices remain valid inputs, and the user checks and edits the displayed amount before saving. The line-present state does not confirm an external price. The dynamic note preserves its three paragraphs. Selecting another template changes this tariff period. The settings form saves valid edits automatically. Supplier area, profile conditions, product conditions and installation/meter notes remain distinct. Otherwise identical CKW E/ES and St. Gallen K/U choices show their translated profile qualifiers before selection.
3. One group per tariff period, in date order, titled «Tarifperiode ab ‹Datum›»: «Gültig ab» (date), «Bezeichnung» (optional text), «Doppeltarif» (switch), «Preise inklusive Mehrwertsteuer» (switch, on for a new tariff period) and «Mehrwertsteuersatz (%)» (8.1 for a new tariff period). «Preisbestandteile» contains «Preisbestandteil» (required) and «Preis (Rp./kWh)», or «Hochtarif (Rp./kWh)» and «Niedertarif (Rp./kWh)» when enabled, with a VAT-treatment control per price component and an explicit unconfirmed notice where applicable, then «Preisbestandteil hinzufügen» and «Preisbestandteil entfernen». With «Doppeltarif» enabled, «Zeiten des Hochtarifs» contains «Wochentage» (Mo to So), «Von» and «Bis» (quarter hours, 24:00 allowed as an end), «Zeitfenster hinzufügen» (Monday to Friday 07:00–20:00), «Zeitfenster entfernen» and «Tage mit Niedertarif» (dates separated by commas, spaces or semicolons). «Grundgebühren» contains «Grundgebühr» (required), «Betrag (CHF)», «Zeitraum» («pro Monat» or «pro Jahr»), «Grundgebühr hinzufügen» and «Grundgebühr entfernen». «Tarifperiode entfernen» removes the tariff period from the draft.
4. «Tarifperiode hinzufügen»: a tariff period from today with one empty price component.
5. «Verteilung der Grundgebühren»: keep fees separate, allocate by daily energy shares, or use fixed percentages totalling 100. Consumers include known circuits, hot water and both heaters. Selecting fixed percentages assigns 100% to the first listed consumer.
6. «Zuordnung des Verbrauchs»: the hot-water temperature-rise threshold (default 3K/h), heating-buffer immersion-heater power, hot-water immersion-heater power, MeteoSwiss station and outdoor switching limits for heating and cooling. An empty power leaves that heater outside the energy total.
7. The automatic save validates tariff edits together with the other settings on the page (F33). An invalid value is shown with its field, for example «Tarifperiode ab 01.01.2026 · Zeitfenster 1 · Von», and is not sent. The service validates again and saves the complete settings together. Labelled help buttons explain the tariff period, window, fixed fee and assignment fields. The original imported price component names stay editable. A recognized name has an explanation in the selected language; translated display captions preserve its calculation and selection identity. Your manually changed name and entered prices remain stored as entered when you change language. Select a conditional option only when you meet its stated conditions. The selected template's conditional option keeps a separate association with its price line after you rename that line. Turning the option off removes that line; turning it on adds one line. Renaming an enabled line survives saving and reloading. A current manual line with the same name stays separate. For a tariff period saved before option associations were recorded, a previously renamed option line can remain when you disable the option. Check its saved price components and remove that old line manually where appropriate before enabling the option again. Saving or validation does not modify the supplier's tariff or controller settings.

**Checks.** Valid-from and low tariff dates use YYYY-MM-DD, years 1970–9999; tariff period dates must be unique. Limits are 1000 tariff periods and, per tariff period, 50 price components, 50 windows, 50 fixed fees, 1000 low tariff dates and 60000 stored bytes. Each tariff period needs at least one price component. Names allow up to 100 characters; prices −100 to 1000 Rp./kWh; VAT 0–100%; fixed fees 0–100000 CHF. A dual-rate tariff period needs at least one window; each window needs a weekday and an end after its start on the same day. Fixed shares range from 0 to 100%, totalling 100 within the calculation's 0.01 percentage-point tolerance. The temperature-rise threshold is 0.5–100K/h; configured heater powers are 0.1–100kW.

**Change log and permission.** Changed settings, including selection utility/source, price component VAT treatment, its independent option association and the manual price it enters, appear in Changes under «Energiekosten», with the user, field and previous and new values. Reload restores the selected city, profile, product, options, source and data version alongside the prices the user actually saved. Long text values are abbreviated. Users permitted to change operating settings (F20) may change energy settings; others can read them. The settings and stored estimates need the history database and remain available with `SETTINGS_DIALOG=false`.

## F24 Circuits and projection

Circuit entries in the table and charts use the names shown in navigation. An immersion heater with recorded running time needs a rated power to calculate its consumption. The summary omits rows without consumption or cost values.

One eligible heating or cooling circuit receives the electricity for that interval. For simultaneous demand, the recorder uses the following sources in order:

1. With measured volume flow, supply temperature and return temperature on every eligible circuit, it weights the circuits by volume flow times temperature difference.
2. With valid supply and return temperatures but missing volume flow, it weights by temperature difference. This assumes equal flow rates.
3. For heating, a completed heating pause of at least ten minutes can supply an alternative estimate from how fast each circuit’s supply temperature fell. The recorder compares the same pauses across circuits, using up to the last 20. A pause three places older has half the weight. The method estimates demand from cooling behaviour, which also depends on the water and heat stored in each branch.
4. When none of those comparisons supplies a share, it divides the interval equally among the circuits that could have been active.

When the readings show the electricity consumption but leave part of its use open, the report uses assigned amounts from the same quarter hour, then comparable recorded hours, then the installation's observed shares. If the available data gives no basis for weighting the eligible consumers, it apportions the amount equally. These shares retain the tariff of the measured interval. The same report includes projected consumption and cost for its selected period. The recorder retains the measured installation amount and confirmed shares, so the report can use better evidence as it becomes available. Older quarter-hour records retain their original measured amounts. [Reading the circuit costs](README.md#read-the-costs-per-circuit).

**Projection.** The elapsed time of the selected range without usable power data, and the time from now to the end of the range, are projected for each consumer of the heat pump where the available recordings support a model. This includes time before the first recording (A17). The immersion heaters and historical pool classifications are not projected.

- The models are fitted to the stored quarter hours of the last 365 days before now and to the quarter hours not yet stored (A18). A quarter hour with coverage but without energy of a consumer counts as 0kWh for fitting. Hours containing a nonzero historical pool classification are excluded as whole fit intervals, including mixed buckets; they cannot establish a zero forecast for current consumers. Their stored amounts remain unchanged.
- Each consumer gets the first method in this order that its recorded hours allow:
  - «Heizgradstunden» for the circuits and the shared heating series used for projection: power = base load + factor × heating degree hours, fitted by least squares over the covered hours, each hour weighted by its coverage. The regression needs 48 covered hours, two different degree-hour values and a factor above 0; a negative base load is set to 0 and the factor fitted again through the origin. Where the regression is not possible, for fewer hours or a factor not above 0, the circuits and the shared heating series used for projection take no base load and factor = recorded energy ÷ heating degree hours of the covered hours, so a few winter hours already give a year in which summer months without heating degree hours get no heating. Hours without heating degree hours cannot carry it. A circuit's cooling is part of the same fit (A26).
  - «Kühlgradstunden» for the shared cooling series used for projection, with the same rules as the circuits and cooling degree hours.
  - «Wochenprofil» for «Warmwasser»: the mean power per weekday and hour of the day, when each of the 168 hours of the week has at least one covered hour (A16). Otherwise «Tagesprofil»: the mean power per hour of the day, when each of the 24 hours has at least one covered hour.
  - «Mittlere Leistung»: the mean power over all covered time, for every consumer with any covered time. The calculation uses this method for electricity whose use is uncertain. The total includes that electricity.
  - «Keine Hochrechnung: keine Aufzeichnung»: no covered time in the 365 days; nothing is projected for that consumer.
- The model uses hourly heating and cooling degree hours. The configured outdoor switching limits default to 15°C for heating and 24°C for cooling. The current circuit mode 5004 restricts projected demand when heating or cooling is selected explicitly. Calibration uses the room setpoints and shifts available for the recorded hour. The SmartGuard API catalogue covers operating states and settings. The controller’s programmed weekly schedule has no published API field.
- The outdoor temperature of an hour is the mean of recorded datapoint 1115. When an hour lacks a measured value, the model draws from the selected MeteoSwiss station’s monthly mean, daily minimum and daily maximum for 1991–2020 (A27). The model assumes the highest temperature at 15:00 CET. The supplied tables are `tre200m0`, `tre2dymn` and `tre2dymx` in `normwerte.zip`. For Andermatt, the model uses the same deviation above the monthly mean as the observed minimum below it, since the maximum is missing.
- The projected energy of a quarter hour is the model power of its hour times its seconds without usable data, past or after now. It costs the high or low rate of that quarter hour, including value added tax. Before the first tariff period, the estimate uses that period's prices (A30). Where no tariff period exists, the energy stays visible and its cost is unavailable. Zero and negative prices are valid tariffs. Fixed fees allocated by energy follow the recorded and projected energy of each day. Fees after now are projected costs.
- The model-based estimate range of the recorded and projected total is ± 1.96 × √(Σ σ² × projected hours), summed over the projecting consumers, with σ the standard deviation of each model's hourly powers around the model and the projected hours past and after now. It exists only when the models have at least 48 covered hours (A13). Its lower bound never falls below the recorded total; the CHF range follows (A14). Correlated changes over time and uncertainty in the fitted model and climate means are not fully represented. Actual consumption may lie outside this range; its probability coverage has not been established.

**Page «Energiekosten».**

- The table shows consumption, cost and their respective shares for each consumer with data. Rounded shares add up to 100%. Fixed fees affect cost only. The total row reads «Summe».
- The charts display each projected stack with a light fill and a dashed outline. The popup shows the selected bar's total. The chart's data table retains the measured and projected columns.
- Beneath the graphs, «Kostenanpassung» shows the applicable inputs for buildings, pools and hot water. Building inputs use the available room setpoints and shifts and the outdoor switching limits. Pool inputs use the pool temperature reference and can show the reported flow target, hysteresis and sensor state. Hot-water inputs use the reported setpoint and a cold-water inlet temperature entered for the calculation. Valid inputs recalculate the applicable projections. «Reset» restores the values for the selected consumer and keeps the other scenarios. «Senden» writes changed circuit settings only when the controller permits it. This includes the target of an internally controlled pool and the hot-water target of one identified heat pump with an available writable 51131 setting. An externally triggered pool and the cold-water inlet temperature remain simulation inputs.
- A fresh device configuration read updates automatic pool detection for the energy calculation and the simulator. A personal role or control preference still belongs to the signed-in profile.

**Energy settings in «Einstellungen».** The group «Energiekosten» holds the editor of F23. Valid changes save automatically. The group stays visible with `SETTINGS_DIALOG=false` (A22). Opening `/settings#energy` scrolls to the heading «Energiekosten» and puts the focus on it. The former address `/energy/settings` also leads there.

## F25 Monitoring values

The operator lets a monitoring system read the current state of the heating, so that it can show it and send an alarm, for example by Telegram, when the heating is not right: a fault, an alarm of the heat pump, a temperature that deviates from its setpoint by more than a threshold, an unreachable SmartGuard or a stalled recording. The monitoring system holds its alarm rules and thresholds, and the operator configures them there; this interface supplies the values (A28). Requested on 2026-12-01.

- The values are off by default. The operator switches them on by naming a port; the interface then answers the monitoring system (Prometheus) on that port with the values in its format. The port is separate from the web interface, so the public address of the web interface does not reach the values. The port reserved for them is 8619. Every other address on that port answers «not found».
- The values always need a token. The operator stores it in a file the interface reads at its start. A request without the token, or with another token, receives «unauthorized» and no values. The values contain no login, password or username, and the token appears in no log line and no answer.
- The values come from the last recording round (F8). Reading them sends no request to the SmartGuard; they change at the recorder interval (default 60s).
- They cover: whether the SmartGuard answered the last round and when the last round succeeded; failed reads of the recording rounds counted by cause (unreachable, timeout, certificate, refused login, other refusal, invalid answer), with a datapoint the installation does not offer counting as no failure; the time of the last round the database accepted, the recorder interval, whether the recorder has a usable login, and failed recorder rounds counted by device and database; the outdoor temperature; flow and return of each circuit in use and of each heat pump; hot water temperature and its setpoint; the temperatures of the heating and cooling buffers; the heat pump's heating or cooling setpoint as its operating mode selects it; room setpoints and flow limits of each circuit; the current state of each circuit; the utility lock; the Smart Grid status; the operating mode of the controller; the fault inputs 1004 to 1006 while active and the alarm number of each heat pump (model 1003 has none), and whether all of them could be read; for each established monitoring input whether its sensor reads missing; compressor starts and running time; electrical and heating power; and the version of the interface.
- Monitoring uses the complete recording round, including the fault inputs 1004 to 1006 and heat pump datapoints 1024, 1026, 1028 and 1137 where the model has them (A29). Enabling it sends no additional device requests. The established monitoring inputs keep their missing-sensor flags; recording further catalogue points preserves the complete history and export without adding monitoring labels.
- Values the installation's model does not provide are absent: the heat pump status, defrost and the number of defrosts exist only on models 1004 and 1008; compressor starts do not exist on models 1004, 1005 and 1008. The SmartGuard provides no room temperature, no flow setpoint of a circuit, no compressor on/off state and no energy counter, so none of these is offered.
- A datapoint that failed at its last read, that the installation does not offer, or whose sensor reads missing has no value; the monitoring system sees it as absent, never as an old value. A round that reaches no SmartGuard, times out or fails on the certificate leaves the service values, reachability 0 and «faults unknown». A round the SmartGuard refuses leaves reachability 1 and «faults unknown».
- Before the first recording round, while the recorder has no usable login, and without a database (the recorder then does not run), the values contain only the service values, including «recorder login not usable».
- An invalid port, the port of the web interface, a missing, empty or unreadable token file, or a token with a space, an umlaut or another character outside the plain Latin letters, digits and signs prevents the start and names the setting, never the token.

## F26 The day as the last 24 hours

The household opens the day on the page «Energiekosten» and sees the 24 hours up to now, so the day of today always covers a whole day. Requested on 2026-12-02.

- With «Tag» and today in «Datum», the report shows exactly the 24 hours that end now, in hourly bars cut at the clock hours: a partial first hour from 24 hours ago, the whole hours, and a partial last hour up to now; the axis names the real clock hours, across midnight (A31).
- An hour with missing recordings uses power recorded on the same weekday and at the same Swiss clock hour, then at the same clock hour on other days, then in other nearby recorded hours. Each match favours earlier recordings. Recorded coverage, including zero consumption, stays intact. The tariff of the missing interval determines its cost, and both charts and the totals include the filled portion.
- If the power was recorded but its destination is unclear, the installation's measurements for that interval determine the allocation where possible. Otherwise the report uses confirmed consumer shares from comparable local clock hours, including the corresponding period of the previous year when available. If those hours have no usable data, it uses the best available distribution from the installation's confirmed readings. The measured total and the interval's original tariff stay intact.
- «Früher» moves the 24 hours back by 24 hours, «Später» forward by 24 hours. Where the 24 hours would end after now, «Später» shows the calendar day after the day they end on.
- Any other date in «Datum», past or to come, shows that calendar day from 00:00 to 24:00, as before, with the time after now projected; «Früher» and «Später» then move by one day, and reaching today shows the 24 hours up to now. Choosing today shows the 24 hours up to now again.
- The service answers `GET /api/energy/report?until=<seconds since 1970>` with the report per hour of the 24 hours that end then; a value that is no number of seconds from 1970-01-02 on is refused as `energy_bad_range`, one more than 100 years after now as `energy_too_far_ahead` (A32). The time from the end of the recording to the end of the 24 hours is projected as in F24.

## F27 Header and status

The user sees on every page, in one line, whether the installation reports a fault, whether the SmartGuard answers, whether the history is recorded and whether the electricity grid commands the heat pump.

The header, startup screen and browser tab use the 3D MRW logo with heat waves.

- The header contains the «SmartGuard» overview link with its mark, the F4 navigation, the status button, running grid command buttons and the account control. A gradient band runs along its bottom edge. It measures the space needed at the current width, language and display level. It repeats the measurement when the window or header changes size, navigation labels or the current page change, or the user, status, language or display level changes. It uses one row with page links when they fit, then one row with «Menü». Otherwise it uses two rows: «Menü» and «SmartGuard» above the status and running commands, with the account icon at the end of the second row. Navigation destinations remain reachable and running command buttons remain present. Command text can wrap in the two-row layout. The start screen displays «SmartGuard wird geladen …» until the component list and the user's stored view are ready.
- The status button shows a dot in the colour of its state and one text, the first that applies:
  1. «Störungen: ‹n›» while the controller (1004 to 1006) or a heat pump (1168) reports a fault.
  2. «Keine Verbindung» while the newest request to the SmartGuard failed after its last answer.
  3. «Störmeldungen nicht lesbar» while the latest read of a fault datapoint failed. It stays until that datapoint answers again, whatever other datapoints answer meanwhile.
  4. «Wird gelesen …» while a fault datapoint has not answered yet.
  5. «Keine Störung», only when every fault datapoint the installation offers answered without a fault.
- The button opens a panel with four groups, each line with its dot:
   1. «Störungen»: «Keine Störung», «Aktive Störung: ‹Liste›», «Die Störmeldungen werden gelesen …» or «Die Störmeldungen konnten nicht gelesen werden: ‹Grund›».
  2. «Verbindung zum SmartGuard»: «Letzte Antwort ‹vor …› (‹Zeit›).», or «Letzte Abfrage fehlgeschlagen: ‹Zeit›. Letzte Antwort: ‹Zeit›. Grund: ‹Grund›»
  3. «Aufzeichnung»: «Abfrageintervall: ‹n› Sekunden. Letzte Aufzeichnungsrunde: ‹Zeit›.», or the text of «System» (F4) for recording off, a missing or paused recorder login and the last recording error.
   4. «Stromnetz» shows available signal states and applicable operator guidance. «System» lists inactive signals under «Nicht in Betrieb».
  «Fehler» opens the fault log. Applicable grid guidance includes links to the operator. Escape and a click elsewhere close the panel. «Einstellungen» is in the account menu.
- On every page the header reads the fault datapoints, 2053 and 2703 every recorder interval (default 60s), except those the open page read within that interval.
- While 2053 reports a blocking signal, an information button stands beside the status button. It shows «EVU-Sperre aufgezeichnet: ‹Zeit›» when the recorded history of the last seven days holds the change to the signal and «EVU-Sperre bereits gemeldet: ‹Datum Zeit›» when every recorded value of those days reported it. Without recording the time is the first reading in this browser that reported the signal. While 2703 reports a value other than «Kein Signal» and «Normalbetrieb», a button «Smart Grid Status: ‹Wert›» stands there too. Both open the panel.
- The account button shows the user name, at a level other than «Standard» followed by «· ‹Stufe›». It opens «Sprache» (F11), «Darstellung» with the three levels (F29) and the account entries for the current level (F4). A choice of language or level applies at once, keeps the page, the session and every unsaved arrangement, and leaves the menu open. Escape and a click elsewhere close it.
- When page links move into «Menü» (F4), the account control remains available without opening the navigation. In the two-row layout, the status button shows its dot and «Status»; its accessible name retains «Zustand der Anlage: ‹Text›». The account button shows the user name in the one-row layouts and its icon in the two-row layout, where the name remains its accessible name. The account menu shows the full user name in every layout and allows long names to wrap. Header panels are positioned within the window.
- The current page uses the accent background and a shadow. Status and running-command buttons have rounded shapes, a background tinted by their state colour and a state dot; the account button includes its icon. Tabs and buttons have hover and pressed styles, and keyboard focus uses an accent-coloured outline.
- A store of the level or of the overview (F28, F29) that fails shows below the header «Deine Ansicht ist nicht gespeichert. Sie gilt bis zum Abmelden. Grund: ‹Grund›» with «Erneut versuchen», which stores the view in effect again; the change stays in effect until sign-out. When the stored view cannot be read, the page shows the default of «Standard», stores no change, so the stored view is never replaced by the default, and the line reads «Deine gespeicherte Ansicht liess sich nicht laden. Die Seite zeigt die Standardansicht und speichert keine Änderung. Grund: ‹Grund›»; «Erneut versuchen» reads it again. Without a database a browser that refuses to keep the view gives the reason «Dieser Browser speichert die Ansicht nicht.».
- Each sign-in is a session of its own, also for the same user name. An answer that arrives after a sign-out or a new sign-in changes nothing, and the header reads with one loop per session.
- A help (F3) stays inside the window like the panels, also after «Mehr dazu» makes it taller; a help taller than the window scrolls inside. After «Mehr dazu» the keyboard focus moves to the first paragraph it revealed; Escape or pressing outside closes the help. A token of a help text that leads nowhere keeps the name of its datapoint where the part has it, else it stands as written, `[[‹Art›:‹Wert›]]`.

## F28 Configurable overview

- On reading and pie cards, «Summe berechnen» adds a footer with the sum of the available selected numeric values when their units match. Under «Grosser Wert», select «1. Wert» or «Summe». Selecting one clears the other. «Titel» adds the value's label below it in the same colour as the table labels. The large value sits above the legend on a pie card. A recorded zero counts as a value. These options are saved per card.

Each user can name charts, choose their readings and arrange cards in their readings or history group. The profile follows the signed-in user when database storage is available. Browser-only installations keep the user's view on this device.

The same editor changes the sources of every overview card. «Energiekosten» and the energy charts offer the installation totals and the consumers of the selected period, including «Warmwasser» when the report contains a value. Energy is selectable in kWh and costs in CHF. The sources can be combined with device readings, reordered, removed and used in other cards. A pie uses the selected sources in order. With «1. Wert», the first selected reading moves from the pie and its legend to the large value. «Summe berechnen» adds every available selected reading, including «Gesamte Anlage» if selected together with its consumers.

«Kachel hinzufügen» offers «Energieverbrauch». The card uses the same editor and shows the installation's total and its known consumers in kWh. For a period with two rates, the editor offers «Hochtarif» and «Niedertarif» for both energy and variable costs. Each interval is counted under the rate in effect at that time. Each source has one value per interval. Recorded amounts take priority, and interpolation or forecasting fills uncovered time. «Gesamte Anlage» remains selectable as a source.

The card and chart menus show an icon with every command label.

The first charts use pairs of free reading slots in the last row at widths that accommodate them. An illustration on the page background occupies a single remaining slot. In «Aktuelle Messwerte», «1. Wert» under «Grosser Wert» puts the first selected reading above the table in large type. Moving another reading to first place changes the large value. Reading cards with several values show the selected period's maximum above its minimum in an optional last column.

![Overview customization](overview-customization.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml overview-customization
state "Übersicht" as Overview
state "Kachel hinzufügen" as Add
state "Kartenmenü" as Options
state "Bearbeiten" as Edit
state "Standard wiederherstellen?" as Reset
Add : Messwert, Vorlage oder eigene Grafik wählen
Edit : Datenreihen suchen, hinzufügen, entfernen oder verschieben
Options : Sichtbare Datenreihen, Hinweise und Tabelle
[*] --> Overview
Overview --> Add : Plus
Add --> Overview : Kachel hinzufügen
Add --> Overview : Schliessen
Overview --> Options : Menü am Kartentitel
Options --> Edit : Bearbeiten
Edit --> Edit : Änderung automatisch speichern
Edit --> Overview : Schliessen
Options --> Overview : Kachel entfernen
Options --> Overview : Menüsymbol erneut anklicken oder ausserhalb klicken
Overview --> Overview : Kartentitel ändern oder Kachel am Griff verschieben
Add --> Reset : Standard wiederherstellen
Reset --> Add : Abbrechen
Reset --> Overview : Zurücksetzen bestätigen
@enduml
```

</details>

- Each tile has a handle at its top right. Dragging a handle moves its entire card with the pointer within its group. The board holds both grids in place until release or cancellation. Readings continue updating during the drag. Release places the card at the marked position. Escape cancels. Arrow keys move the focused card within its group. All cards in a group have equal dimensions. Each grid adds columns as space permits. Reading cards share an optional centred main value, its extrema and a table. The rows use a consistent type size and keep each value and its trailing unit together. Numeric circuit readings precede its operating states.
- The plus button opens «Kachel hinzufügen». «Messwerte und Vorlagen» offers controller readings and charts and parts in use, including previously hidden tiles. Confirmed unavailable datapoints appear under «Nicht in Betrieb» on the System page. A datapoint with usable measurements in the selected period stays available for history charts. Saved selections return when their readings become available again.
- Each tile can show current readings or their history. Switching the display moves the card to its corresponding group and preserves its title and selection. A card shows the maximum above the minimum for eligible recorded measurements in the selected period. In a readings table, each value occupies half of the existing row height in the last column. The editor lets the user hide them. State labels, setpoints and cost totals omit extrema.
- A standard tile with its original readings uses the template title. A custom tile with one reading uses the component and reading name. Multiple readings from one component use the component name. A comparison names its components in selection order. The editor proposes the same automatic title shown on the tile. Enter a personal title to override it, or clear the field to restore the automatic title. Tiles can share a title.
- «Bearbeiten» shows the latest value and unit beside each available and selected reading. A dash marks a missing value. Open a component to choose individual readings or use its checkbox to select the entire group. Searching by reading, component, unit or datapoint key opens the matching groups. The group checkbox still selects the full group. Components with the same name show their addresses.
- Drag a selected reading by its grip to change its position, or use the arrow keys on the grip. The selection keeps its order while searching. A chart displays readings with different units on separate scales along the same time axis.
- Click a card title to rename it. Its menu opens the editor or the table and can remove the card. A chart also offers series switches. Escape or clicking outside closes the editor and table. Changes to an existing card save automatically. Closing a new tile without adding it discards the draft.
- «Standard wiederherstellen» asks for confirmation and restores dashboard defaults for the current level. Personal circuit names and uses are retained.
- The overview stores changes to the user's default layout, including hidden and added cards, custom charts and series switches. The saved order can contain any tile. Profiles created in earlier versions retain their per-row order when opened and switch to the common sequence on the next move.
- A card returns to its saved position when its component becomes available again.
- With a database the service keeps the view per sign-in: per SmartGuard username, and with OpenID Connect per subject of the identity provider, so the two ways of signing in keep two views. The view holds neither measurements nor credentials. Without a database this browser keeps it.
- On narrow screens cards fit one column. The ordering controls also work with a keyboard.

## F29 Display levels

A resident sees what he needs every day, an owner the whole installation, an installer every parameter. Each user chooses his level himself.

| | «Einsteiger» | «Standard» | «Profi» |
| --- | --- | --- | --- |
| Scope | outdoor, circuit and hot water temperatures with their histories, plus energy costs | overview, charts, installation components, changes and errors | also specialist settings and datapoint numbers |
| Navigation (F4) | «Übersicht», «Temperaturanpassung», «Energiekosten». Account menu with «Einstellungen» and «Abmelden» | also the installed parts in the header and «Änderungen», «Fehler», «System» in the account menu | same links as «Standard» |
| Overview (F6) | outdoor, hot water and each active circuit’s flow temperature as readings and histories | all F6 defaults | all F6 defaults |
| «Kachel hinzufügen» (F28) | datapoints of the parts in use | datapoints of the parts in use | datapoints of every part the SmartGuard reports |
| Writable | 5004 and 5201 to 5204 of each circuit, 51131 of the heat pump | also every other writable datapoint except those of «Profi» | also 2052, 2702 and 3001 to 3003 of the controller, 3106 of the heating buffer, 5222 to 5225 and 5801 to 5803 of each circuit |
| Help (F3) | first paragraph and «Mehr dazu» | whole text | whole text with number, page and type |
| Datapoint rows (F3) | name, value, range; «Bearbeiten» opens the editor of a setting of this level, or names the level with «Zu ‹Stufe› wechseln» | name, value, range; the same | also datapoint number |
| «Einstellungen» (F20) | «Anlagenteile» and «Alle Einstellungen». Section addresses such as `/settings#energy` and «Einstellungen» in the account menu reveal every group. | every group | every group |

- A new user starts at «Standard». The account menu and «Darstellung» in Settings offer a display-level choice. Editing a setting above the current level offers a switch to the required level (F3). Level changes apply immediately and are stored with the user's overview.
- Switching levels preserves the user’s arrangement for cards available at the new level. «Standard wiederherstellen» restores that level’s defaults.
- The level is a view. Every signed-in user may choose every level, and the service checks no level; who may write stays as in F5, F20 and F21. A level removes no data and changes nothing for another user.

## F30 Chart labels and relevance folding

Each measured line shows its name and last value without hovering. Constant recorded series and similar sensor curves use less space while their individual names and values remain available.

- **Names and values.** The legend beneath the plot uses a line sample, the measurement name and its value with unit. The plot itself contains the curves and axes. Pointing at a time or stepping through it with the keyboard updates the values in the legend. The compact time indicator leaves the curves visible. The chart menu opens the table.
- **Continuity.** A change of recording interval preserves the earlier curve. Known outages and unavailable readings interrupt it. A single reading between two gaps appears as a dot. For live readings and older servers that supply no explicit coverage, the chart checks the intervals immediately before and after a possible gap.
- **Unchanged values.** At least two readings must span half the chosen period. All values, including the minima and maxima of averages, must be equal. A gap, a step longer than a quarter of the period, or a change smaller than the display precision keeps the series visible as measured.
- **References.** A dashed line shows a constant reference. A reference outside the measured range remains available in the legend. «Alle Grenzen zeigen» in the chart menu expands the scale. The heating curve applies this option to 5223, 5224 and 5225.
- **Paired hot-water sensors.** The boiler sensor 1001 and heat-pump sensor 1021 can share a curve when at least 95% of paired readings differ by at most `CHART_TOGETHER_THRESHOLD` (default 0.5 K). Recorded readings pair at equal times, live readings within two minutes. At least two pairs are required. The menu offers individual curves. The data table retains both readings.
- **Timeline.** A state holds until its next reading or until a reading without a value. After the last reading it holds up to now where now lies within three usual spacings, otherwise for one spacing. A single reading holds up to now. The chart shows each recorded series in a visible track, including a state that stays constant.
- The menu and table use the same series as the chart. The table opens in a dialog with the CSV download and the close button at its top right. The chart editor and other popups use the same close control. The button and Escape return focus to the opener. Charts omit measurements with no valid reading in the chosen period. Expert can select these measurements in the editor, where a muted label identifies them.
- The energy charts and the overview keep their controls in place through a pointer or Space press. The latest readings appear when the action finishes, and the chart restores keyboard focus after redrawing.

## F31 Interface crate ui-kit

The crate provides one implementation of reusable interface components. meiertobler-ui is its only consumer; each application supplies its own domain pages and data.

- The crate `ui-kit` of this repository (library `ui_kit`) holds the stylesheet with its tokens, the header with the language choice, the status and the account menu (F27), the display levels (F29), the configurable overview (F28), the charts with their labels and folding (F7, F30), the help popover and the value fields. meiertobler-ui uses it through its public items only, as another application would.
- Another application adds the package `ui-kit` of `https://github.com/mwaeckerlin/meiertobler-ui` as a dependency. It brings its own pages, cards, datapoints, help texts and their links, and its dictionaries with every text key of the kit (`ui.*`) in each of its languages. It links the kit's stylesheet before its own.
- The application names the key under which the browser keeps the language choice, so two applications on one host keep their own choice. The application decides where the view of a user is stored: on its server or in the browser.
- The application names its abbreviations and holds the expansion of each in its dictionaries; every text the kit shows writes them out on hover in the current language (F11).
- The kit carries the version of meiertobler-ui. A change of the kit reaches an application with its next update of the dependency.
- The [`mrw-ui` README](https://github.com/mwaeckerlin/lib-rust/tree/v0.1.9/crates/mrw-ui) describes the interface of the crate.

## F32 Layout fills the window

The header and content use the full window width. On the overview and System page, the outer gutter also separates neighbouring cards.

- The pages have no maximum width; a gutter of 1rem stands on each side of the header and the content.
- Readings and charts use separate grids, each with uniformly sized cards in the user's order. Each grid adds columns as space permits.
- Plots fill their cards. Line, scatter and bar charts share a drawing height at the same base font size. Different chart types and readings can stand beside one another.
- Running text wraps into columns of about 36rem side by side. The groups of «Einstellungen» and the circuits of «Temperaturanpassung» use additional columns as the width allows.
- The header selects among the three F27 layouts according to its contents and available width.
- Up to 30em every card takes the whole width, one under the other. Datapoint, component, change-log and error tables stack their rows (F3). On phones the energy comparison keeps each consumer’s name, cost, consumption and percentage shares together. A long name can wrap and every amount remains accessible with enlarged text.
- The login page is one panel of at most 26rem, centred; in a window up to 30em wide it keeps a margin of 1rem.
- Every text stays inside its card at 1280 and at 400 pixels, and nothing widens the page.

## F33 Settings saved together and heating change history

The change history records device writes with the signed-in user and the old and new values. Changes detected outside this interface are labelled `<external>` and show an observation interval. The audit API and System data export retain local settings changes grouped by save.

- **Personal settings.** Language, display level, dashboard edits, circuit names and circuit use apply on input. Text fields save after a pause or when focus leaves them. Circuit use is «Gebäude» or «Schwimmbad». The preference controls which settings are relevant in the interface. Device writes still require confirmation.
- **Shared settings.** The server and energy fields form one draft. The automatic save validates every changed value and stores the draft in one transaction. Invalid fields show their reason and the first receives focus. During the write the shared form waits and personal preferences remain available.
- **Save status.** The form shows whether changes are pending or saved. Leaving the form triggers validation of pending edits.
- **Permissions and storage.** Operating and energy changes require F20 permission (`OIDC_ADMIN_GROUP`). Other users can save their own display level and overview; a request that also changes an operating or energy setting is refused in full. The permission message says «Nur Mitglieder der in OIDC_ADMIN_GROUP festgelegten Gruppe dürfen diese Einstellungen ändern.». With `SETTINGS_DIALOG=false`, personal preferences and energy settings remain available. Without a database, the level and overview are kept in this browser. Language is always a browser preference.
- **Recorder credentials.** Deleting stored credentials in «Zugangsdaten für die Aufzeichnung» (F20) remains a separate action outside the draft.
- **Grouped audit entry.** A save with logged server changes creates one entry with its time and user. It holds effective operating values before and after, energy values identified by their F23 field paths, display level and overview changes. The audit API and data export mark changes to another user's overview without exposing their arrangement. A recorder-credential entry (F20) contains old and new usernames and a password-changed marker. Saving an overview arrangement (F28) or selecting a level in the account menu (F29) also creates an entry. Unchanged saves, browser-only preferences and the automatic updates listed in A45 create none.
- **Conflicting energy changes.** Each save includes the energy version loaded by the form. A version conflict refuses the save and preserves the entire draft. The page loads the newer settings and requires an explicit draft/stored choice for each conflict. A whole-list or whole-period conflict shows its differences line by line; the selected version replaces the entire list or period. A conflicting fixed fee allocation is also one choice. Its comparison shows both values for each differing consumer share; an omitted share counts as 0 on a side that uses fixed shares. Applying checks the current draft again and uses the chosen allocation in full. Newly conflicting values require a choice, while unchanged value pairs retain their previous choices. Invalid numeric input prevents applying, just as it prevents Save.

  Applying combines independent edits with the selected values in the draft, updates its baseline and clears the save refusal. The next save stores the result. Repeated Save before applying remains refused. Periods match by start date and other lists by position, preserving independent additions and removals. Operating drafts are retained. Cancel loads the newer stored energy values. A failed merge preserves the draft.
- **A text that is no number is never a value.** A number field of the energy costs keeps a text that is no number as typed, also when its period gets another start date or a line before it is added or removed. Validation keeps the draft open: each such field is marked and named with «‹Text› ist keine Zahl.», and the stored value stays. A required number field left empty is named «Das Feld ist leer. Geben Sie eine Zahl ein.». An optional number field left empty, such as the power of a heating element, saves as no value. A low-tariff price that is no number leaves with the tariff times when «Doppeltarif» is switched off; the stored low-tariff price stands again.
- **Device writes.** Each datapoint write keeps its own entry (F5, F19): datapoint, pre-write value, reported new value, requested value when read-back differs or fails, time and signed-in user. The sign-in label is «SmartGuard-Anmeldung» or «Single Sign-on, Kennung ‹subject›». An OpenID Connect user's entry names that user and the provider's subject identifier; the shared SmartGuard service account is not used as the actor.
- **External changes.** When a recorder settings check detects a different value without a corresponding write through this interface, the actor is `<external>`. The time is the interval between the last reading of the old value and the first reading of the new one. The entry identifies no external user or exact modification time.
- **Filters.** «Herkunft» offers «Alle» and the origins present among heating-system changes, `<external>` and «In dieser Oberfläche». «Bereich» offers the installation's areas. «Datenpunkt» filters the selected area. An older link to local settings opens the heating change history.
- **Existing history.** Entries written before F33 retain their old and new values. The audit API and data export still include individual operating and energy entries. Older device writes retain their recorded username.

## F34 Data export

A signed-in user selects data and downloads it for analysis, spreadsheet use or archiving.

- **Selection and progress.** System offers independent choices for current readings, time series, the log and user configuration. Additional CSV files require time series. Choices that need a history database stay disabled when recording storage is unavailable. Download stays visible and disabled until the user selects an area. Starting an export locks the choices and button while the service prepares and sends the file. The page identifies the current phase and shows completed work where a count is available. Returning to System retrieves the user's job. A failed preparation gives the cause. An interrupted transfer can use the prepared file again.
- **Files.** Selections without CSV produce one `meiertobler-export-‹Datum›-‹Uhrzeit›.json` file, with a UTC date and time in the filename. It contains each selected area once and a header describing the schema and application versions, export time, time zone, selection, database snapshot, device serial number, catalogue SHA-256 and datapoint count, recording interval and keepalive, retention settings, excluded columns, privacy scope and explanations of units, missing values and times. Each included table has its row count, earliest and latest time and retention information. Selecting «Messreihen» with «CSV zusätzlich» produces one ZIP archive containing the same JSON file and `history_raw.csv`, `history_aggregate.csv`, `history_meta.csv`, `recorder_timing.csv`, `energy_quarter.csv`, `energy_pause.csv` and `energy_model_topology.csv`. Current readings, the log and configuration remain in JSON. The archive contains no README or other description file. JSON ends with `integrity`, including the written row counts, only after every selected table is complete.
- **«Aktuelle Messwerte».** Each export requesting this area performs fresh sequential GETs of every readable catalogue point of the controller and discovered enabled parts (A54). The existing system identity and version documents are read once under `current.device.identity` and `current.device.versions`, with their raw JSON, individual times, HTTP status and errors. Local document failures preserve later reads; a global transport failure stops further device requests. Discovery preserves labels, enabled flags, raw configuration and individual configuration errors. Every point includes raw JSON, its redacted JSON text, HTTP status, interpreted Reading, state and request/completion times. States are `value`, `missing`, `invalid`, `failed` and `not_attempted`. A local point failure leaves later points available. The first connection, certificate or timeout failure stops further reads and gives every remaining planned point an explicit `not_attempted` row. A global discovery failure produces `capture_state: "failed"`, an explicit error and no fresh observations; selected stored time series, log and configuration still download. A device login refusal instead invalidates the session and refuses the entire download with 401. Capture start/end and individual response times are distinct from sensor timestamps and are not simultaneous measurements. Schema version 3 keeps the previous monitor representation separately under `recorder_snapshot`, with its original times, age, stale flags and recorder status. Fresh capture works without a database and precedes any database transaction. The UI states that current values are read sequentially before the download.
- **«Messreihen».** The export includes every retained row of raw readings, 15-minute minima, averages and maxima, estimated energy per consumer and quarter hour, recording-timing periods and recorder counters. Dictionaries explain the included series and consumers. Stored rows are exported without thinning, interpolation or reconstruction. A missing reading is `null`; the stored data does not distinguish a missing sensor from a failed read. Energy amounts use kWh for heat-pump consumers and hours switched on for electric heating elements; each row names its unit. Covered seconds describe known input values. A raw sample's validity depends on the recording-timing periods and the next observation; a gap can end it before the next stored sample. Retired and unknown series retain their keys.
- **«Protokoll».** The export retains change events with their time or observation interval, origin, user, sign-in method, previous, new and requested values, outcome and grouped save items. Device-setting observation intervals, with their first and last observations, remain in a separate table. Events can describe configuration that is no longer current and are included even when «Benutzerkonfiguration» is unselected. Other users' overview layouts are replaced by a change marker, as in «Änderungen» (F33). If another or unidentified user's items cannot be parsed safely, the entire item list becomes a secret marker; the event retains its time and user. Selecting only the log includes only its datapoints in the series dictionary. An owner counts as the user who exports only when his stored identity is valid JSON text of exactly his identity; any other stored owner proves nothing.
- **«Benutzerkonfiguration».** This area includes saved operating settings; effective values with their defaults, environment values, saved overrides and sources; all energy settings and tariff periods; and the exporting user's saved display level and overview layout. The page also supplies its current language and, when the view is stored locally, its display level and overview layout. It reads no other browser-storage entry. These settings travel in the POST body when the job starts. The service accepts supported language and display-level codes and a layout that is a JSON object; invalid settings return `export_bad_preferences`. It applies no separate layout-size limit to a browser view. The request body is limited by `EXPORT_MAX_BODY_BYTES`, which defaults to 16777216 bytes (16MB); larger requests return `export_too_large` with the limit. The POST routes require a valid session, reject a request marked cross-site before reading its body and then verify the session's CSRF token from the form. Supplied settings appear under `browser_preferences` with `source: "browser"`. GET requests and POST requests without `prefs` report `source: "not_provided"`. Effective operating values come from settings in the same database snapshot as the exported rows. Without a database, configuration contains effective values from environment settings and defaults, any supplied browser settings and `stored: "no_database"`, with no saved server rows (A55). Selecting current readings as well still produces one JSON file.
- **Formats.** CSV files use UTF-8 with a byte order mark, semicolon separators, decimal points and CRLF line endings. Time columns have an adjacent `…_iso` column. Missing values produce empty fields. Text that a spreadsheet could interpret as a formula receives a leading apostrophe in CSV; the JSON value receives no such prefix. Each CSV has the same rows and columns as its JSON table.
- **Excluded data.** Each table has an explicit list of exportable columns. The entire recorder-credential table, including its username, is excluded. Passwords, encrypted passwords, keys, login hashes, session and access tokens, private keys, connection strings and secret files are excluded from the export. The header lists excluded columns and their reasons.
- **Access.** Any signed-in user can export through a SmartGuard or OpenID Connect session. `OIDC_ADMIN_GROUP` membership and the display level add no export restriction (A47). Requests without a session return `no_session`.
- **Read-only operation.** The export uses the recorder's paced read client. Device discovery and individual point reads precede the consistent database snapshot. The service prepares one export at a time. A job may wait for the device or another export. Preparing the file has no overall time limit. A failed individual device request follows the device connection policy.
- **Delivery and failures.** The service writes the selected tables in batches to a temporary file. A job advertises the attachment only after writing the complete JSON document or ZIP directory. The browser streams the prepared file. A new request for the same prepared file needs no device or database reads. Direct clients of the existing streaming API continue to receive an attachment stream.

## F35 Network-operator guidance from the selected tariff

The installation status and the help for the controller's blocking command 2052 and status 2053 explain the published network-operator context of the tariff currently in effect. No additional setting is required.

- **Selection.** The latest tariff period whose start date has arrived supplies the template. Its city, tariff profile and product must resolve to one utility, and a stored utility must match that result. Manual, future-only, unknown, inconsistent and ambiguous selections supply no operator-specific claim. The API names the provenance `selected_tariff`; this association does not establish the installation's physical network operator.
- **Stadtwerk Winterthur.** The status panel includes links to the operator's ripple-control page and its December 2025 installer FAQ. Before 1 January 2028, the guidance says heat-pump curtailment is no longer necessary and existing ripple controls may continue until the announced shutdown. From that date, it identifies 1 January 2028 as the operator's published shutdown date and keeps the actual reported blocking signal authoritative. The calendar changes the explanation only. Active signals remain visible at every date, without inferred blocking schedules or device changes.
- **Presentation and refresh.** The short explanation appears with the electricity-grid signals in the existing status popover and in the help facts of 2052 and 2053, in German, English, French and Italian. Existing expert details and signal controls remain available. The existing recorder-status response supplies the context from cached energy settings, without another database or device query. A successful tariff save refreshes that status once, including when the recording interval is one day; it starts no additional polling loop. Older responses cannot overwrite a newer refresh.
- **Data source.** Operator profiles and source URLs are stored separately from annual tariff prices in `crates/catalogue/network-operators.json`. [Stadtwerk Winterthur's published information](https://stadtwerk.winterthur.ch/Kundendienst/Auskunft/Rundsteuerung) and [installer FAQ](https://stadtwerk.winterthur.ch/dam/jcr%3A4415e450-151b-4584-b0cc-ae97aa06a5a8/Fragen%20und%20Antworten%20zur%20Rundsteuerung%20f%C3%BCr%20Elektroinstallateur_innen.pdf) provide the statements and announced date.

## F36 Names for parts and use of heating circuits

- Datapoint and series names are editable in reading cards, chart legends and installation tables. The same source uses the saved name throughout the signed-in view. Clearing the name restores the translated default from the device or catalogue. The source key includes the unit so two circuits with the same datapoint number can have separate names. Names persist when the overview layout is reset. An automatic card title follows its source name when the title includes it, and a title set for the card takes precedence.

- Device tables omit sensors identified as uninstalled. The System inventory lists them under «Nicht in Betrieb». A reading with a diagnosed problem keeps its row and shows the reason in a popup on its warning or error dot.

The default name of each part comes from the controller's configuration. Each user may give a part a personal name in Settings. Clearing it restores the latest device label. Navigation, page headings, dashboard defaults and the energy report use the same names. Explicit chart titles remain as entered. System retains the device labels and addresses. A part with an empty label uses its technical designation.

Each heating circuit offers «Gebäude» and «Schwimmbad». «Automatisch» uses the controller label and names the detected purpose when the label identifies it. A pool also offers automatic, external and internal control. Its automatic option names the detected control when the controller label identifies it. A user can override either detection or return to automatic. The technical circuit number identifies the connection independently of its name. The personal choice controls the interface. Energy accounting uses the recorded operating states and measurements.

For a building, Beginner and Standard offer room and heating-curve settings. For a pool they show the available flow and return temperatures, operating state, pool temperature setpoint (5801), switching differential (5802), flow-temperature setting (5803) and whether a pool sensor is present (5804). The unit page shows the stored pool setpoint for external control too. «Profi» can change it when the device offers the setting. The external controller still requests the heating, and the pool’s measured water temperature is a separate value. See the manufacturer’s [pool circuit diagram, section 3.6.7](https://assets.ctfassets.net/55zoubyadgjo/7y8aOEc5QZgti5w3YciPbD/d3afb5e5149db315427d6c2472ca5ccc/SmartGuard_2.0_-_Technische_Dokumentation_und_Installationsanleitung.pdf#page=34).

## Assumptions

- **(A1)** Writes send `{"value": …}` with content type `text/plain`. The [SmartGuard integration for Home Assistant](https://github.com/martins-netizen/ha-meiertobler-smartguard/blob/5b4bd7a6674ea67d75400ba19a6ead156a7a5b97/custom_components/meiertobler_smartguard/api.py) uses that format and reads back a changed mode; the manufacturer's curl example uses the same JSON body.
- **(A2)** The "setpoints" of the circuit graph are the room setpoints 5201 and 5202; the limits are 5222 to 5225.
- **(A3)** The compressor graph uses compressor 1 (1033) on the models with two compressors.
- **(A4)** F21 writes without the F5 confirmation question. Selecting a step and "Übernehmen" are separate actions; the proposed and reported values are visible together, and each step changes the correction by 0.5K.
- **(A5)** The manufacturer's document specifies no step for 5203 or 5204. F21 uses the 0.5K step observed in the manufacturer's app. A value set between steps on the device is displayed unchanged.
- **(A6)** The manufacturer's app shows one slider per circuit and logs a room temperature setpoint correction in K. Whether it writes 5203, 5204 or both has not been measured. F21 therefore provides separate heating and cooling controls.
- **(A7)** Tariffs use a fixed Swiss clock rule with summer time: UTC+1, or UTC+2 between the last Sundays of March and October. This rule is applied to every accepted year; historical Swiss time-zone changes are not represented.
- **(A8)** Energy settings use the operating-settings permission (F20) and remain available with `SETTINGS_DIALOG=false`; they have no environment-variable overrides.
- **(A9)** Tariff examples require verification against the actual supplier, meter and household eligibility. Unpublished or local price components need manual confirmation. F24 estimates circuit consumption from the available sensors. Tank temperature rise and immersion-heater running time provide further estimates where separate meters are unavailable.
- **(A10)** F24 lists the circuits of the recorder's last discovery of the parts in use and every circuit with stored samples of its state 5003.
- **(A11)** The report lists the known circuits and hot water. The installation total includes the shared electricity of older archives once.
- **(A12)** Status 1154 identifies the operating purpose. Circuit state 5003 and the measurements in F24 determine how the recorder allocates the electricity.
- **(A13)** The model-based estimate range exists only when every projecting model has at least 48 covered hours; its probability coverage has not been established.
- **(A14)** The lower bound of the kWh range never falls below the recorded total. The CHF range is the CHF estimate (recorded and projected) plus the lowest and the highest of the four products d × p, with d either −min(margin, projected kWh) or +margin, and p the lowest or the highest price per kWh of the projected quarter hours that have a tariff. A zero or negative price therefore keeps the lower bound at or below the upper bound. Without a priced projected quarter hour there is no CHF range.
- **(A15)** The share of projected hours on the monthly mean is counted only while a degree-hour model projects.
- **(A16)** A slot of the weekly or daily profile counts as covered with at least one covered hour.
- **(A17)** Elapsed time before the first recording is projected like a gap where recordings support a model, and so is the time from now to the end of the selected range.
- **(A18)** The models are fitted to the last 365 days before now. Before the first hourly storage of quarter hours, they are fitted to the recorded quarter hours of the selected range alone.
- **(A19)** The historical setting `assignment.pool_circuit` remains readable and is preserved on a save, but has no effect on calculation or circuit selection.
- **(A20)** Circuit 50 uses colour slot 1, circuit 60 slot 7 and circuit 70 slot 9. Projections use a separate fill.
- **(A21)** «Energieanteil» and «Kostenanteil» count recorded and projected amounts together.
- **(A22)** The group «Energiekosten» stands outside the fields of the operating settings, so it also shows with `SETTINGS_DIALOG=false`.
- **(A23)** Fixed percentages start with 100% for the first consumer returned by the settings API.
- **(A24)** The method list and the model-based estimate range show only while time is projected.
- **(A25)** The current manufacturer catalogue lists no volume-flow measurement per circuit. Weighting by temperature difference alone assumes equal flows. Only a measured flow for each branch can account for differences in flow rate.
- **(A26)** A circuit's heating and cooling are projected by one heating degree-hour fit, so an hour without heating degree hours gets the circuit's base load.
- **(A27)** The energy settings offer 88 MeteoSwiss stations with complete monthly means. Aadorf / Tänikon remains the default for existing settings.
- **(A28)** The monitoring system, its alarm rules, thresholds, Telegram messages and dashboard belong to the development/coder deployment, as it answered on 2026-12-01. F25 supplies the values only; no threshold is set in the settings dialog.
- **(A29)** The extra reads of F25 are stored in the history like the recorded series, so the fault history stays in the database too.
- **(A30)** Time before the first tariff period is priced with that period's prices. The stored settings stay unchanged, and the page names the assumption with the first period's date.
- **(A31)** F26 reports exactly 24 hours, including partial first and last hours. For a quarter hour cut by either boundary, energy and coverage are recalculated from raw readings for only the part inside the requested period. If those readings are unavailable, that part counts as missing data and is projected where a model is available.
- **(A32)** A report reaches at most 100 years (36525 days) after now, since its projection walks every quarter hour up to its end; a later end is refused as `energy_too_far_ahead` with the last allowed date.
- **(A33)** A new user starts at «Standard», with the complete overview and access to all existing pages (F29).
- **(A34)** The room setpoints 5201 and 5202 are room temperatures and stretch the axis of the flow temperature. The circuit chart displays their values in its legend and lists them in «Datenreihen» as series that are off until the user switches them on (F7).
- **(A35)** The threshold of the sensors that run together is the setting `CHART_TOGETHER_THRESHOLD` of the group «Grafiken», default 0.5K, from 0 to 5K (F20, F30).
- **(A36)** Controller datapoint 2052 requests or cancels a block of heat pump operation; 2702 requests the Smart Grid mode. Their reported counterparts are 2053 and 2703. These commands do not change the grid operator's signal. A reported signal alone establishes no physical operating state of the heat pump. Editing these commands requires «Profi» (F29).
- **(A37)** The four controller datapoints keep their document names «EVU-Sperre Befehl» (2052), «EVU-Sperre Status» (2053), «Smart Grid Befehl» (2702) and «Smart Grid Status» (2703). EVU stands for «Energieversorgungsunternehmen». Their help explains how the grid operator can request a temporary block to relieve the electricity grid, including a Rundsteuerkommando, a remotely transmitted switching command. Smart Grid means «intelligentes Stromnetz»; «Smart Grid Status» shows the operating mode reported by SmartGuard. The labels of their values stay unchanged.
- **(A38)** Display levels grant no permissions. Every signed-in user may choose every level; the existing session and `OIDC_ADMIN_GROUP` write checks still apply (F29).
- **(A39)** «Standard» retains every page and settings group available before display levels. At «Einsteiger», the «Alle Einstellungen» button reveals the operating groups and «Energiekosten» without changing the level. «Einstellungen» in the account menu opens `/settings?all` at every level. A link to a section, such as `/settings#energy`, also shows every group, including when opened from help (F4, F20).
- **(A40)** «Profi» shows the datapoint number beside the name (F3).
- **(A41)** Editing circuit datapoints 5222, 5223 and 5225 requires «Profi» (F29). Datapoint 5224 («Vorlauftemperatur Max. Heizen») is read-only.
- **(A42)** The view is stored per sign-in identity: `device:<SmartGuard username>` for the SmartGuard login, `oidc:<subject>` for OpenID Connect, so a SmartGuard user and an identity-provider user of the same name keep separate views (F28).
- **(A43)** Where the pages fold into «Menü», the account button stays visible beside it, so language, display level and sign-out are reachable without opening the navigation (F27).
- **(A44)** Dashboard changes save to the personal profile as they are made. Subsequent edits remain available during an ongoing write. A failed write can be retried with the latest changes.
- **(A45)** The overview automatically stores its visit count, layout format, known default cards and whether the user has chosen a level. Chart series and limit switches (F7) save on each click. Changes limited to this bookkeeping create no log entry. A user with no stored view starts at «Standard» with no custom arrangement (F33).
- **(A46)** Language stays in the browser and is never sent to the service. Saving only the language creates no change-log entry (F33).
- **(A47)** The export needs a session and no right to change settings. It offers nothing that «Änderungen», «Einstellungen», «Energiekosten» and the graphs do not offer the same session. The display level is a view and decides nothing (A38).
- **(A48)** The files of the archive are stored without compression, so the archive is as large as its files; a compressor or the file manager of the user reduces it.
- **(A49)** Every time of the files is UTC with the offset +00:00 next to the seconds since 1970; no local time is added, because the service has no time zone database.
- **(A50)** The explanations in the header of the JSON file are English; the texts of the page follow the language of the interface.
- **(A51)** One export runs at a time per service, because each holds a database connection for its whole time and the pool of the service has four.
- **(A52)** A failure after the download started cannot change the status of the answer. The download breaks off and the cause goes to the log of the service; failures that are known before the first byte, such as a missing or unreadable database, are told in the page.
- **(A53)** The log of the export holds every entry, also those of other users; of an entry of another user the overview arrangement is replaced by its mark that it changed, as in «Änderungen», and an item that cannot be projected safely by one secret item. An entry without a recorded identity counts as one of another user.
- **(A54)** Fresh current observations use the same dynamic catalogue series inventory as recording, for the controller and freshly discovered enabled parts. Configuration discovery uses the existing device client and session credentials; no password or token is exported. Sensitive JSON fields and known session credentials are redacted in every representation, including raw text. Unstructured non-JSON response text and error bodies are omitted. The separately preserved `recorder_snapshot` remains a prior monitor round, not evidence of a simultaneous device capture.
- **(A55)** Without a history database, the export can read fresh current device values and include effective local settings. It includes no saved configuration rows. A mixed request lists unavailable time-series and log areas in `header.unavailable` and returns available areas as one JSON file without CSV. A request containing only database-dependent areas returns 409 `export_no_database`. The page disables «Messreihen», «Protokoll» and «CSV zusätzlich».
- **(A56)** The files of the archive are the JSON file and the CSV files of the time series; the log, the configuration and the current readings have no CSV file.
