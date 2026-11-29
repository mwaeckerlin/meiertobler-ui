# Features

Reader: whoever operates, uses or develops meiertobler-ui. Source: the order of 2026-11-29 to build a complete web interface for the Meier Tobler SmartGuard 2.0 local API, and the decision of the same day to keep the history in PostgreSQL or MariaDB/MySQL. Every feature has its tests in [TESTS.md](TESTS.md).

## User story

![User story](user-story.svg)

<details>
<summary>PlantUML</summary>

```plantuml
@startuml user-story
state "Login" as Login
Login : {{salt\n{\n  <b>SmartGuard\n  Benutzername | "installer   "\n  Passwort     | "************"\n  [Anmelden]\n  Sprache | ^Deutsch^\n}\n}}
state "Übersicht" as Overview
Overview : {{salt\n{\n  Übersicht | Heiz-/Kühlkreis 50 | System | [Abmelden]\n  Störungen: Keine Störung gemeldet.\n  Aussentemperatur IST 5.2 °C | Leistungszahl 2.7\n  [24 Stunden] | [7 Tage] | [30 Tage] | [1 Jahr]\n  Temperaturen, Leistung, Verdichter, Heizkurve, Zustände\n}\n}}
state "Teil der Anlage" as Unit
Unit : {{salt\n{\n  <b>Heiz-/Kühlkreis 50\n  Auf dieser Anlage in Betrieb.\n  [Alle Werte neu lesen]\n  {# Datenpunkt | Wert | Bereich\n  Raumtemperatur SOLL Heizen | "21.5" [Speichern] | 5.0 … 30.0 °C }\n}\n}}
state "Bestätigung" as Confirm
Confirm : {{salt\n{\n  Von 20.0 °C auf 21.5 °C setzen?\n  [Bestätigen] | [Abbrechen]\n}\n}}
state "System" as System
System : {{salt\n{\n  Identität | Versionen\n  In Betrieb | Nicht in Betrieb\n  Alle Wärmepumpen-Modelle\n}\n}}
[*] --> Login
state "Identitätsdienst (OpenID Connect)" as Provider
Provider : {{salt\n{\n  Username | "home-user"\n  Password | "********"\n  [Log in]\n}\n}}
Login --> Provider : Anmelden (with OpenID Connect)
Provider --> Overview : signed in
Provider --> Login : refused, wrong group, foreign state
Login --> Overview : login accepted
Login --> Login : login refused, device unreachable, trust failure, rate limit
Overview --> Unit : link of a unit
Overview --> System : System
Unit --> Confirm : Speichern with a valid value
Unit --> Unit : invalid value (message, nothing sent)
Confirm --> Unit : Bestätigen (written, read back) / Abbrechen
System --> Unit : link of a unit, disabled unit or other model
Unit --> Overview : Übersicht
Overview --> Login : Abmelden, session expired, device refuses the login
Unit --> Login : session expired, device refuses the login
@enduml
```

</details>

## F1 Datapoint catalogue

The interface knows every datapoint the manufacturer document «SmartGuard Netzwerk und Datenzugangspunkte» (stamp «11-2025») describes: 184 datapoints, 152 of them read-only and 32 writable, of the controller, the heating/cooling circuits 50, 60 and 70, the heating buffer, the hot water heater, the cooling buffer, the hot water circulation and the seven heat pump models with nine cascade instances each, plus the identity, versions and configuration answers. Name, type, unit, minimum, maximum, enum labels and access of every datapoint come from this list and from nowhere else.

## F2 Login and session

Without OpenID Connect (F16), the user logs in with the username and password he set over the Wi-Fi of the SmartGuard; there is no account of the interface itself.

- The login page shows «Benutzername», «Passwort», the button «Anmelden» and the language choice. The service checks the login by reading the identity of the SmartGuard with it.
- An accepted login opens the overview. A refused login shows «Der SmartGuard hat den Benutzernamen oder das Passwort abgelehnt …» and empties the password field.
- The session ends when the user clicks «Abmelden», after the idle timeout (default 30 minutes without a request), after the absolute timeout (default 12 hours), or when the SmartGuard refuses the login of the session, for example after a password change. The login page then names the reason.
- The login is kept only in the memory of the service; it never reaches a log, the browser storage or a disk. The browser holds only a session cookie that scripts cannot read and that no other site sends.
- More than 10 login attempts from one client address within 15 minutes are refused with «Zu viele Anmeldeversuche von dieser Adresse …»; limit and window are settings. Behind a reverse proxy the address is the one the proxy saw; an address a client writes into the request does not count.

## F3 Reading every datapoint

Every part of the installation has a page with all its datapoints of the catalogue: the controller, the circuits 50, 60, 70, the heating buffer, the hot water heater, the cooling buffer, the circulation and each heat pump instance.

- The page names the part, the label the SmartGuard holds for it and whether it is in use on this installation.
- The datapoints stand in three tables, «Messwerte» (numbers), «Zustände» (options and yes/no) and «Einstellungen» (writable), each row with the German or English name, the number of the datapoint, the value with its unit and the documented range.
- Every row reads its value from the SmartGuard when the page opens; «Alle Werte neu lesen» reads all of them again.
- Answers that differ from the document are shown as states, never as a crash: a sensor value of −273.15 °C or no value is «Kein Messwert: der Fühler fehlt …»; a boolean where the document names a number (2053) shows the option with the note «das Gerät sendet Ja/Nein statt einer Zahl»; a value outside the documented range or an option the document does not name carries a note; a datapoint the SmartGuard rejects or does not offer shows the matching message of F10.

## F4 System page

The page «System» shows the identity (device type, global device ID, serial number) and the versions (hardware, firmware, parameters) of the SmartGuard, the heat pump model that datapoint 1101 names, and the configuration of the controller, every fixed part and the nine instances of that heat pump model, split into «In Betrieb» and «Nicht in Betrieb». The navigation lists only the parts in use; the pages of the others stay reachable from this page. «Alle Wärmepumpen-Modelle» links the pages of all seven models and nine instances each. «Aufzeichnung» says whether the history is recorded, its interval, the time of the last sample and of the last aggregation, and the reason of the last failed round. The serial number for every request comes from the identity and is never configured.

## F5 Writing every writable datapoint

Every writable datapoint has an editor in its row, fitting its type: a number field with minimum, maximum and unit; a list of the options of the document; a switch for yes/no.

- «Speichern» checks the value against type, range and options. An invalid value shows the reason, for example «Der Wert liegt über dem Maximum 30.0.», and nothing is sent.
- A valid value asks «‹Name› von ‹alt› auf ‹neu› setzen?» with «Bestätigen» and «Abbrechen». «Abbrechen» sends nothing.
- «Bestätigen» writes the value, reads it back and shows «Gespeichert. Der SmartGuard meldet jetzt: ‹Wert›», or the value the device reports instead, or the reason the read-back failed.
- A value the SmartGuard refuses shows «Der SmartGuard hat den Wert abgelehnt (Status ‹n›). Der bisherige Wert gilt weiter.»
- The service checks every value again before it sends it, so no request of a browser reaches the device unchecked.

## F6 Overview

The overview shows the current faults (fault inputs 1004 to 1006 of the controller and the alarm 1168 of each heat pump), tiles with the current values (outdoor temperature, flow temperature of each circuit in use, hot water temperature, electrical and heating power and coefficient of performance of each heat pump, operating mode 1106, utility lock 2053, Smart Grid status 2703), and the graphs of F7. It reads the values again every recorder interval.

## F7 Graphs

For each graph, series of parts not in use or without values are left out.

1. Temperatures: outdoor 1115 with condenser inlet 1008 and outlet 1009 of the heat pump; per circuit in use flow 1001 and return 1002 with the room setpoints 5201 and 5202 and the flow limits 5222 to 5225; hot water 1021 of the heat pump and 1001 of the hot water heater with the setpoint 1131; the buffers 1001 of 2/1 and 4/1.
2. Power: electrical power 1049 and heating power 1050 in kW, labelled with their resolution of whole kilowatts, and the coefficient of performance 1050/1049 derived from them.
3. Compressor per day: running hours and switching cycles of each local day, from the daily differences of 1033 and 1038 (on models that split the counters, of their parts times their factors).
4. Heating curve: flow temperature against outdoor temperature as dots, with the limits 5223, 5224 and 5225.
5. State timeline: 1106, 2053, 2703, per circuit 5003, 5004, 5009, per heat pump 1168, each stretch of equal value as one block.
6. The tiles of F6.

Every line chart has a legend for two or more lines, a crosshair with the values at the hovered time, and a table view; columns and dots name their value on hover. In recorder mode the periods «24 Stunden», «7 Tage», «30 Tage» and «1 Jahr» are offered; up to two days the graphs show every sample, longer periods the 15-minute averages, the newest quarter hours included; a series never carries more than 1000 points, longer ones are averaged. A period chosen later always wins over an answer for an earlier choice that arrives late.

## F8 History recording

With a recorder login and a database configured (the address with or without the password, the password then from its own secret), the service reads the graph datapoints of the parts in use every recorder interval (default 60 seconds) and stores them in PostgreSQL, MariaDB or MySQL. It keeps every sample for the raw retention (default 30 days) and 15-minute minimum, average and maximum for the aggregate retention (default 10 years). It creates its tables on start and reads the parts in use again every hour. The history is served only to logged-in sessions.

## F9 Graphs without recording

Without a database or without a recorder login, nothing is recorded; the overview says «Ohne Aufzeichnung: die Grafiken zeigen die Werte seit dem Öffnen dieser Seite.» and draws the values it read since the page opened.

## F10 Error messages

Every failed request names its cause from the user's side, with the technical detail below it: the SmartGuard is unreachable (also a dropped connection), it did not answer within the timeout, its certificate does not match the configured trust, it refused the login, it refused the value, it does not offer or refuses a datapoint, or this interface itself does not answer or the user's device is offline.

## F11 Languages

The interface speaks German (Swiss spelling, the default) and English; the choice in the header or on the login page is kept in the browser. Datapoint names and option labels in German are those of the document.

## F12 Device trust

The operator gives the CA certificate of the SmartGuard, the SHA-256 fingerprint of its certificate, or both. With the CA, the certificate must be signed by it and carry the configured device name as common name or DNS name (default: the host of the device address; the real device says CN=6151). With the fingerprint, the certificate must be exactly that one. Without either, the service does not start and names both settings. Verification is never switched off.

## F13 Requests toward the device

The service sends one request at a time to the SmartGuard, with a minimum gap between two requests (default 250 milliseconds) and a timeout on every request (default 10 seconds). The browser never talks to the device.

## F14 Container image

The service is one container image, `mwaeckerlin/meiertobler-ui`, without shell, running as an unprivileged user on port 8080, with the interface built in. The pipeline tests and publishes it for amd64 and arm64.

## F15 Fake SmartGuard

For the tests, `smartguard-fake` serves every documented endpoint over TLS 1.3 with a CA created at its start and Basic Auth, stores every write, answers like the measured device (including 403 on the controller paths of 100000 + id, 501 on the datapoint listings, the boolean of 2053 and −273.15 °C on 1002 of circuit 60) and simulates a refused login, a missing datapoint, a refused value, a slow answer and a dropped connection on request.

## F16 Sign-in through OpenID Connect

An operator can let the users sign in through the identity provider of the organisation (Authentik) instead of the SmartGuard login.

- With OpenID Connect configured, the login page shows only «Anmelden»; it leads to the identity provider and back. The SmartGuard login form is gone, and a login sent to the old address is refused.
- The service talks to the SmartGuard with its own login from secrets, the same one the recorder uses. Without that login, the service does not start and names both settings.
- The identity provider decides who enters, for example only the group «Home». The service can check a group a second time; then a user without it sees «Ihr Konto gehört nicht zur Gruppe, die diese Oberfläche verlangt.»
- A sign-in that this browser did not start, or that is older than 10 minutes, is refused with «Diese Anmeldung wurde nicht in diesem Browser begonnen oder ist abgelaufen.» An identity provider that cannot be reached, a refused sign-in and an answer that fails the check of issuer, audience, nonce or signature each name their reason on the login page.
- «Abmelden» ends the session of the service and then leads to the logout page of the identity provider.
- The session timeouts of F2 apply; the header shows the name the identity provider gives.

## F17 Session cookie over HTTP

The session cookie carries the flag `Secure` by default. An operator who serves the interface over plain HTTP inside a closed network switches it off.

## F18 Base path

The interface answers below a path prefix such as `/meiertobler/`, with the prefix kept in every address: pages, styles, scripts, WebAssembly, API, sign-in and cookie. Without a prefix it answers at `/`.

## Assumptions

- **(A1)** Writes send the body `{"value": …}` with the content type `text/plain`, as the Home Assistant integration does with verified read-back; the document's curl example sends the same body.
- **(A2)** The "setpoints" of the circuit graph are the room setpoints 5201 and 5202; the limits are 5222 to 5225.
- **(A3)** The compressor graph uses compressor 1 (1033) on the models with two compressors.
