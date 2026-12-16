# Frontend for Meier-Tobler Heat-Pumps

See what your heat pump is doing, adjust the heating and check who last changed a setting. This local web interface connects to the Meier Tobler SmartGuard 2.0 controller. After a change, it reads the setting back from the controller so you can check the result.

![Overview](doc/screenshots/overview.png)

The controller provides readings and settings through its local application programming interface (API). The catalogue lists 184 datapoints, including 32 writable settings. The available values depend on your equipment. The interface runs in one container on the building network. Connect PostgreSQL, MariaDB or MySQL to keep measurements and a log of setting changes.

To try the interface with simulated readings, see [Try the simulator](#try-the-simulator). For daily use, see [Overview and history](#overview-and-history), [Building and swimming pool circuits](#building-and-swimming-pool-circuits) and [Energy costs](#energy-costs). To connect your own controller, start with [Installation](#installation).

[Features](FEATURES.md) · [Tests](TESTS.md) · [Architecture](ARCHITECTURE.md) · [Changelog](CHANGELOG.md) · [Bugs](BUGS.md) · [Security workarounds](SECURITY-WORKAROUNDS.md)

## Usage

### Sign in and navigate

Open the address supplied by the operator. In the sample installation this is `http://localhost:8467`. An installation with OpenID Connect sends you directly to the identity provider and returns you to the page you opened after sign-in. Otherwise, sign in with the SmartGuard API username and password. The interface has no separate local user account.

A failed login keeps the entered username and password in the current form and names the reason. Sessions have no time limit by default. The operator can set an idle timeout, a maximum age or both. Automatic requests from an open page count as activity for the idle timeout. Sign out, a configured timeout, a server restart or a SmartGuard login refusal ends the session; the page explains why another login is needed.

The header gives access to the pages, the installation status and your account. Choose how much detail to show:

- Beginner shows Overview, Room temperature and Energy costs.
- Standard is the default. It also shows System components, Changes, Errors and System.
- Expert adds Settings to the navigation and shows specialist details.

System components lists the components in use. On a phone, open Menu to reach the same pages; choosing a page or pressing Escape closes it. System also links to components not in use and every documented heat pump model.

Open the status button to see fault reports, the SmartGuard connection, recording and electricity-grid signals. Active blocking and electricity-grid signals have separate buttons. The time on the button for the blocking signal identifies a recorded change or the first observation of an already active signal. The signal describes the controller's report; it does not establish whether the heat pump has physically stopped.

When the current tariff template identifies Stadtwerk Winterthur, the status panel and the help for the blocking command and status also show the operator's published guidance, with links in the status panel. The operator says heat-pump curtailment is no longer necessary and announces the shutdown of its ripple-control service for 1 January 2028. Existing controls may remain in use until then. The indication comes from the selected tariff; it does not verify the physical network connection. The installation's actual blocking signal remains visible and authoritative, including after the announced date. Saving another tariff updates the indication immediately.

Open your user name to choose Language or Display, open All settings or Sign out. The display levels change the amount of detail and the editors shown. Your access rights stay the same. A setting above your level has a button that switches to the required level.

Language and Display are also in Settings; the login page has its own language choice. A saved language takes priority over the first supported browser language, with German as the fallback. Numbers and dates follow that language. Colours follow the browser's light or dark theme. The navigation stays visible while you scroll. On Overview and Energy costs, the period controls stay at the top of the page.

<img src="doc/screenshots/phone.png" alt="Beginner overview on a phone" width="320">

### Overview and history

The overview shows current readings above the charts. Each group uses cards of equal size. **Beginner** shows the outdoor temperature, available hot water temperature, and the measured flow temperature of each active heating or cooling circuit, with the corresponding charts in the second group. The energy card shows electricity use in kilowatt-hours or its cost if a tariff is set, for the selected period. Circuit names come from your controller or from the names you set in **Settings**.

**Standard** and **Expert** also show the following readings and charts.

- The outdoor card shows the lowest and highest temperatures in the selected period. The electricity card shows consumption in kWh until you enter a tariff. Each heat pump shows heating power, electrical power and the heat delivered per kilowatt of electricity.
- Each circuit card starts with its measured flow temperature and shows its operating state. Building circuits also show the room temperature target. Pool circuits show the pool water target and the flow temperature set for pool heating. **Expert** adds the heating correction and mode for building circuits and shows the pool temperature sensor when present.
- Electricity grid shows available grid and blocking signals. Inactive inputs appear under **Not in operation** on the **System** page.

A fault banner appears while a fault is reported. Card values refresh at the recording interval.

The charts show temperatures, electrical and heating power, COP, compressor running hours and starts per day, flow temperature against outdoor temperature, and operating states. COP is approximate because the device reports power in whole kilowatts.

Where a plot has a legend, it identifies the selected measurements and shows their latest readings. Touch a line chart or point to it to open a popup with the values at that time. With the keyboard, focus the plot and use the arrow keys, Home or End. At a time when one sensor supplied no value, its entry reads *No reading*. The other sensors keep their own readings.

Open the menu at the top right of a chart to switch series on or off. **Table** opens the timestamps and readings in a dialog. On the state timeline it gives the start and end of each state. The download button exports the displayed rows as CSV.

Click a datapoint name in a reading card, chart legend or installation table to edit it. The name follows that datapoint in your profile. Clear the text to restore the default. Automatic card titles use the datapoint name when it is part of their title. Click a card title to set a separate title for that card.

On a reading or pie card with numeric sources in one unit, **Summe berechnen** adds a total. Under **Grosser Wert**, choose **1. Wert** or **Summe**. Select **Titel** to show its label below it. A pie card places the large value above its legend.

Device tables show installed sensors. Open the coloured dot beside a reading to see its error. Use **System → Nicht in Betrieb** to inspect absent sensors.

Charts omit series with no readings in the selected period. In Expert, a grey switch lets you select them in the editor. A recorded zero appears as a value at every level.

- Dashed lines show reference values that stayed constant over the selected period. The menu lists limits outside the current scale. Choose **Show all limits** to include them.
- Each circuit chart includes its measured flow temperature. To compare its curve with the heating or cooling room target, switch on the corresponding series in the menu.
- Two hot water sensors can share a line when at least 95% of their paired readings differ by no more than the configured threshold. The default is 0.5 kelvin, a temperature difference of 0.5°C. The legend and table retain both sensors. **Show separately** draws both curves.

#### Arrange your overview

1. Select **+** to add a tile. Pick a template or build a **Custom tile**. To change an existing tile, open its menu and select **Edit**.
2. Choose **Current readings** for the latest values, **History** for a chart or **Pie chart** for shares of the selected amounts. **First value large** puts the first selected source above the reading rows or pie legend. **Minimum and maximum** is enabled by default for eligible measurements. The overview’s period selector sets the time span for the charts and these values.
3. Open a component to pick individual readings, or tick its checkbox to select them all. The editor shows the latest value in both lists. You can search by reading, component, unit or datapoint number. Drag the selected readings into the order you want. Switching the display keeps your selection and its order.
4. Select the tile’s title to rename it. Drag the handle at its top right to move the tile, or focus the handle and use the arrow keys. On wide screens a chart spans two reading tiles. On a phone all tiles fit one column.

Add **Energy consumption** from **Readings and templates** to see how much electricity each consumer uses. For periods with a dual rate, choose **Peak rate** and **Off-peak rate** in the consumption and cost editors. The same number of kilowatt-hours can represent different shares of the costs.

The tile menu also opens the **Table** of current values or timestamped readings. Choose **Remove** to take a tile off the overview. To restore the starting arrangement for your display level, select **+**, then **Restore default**, and confirm.

These changes save as you make them. With a database, your arrangement follows your sign-in to other devices. Without one, it stays in this browser.

| Read the curve legend | Show or hide a curve | Edit a tile |
| --- | --- | --- |
| ![The time cursor and popup readings](doc/screenshots/chart-legend.png) | ![Chart menu with a switch beside each data series](doc/screenshots/chart-settings.png) | ![Tile editor with the display options and the latest heating circuit readings](doc/screenshots/overview-customize.png) |

| Temperatures | Heating curve |
| --- | --- |
| ![Temperatures](doc/screenshots/temperatures.png) | ![Heating curve](doc/screenshots/heating-curve.png) |
| Compressor | Dark theme |
| ![Compressor](doc/screenshots/compressor.png) | ![Dark theme](doc/screenshots/overview-dark.png) |

Each dot on the heating curve pairs the outdoor temperature on the horizontal axis with the heating circuit’s flow temperature on the vertical axis. Point to a dot to read both values in a popup. With the keyboard, focus the plot and use the arrow keys to step through the readings. Home selects the first reading and End selects the latest.

With recording enabled, choose 24 hours, 7 days, 30 days or 1 year. The overview indicates when it uses 15-minute averages. Without recording, the charts show readings collected since you opened the page.

A change in the recording interval keeps the earlier readings visible. A break in the line marks a period without a valid reading. An isolated reading appears as a dot. New 15-minute averages preserve interruptions within each quarter hour. Older averages can show a missing quarter hour, but carry no detail about shorter interruptions.

### Controller and system components

Open a component to see whether it is in use. **Readings** shows measurements such as the flow temperature. **States** shows conditions such as a heating request. **Settings** lists the values you can change. To read the controller or component again, select the refresh icon beside the connection status in the header.

![System component](doc/screenshots/unit.png)

The documented range describes the manufacturer's catalogue. The actual installation can omit a sensor or refuse a datapoint. A missing reading, an unavailable datapoint and a failed connection have different messages. A previous successful reading can remain visible with its age and actual read time when a later read fails; its age updates while the page stays open.

#### Building and swimming pool circuits

The parts menu, dashboard and energy report use the names your SmartGuard supplies. For example, a pump named **Panasonic** appears under that name. Its page also identifies the unit (**Heat pump 1**) and model (**Panasonic Aquarea**). If the name is empty, the interface shows the manufacturer’s designation for that address, or the address itself if it is absent from the catalogue. Heating circuits keep their number even when the controller omits it from the name. Addresses `1/1`, `1/2` and `1/3` identify circuits 50, 60 and 70. See pages 9–10 of [SmartGuard – Netzwerk und Datenzugangspunkte](https://dokumente.meiertobler.ch/files/product-assets/90355/lvxlo.pdf).

Click a part’s page title or open **Settings** to rename it throughout your view. Clear the field to restore its default name. To rename a single dashboard card, click the card title. In the dashboard editor you can find readings by personal name, device name, model, circuit number or address. **System** lists the component addresses and the original names of parts you have renamed.

Choose **Building** or **Swimming pool** under the settings for a heating circuit to select its controls. In Beginner and Standard views, building circuits show the room and heating-curve settings. Pool circuits show the pool heating settings. Expert shows every supported circuit parameter. These choices save automatically.

The automatic choice uses the installation label when it identifies the building or pool. Any of circuits 50, 60 and 70 can provide pool heating. If the label is inconclusive, choose the circuit's use and, for a pool, its control mode in **Settings**. These choices determine the controls in the interface and the inputs used to project energy costs. The controller keeps its own configuration.

| Pool datapoint | What it tells you |
| --- | --- |
| 5801 | Target pool water temperature. |
| 5802 | Switching differential (hysteresis). This temperature difference separates the conditions for starting and stopping pool heating. |
| 5803 | Flow temperature for pool heating. This setting concerns the heating water that supplies the heat exchanger. |
| 5804 | Whether the pool temperature sensor is present. |

An external pool controller can enable heating through the contact marked N58M. With the pool sensor B58M fitted, SmartGuard can compare measured pool water temperature with its target. The optional return sensor B51M serves pump-speed control. On the Standard or Expert overview, the **Operating states over time** chart shows the reported operating state of each circuit (5003). SmartGuard does not expose the switching times of N58M. Those require a separate recording of the pool controller’s heating output or the contact itself. If 5804 reads **No**, the flow temperature still describes the heating water. A stored pool target alone cannot establish the pool's water temperature or whether that target controls heating on this installation. [SmartGuard installation manual, section 3.6.7](https://assets.ctfassets.net/55zoubyadgjo/7y8aOEc5QZgti5w3YciPbD/d3afb5e5149db315427d6c2472ca5ccc/SmartGuard_2.0_-_Technische_Dokumentation_und_Installationsanleitung.pdf#page=34) · [SmartGuard datapoints, page 20](https://dokumente.meiertobler.ch/files/product-assets/90355/lvxlo.pdf#page=20)

### Datapoint help

An information button beside a datapoint opens its explanation. The help explains units, model-specific limits and related controls. At Beginner the help shows its first paragraph and More; at Expert it ends with the datapoint number, its page in the manufacturer's document and its data type. Close the text with Close, Escape or a click outside the popover.

A documented writable range does not guarantee that every installed heat pump accepts that value. Read-only points stay read-only. The help links to related settings on the same component where they are available.

### Change a device setting

Select Edit beside a writable value to open its numeric field, option list or yes/no switch. If a higher display level is required, select Switch to ‹level› in the explanation to open the editor. Numeric fields accept a decimal point or comma and either the ordinary minus sign or `−`. Values remain subject to the documented type, range and options.

1. Enter or select the new value, then select Save. An invalid value produces a reason and sends nothing.
2. Check the confirmation, which names the datapoint and its previous and proposed values.
3. Select Confirm to write, or Cancel to leave the device unchanged. Escape also cancels an open confirmation.
4. Read the result. A confirmed write shows what the SmartGuard returned. A different read-back shows the actual device value. If read-back fails, the message says that the device accepted the write but its resulting value could not be read.

![Write confirmation](doc/screenshots/write.png)

Confirmation, validation errors and write results appear in a popover at Save. A rejected write reports its cause. A failed change-log entry is reported separately from the saved device value. When the change log is available, History beside the value opens that datapoint's entries. Its tooltip includes the time and user of the last recorded change, when one exists.

### Temperature adjustment

**Temperature adjustment** shows heating (5203) and cooling (5204) corrections for building circuits, each from −5 to +5K. Plus raises the desired temperature and minus lowers it. Select −0.5K or +0.5K to change the proposed value, then Apply to write it. Pools controlled by SmartGuard appear here with their pool water target (5801) when a sensor is fitted. The service validates and reads back a written setting. The result distinguishes confirmation, a different read-back, a failed read-back and a rejected write. With a database configured, the change log records the setting change and its user.

Room temperature responds slowly. It can take around a day before the effect of an adjustment becomes clear.

### Changes

Changes lists setting changes with their time, component or settings section, datapoint, previous and new values, and user. Entries are labelled Heating system for device settings or Local settings for settings of this interface. Filter by Type, Origin, Section and Datapoint; Newer and Older move between pages. A History link from a writable row opens the log with that datapoint selected.

![Changes](doc/screenshots/changes.png)

Device writes through this interface record the signed-in user, the sign-in method and whether read-back confirmed the request, returned a different value or failed. OpenID Connect entries include the identity provider's user identifier. Changes detected on the controller or through another application appear as `<external>`. Their time is the interval between the last reading of the old value and the first reading of the new value.

The change log requires a database. Periodic detection of device changes also requires working recorder credentials. A server save of changed operating settings, energy settings or the personal view creates one Local settings entry under Settings. Show changes opens its list of previous and new values. Secret values are omitted; the entry records only that they changed. Browser-only preferences, unchanged saves and automatic view bookkeeping create no entry.

### Energy costs

Energy costs shows electricity consumption in kilowatt-hours (kWh), cost in Swiss francs (CHF) and each consumer’s share for the selected period. The summary includes projected consumption where recordings are missing. The charts distinguish recorded and projected amounts and include credits. Open a chart table to see the amounts by interval.

![Energy costs](doc/screenshots/energy.png)

Choose 24 hours, 7 days, 30 days, 1 year or a custom range. The 7-day and 30-day views include the selected end date. The year shows calendar months. The 24-hour view initially ends now. Choose another date to see that calendar day. A custom range includes both dates. The report uses Swiss local time, including summer time.

#### Read the costs per circuit

The table gives one electricity total in kWh and one cost in CHF per circuit. Select a circuit name to see when its operating state changed.

When only one circuit can receive the heat, it receives the whole share. For shared operation SmartGuard uses the best available readings for each interval.

1. **Flow and return temperatures and water flow rate.** Each circuit’s share follows its water flow rate multiplied by the temperature difference between flow and return. SmartGuard allocates the heat pump’s electricity in proportion to the heat delivered.
2. **Both temperatures, without flow rates for every circuit.** SmartGuard assumes equal flow rates and uses the temperature differences alone.
3. **Missing return temperatures.** SmartGuard compares how quickly the circuits’ flow temperatures fell during recent compressor pauses. Recent pauses count more. A faster drop gives that circuit a larger estimated share. The temperature drop also depends on thermal mass and circulation at the sensor.
4. **No usable comparison.** The eligible circuits receive equal shares.

When power was recorded but its use is unclear, SmartGuard allocates the electricity to the installation's consumers using the assigned shares in that interval first, then shares from comparable recorded times and finally the available installation history. Where the readings cannot distinguish the eligible consumers, they receive equal shares. The electricity keeps the tariff of the interval in which it was used.

#### Hot water and immersion heaters

On a heat pump without a documented hot water status, SmartGuard infers hot water production from the rise in tank temperature over ten minutes. If the tank's electric immersion heater also ran during that window, either appliance could have raised the temperature. The total includes the heat pump electricity for those minutes. Panasonic model 1007 reports a numeric operating mode at datapoint 1114 that gives no consumer identification.

SmartGuard estimates the electricity used by each immersion heater from its recorded on-time and rated power. Enter the heater's rating in the energy settings. An immersion heater without an electricity or cost amount stays out of the summary. Fixed tariff fees are accounted for separately.

#### Recorded and projected consumption

SmartGuard calculates recorded electricity in kilowatt-hours (kWh) from the heat pump's reported power in whole kilowatts (kW) and how long it was drawn. A reading holds until the next valid reading if it arrives within the sampling interval plus the maximum allowed time between repeat readings. After a longer interruption, only the original sampling interval counts. A missing value adds no recorded energy.

For gaps and for the rest of the selected period, SmartGuard uses up to 365 days of recordings to project consumption. It applies the tariff for each projected quarter-hour. Fixed fees can still accrue during a gap.

- **Heating circuits.** The calculation uses heating and cooling degree hours, the configured outdoor switching limits and the room setpoints. When a circuit is set to heating or cooling only, its future energy estimate follows that mode. SmartGuard's network API exposes the operating state and mode. Programmed schedules are unavailable through that interface. If an hourly outdoor reading is missing, the model uses the selected MeteoSwiss station’s climate normals. Existing installations default to Aadorf / Tänikon.
- **Hot water.** When there are enough observations at the corresponding times, the projection uses a weekly or daily pattern. Otherwise it uses the consumer's mean recorded power. Immersion heaters and historical pool classifications have no projection. Hours containing an old pool classification are excluded from the model and remain visible in historical reports.
- **Projected periods.** Light blue dashed bars show projected consumption and costs. Open the chart table for amounts by consumer and period.

Under **Cost adjustment**, building circuits use room targets, temperature shifts and outdoor switching limits. Pool circuits use the pool water setpoint as a scenario input. Hot water uses the hot water target and the inlet water temperature you enter. The report updates while you change a value. **Reset** restores the original inputs. **Send** is available for confirmed writable SmartGuard settings. Adjustments for an externally controlled pool stay in the simulation.

#### Enter your tariff

Open **Settings** and go to **Energy costs**. In the tariff period, choose your city and the tariff named on your bill. Check the energy and network prices in rappen per kilowatt-hour, the fixed fees in Swiss francs per month or year, and whether the prices include value added tax. If your tariff is missing, enter the prices from your bill. Settings saves valid changes automatically.

![Winterthur tariff with separate high and low prices for electricity and network use](doc/screenshots/energy-settings.png)

A tariff period applies from its Valid from date until the next one starts. Add a new tariff period for a price change; editing an existing tariff period also changes reports for its dates.

For time before the first tariff period, the calculation assumes that period's prices and marks this assumption on the page. Without any tariff period the energy stays shown and its costs are marked incomplete.

When a new 2026 tariff period is first filled from a template, its proposed date moves to 2026-01-01 if no other tariff period starts between that date and the proposed date. A date entered by hand stays unchanged.

A single-rate tariff has one price at all times. For a dual-rate tariff, enter the high tariff windows by weekday in quarter hours; the low tariff applies outside those windows and all day on the dates you enter as Low tariff days. There is no automatic public holiday calendar. Use your supplier's actual rules. Fixed fees are spread over the days of their month or year: up to now as costs, after now as projected costs. Allocate them by each day's estimated energy shares, by fixed percentages adding up to 100, or leave them in a separate row. A day without energy leaves fixed fees unallocated when allocation follows energy shares.

Choose Zürich, Genève, Basel, Lausanne, Bern, Winterthur, Luzern, St. Gallen, Lugano or Biel/Bienne, then the tariff, captioned like "KlimaBronze, dual-rate tariff". Choose the electricity product and single-rate or dual-rate tariff shown on your bill. Separate consumption for the high tariff and low tariff identifies a dual-rate tariff. Winterthur lists KlimaGold, KlimaSilber and KlimaBronze, the dual-rate tariff first; its single-rate tariff applies only with a meter that cannot distinguish tariff times (Winterthur tariff regulation, Art. 3 para. 2), and it counts holidays as normal tariff days. The 2026 [tariff inventory](crates/catalogue/tariffs-2026.json) records the supplier sources. Check the supplier, meter, annual consumption band and conditions against your own documents: Luzern has both ewl and CKW supply areas, and interruptible tariffs can require a separate meter and an eligible installation. The page displays the relevant supplier area, profile and product conditions. Applying a template fills only the current tariff period's price components, high tariff windows and whether prices include VAT; its name, date, VAT percentage and manually entered fixed fees stay unchanged. Templates add no fixed fees, whether monthly, annual, metering or capacity. Other supplies use manual entry.

For each price component, confirm whether VAT applies. A template keeps a price component's tax treatment unconfirmed when its source does not establish it. For prices excluding VAT, the calculation initially treats that price component as taxable until you confirm its treatment, and the report identifies that assumption. Confirmed exempt price components receive no VAT addition. The tariff period's gross/net setting applies to all entered amounts; for net prices, its VAT percentage also applies to every fixed fee.

Dynamic profiles fill their published fixed price components and identify prices to enter manually. CKW Home dynamic has a changing grid price. AIL Casa & PMI dinamica has changing energy and grid prices for four daily bands, published by 18:00 on the previous day. The interface calculates a single-rate or a dual-rate tariff; it does not automatically reproduce AIL's four changing daily prices. Complete and check the required manual prices against your actual tariff documents. The template's published minima and maxima are limits, not rates to apply.

The settings identify prices the selected template explicitly requires you to enter manually and provide an add-line button for each missing line. These include dynamic energy/grid prices and the municipality-dependent concession levy in CKW Netz E, Netz ES and Home dynamic. A price component already included in another published line, such as SIG system services, is not an additional missing price. The cost report identifies an absent line and links to these settings; the consumer amounts and total are marked incomplete. They include only the entered price components and fixed fees. Adding an assigned price line starts it at zero; check and edit its displayed amount before saving. Zero and negative entered prices are valid. A line being present records an input, not verification against the supplier's tariff. The missing-price warning also applies to the cost chart for the affected tariff dates.

The original imported price component names stay editable. A recognized name has an explanation in the selected language; translated display captions preserve its calculation and selection identity. Your manually changed name and entered prices remain stored as entered when you change language. Select a conditional option only when you meet its stated conditions. The selected template's conditional option keeps a separate association with its price line after you rename that line. Turning the option off removes that line; turning it on adds one line. Renaming an enabled line survives saving and reloading. A manual line with the same name stays separate from the option.

For a tariff period saved before option associations were recorded, a previously renamed option line can remain when you disable the option. Check its saved price components and remove that old line manually where appropriate before enabling the option again.

Set the temperature-rise threshold for estimated hot water preparation (default 3K/h), and the two immersion heater powers. Field help explains each setting. The form validates these values with the other settings and identifies invalid fields. Changed energy settings are included in the save's single Local settings entry in Changes. Users allowed to change operating settings may also change these settings; other signed-in users can read them. A database is required, and `SETTINGS_DIALOG=false` does not hide the energy settings.

#### Keep historical estimates

The recorder stores calculated quarter-hour energy without a retention limit. Those stored values remain after raw readings expire. Changing the temperature-rise threshold starts recalculation from the remaining raw data. A bucket keeps its stored values if the new data covers less time than its stored rows; buckets before the remaining raw history also stay unchanged. Coverage alone does not establish that every input for the new assignment is still available. Changing heater power or tariff prices changes the corresponding reports without recalculating the stored energy. Quarter hours stored by an earlier calculation are recalculated once at the next start where the raw recordings still cover them. Earlier assignments without sufficient raw recordings remain historical estimates. The page shows a notice while reassignment runs.

### Errors

Errors lists datapoints whose latest read failed, with the component, datapoint name and ID, cause and time. Its entries come from failed reads observed by the running service. Open the page again to load the current list. A later successful read of a datapoint removes its entry; restarting the service clears the list. Component-configuration failures appear on their corresponding pages.

If the SmartGuard reports that this installation does not provide a datapoint (status 416), that row is hidden on the component page and its cause appears in Errors. That response alone does not identify why the datapoint is unavailable.

### System

At the top of **System**, select the data you want to [export](#export-data). Further down you can see the controller's identity, hardware and software versions, and detected heat pump model. The recording section gives the sampling interval and the times of the latest measurement, settings check and aggregation. If a recording round fails, its cause appears here.

The component tables separate In use and Not in use. Their links open the component pages in both cases. Reload configuration refreshes the detected installation. Under All heat pump models, expand a model to reach its nine documented instances. These pages query the actual SmartGuard; a model listed in the document need not exist in the installation.

The Datapoints section states the catalogue counts and documented writability.

### Export data

Open **System → Export data**. Tick the areas you need and select **Download**. For a snapshot of the installation, select **Current readings**. Add **User configuration** to include your settings in the same file. **Time series**, **Log** and the optional CSV files require a history database.

System shows the export phase and the number of completed readings or rows. Download stays disabled during preparation and transfer. You can leave the page and return to it in the same browser session. If your browser blocks the automatic download or the transfer stops, choose **Download file** to retrieve the prepared file. It stays available for an hour after preparation or the last transfer. Starting another export replaces it.

![System showing the progress of a data export](doc/screenshots/export.png)

[Export controls on a phone](doc/screenshots/system-phone.png)

The default download is one JSON file. Select **Time series** and **Include CSV files** to receive a ZIP archive with the same JSON file and five spreadsheet files, one per time-series table. The JSON header gives the export time, units and included tables. Each table lists its row count and time range.

| Choice | Content |
| --- | --- |
| Current readings | Fresh reads of every readable catalogue point of the controller and discovered enabled parts. Includes raw JSON and response text with credentials redacted, interpreted values, per-request times and individual errors. The device identity and firmware/hardware/parameter version documents appear under `current.device`, each with its own times and error state. Labels, enablement and configuration failures are included in discovery. The separate `recorder_snapshot` keeps the earlier recorder round, age and stale flags. |
| Time series | All retained rows from `history_raw`, `history_aggregate`, `energy_quarter`, `energy_pause`, `energy_model_topology`, `recorder_timing` and `history_meta`, with a dictionary of series and consumers. New 15-minute averages include details of any interruptions. |
| Log | Retained change events in `change_log`, including user, origin, sign-in method and previous, new and requested values; device-setting observation intervals in the separate `settings_history` table |
| User configuration | Saved operating settings, effective values and their sources, all energy settings and tariff periods, and your own saved display level and overview layout. Includes the browser's current language and, when stored locally, its display level and overview layout. Supplied browser settings appear under `browser_preferences`; when none are supplied, this field reports `source: "not_provided"`. |

A `null` unit means that no unit is specified. For known datapoints this can mean a switch or option with no physical unit; for unknown catalogue series the unit is unavailable. Reading availability is recorded separately. A missing raw reading has a `null` value; its cause is not stored, so the export cannot distinguish a missing sensor from a failed read. Each `energy_quarter` row names its `amount_unit`: kWh for heat-pump consumers or hours switched on for electric heating elements. Times are UTC, with ISO 8601 text alongside seconds since 1970. CSV files use UTF-8 with a byte order mark, semicolon separators and decimal points; their rows and columns match the corresponding JSON tables. Exportable columns are explicitly listed. Recorder credentials, including their username, encrypted password and key, tokens and secret files are excluded. Archive entries are stored without compression.

The service collects current readings once per export, before opening a database transaction. Reads share the configured device pacing with the recorder and can take a minute or longer on a large installation. They are sequential observations, with capture start/end and each request’s own times. A local missing or refused point remains in the file; a connection, certificate or timeout failure stops further requests and marks the remaining points `not_attempted`. A global discovery failure marks the current section as failed, with no fresh observations; the selected stored areas still download. An individual unit-configuration error remains in discovery. A refused device login invalidates the session and refuses the download. Schema version 3 separates these fresh observations from `recorder_snapshot`; schema version 2 exposed only that earlier recorder round. Raw JSON is retained with credential fields redacted; non-JSON response text and unstructured error bodies are omitted.

Any signed-in user can export. The log identifies who changed each setting. For another user's overview, it records the change and keeps their personal arrangement private. The configuration section contains only your own saved view. A preparation failure appears on System with its cause. The browser receives the file only after the service finishes writing it.

### Operating settings

Settings starts with Language and Display. At Standard and Expert level, **Overview** also lets you add a tile or restore the default arrangement for your level.

At Beginner, choose Standard or Expert in **Display** to reach the operating and energy settings. At every level, open the account menu and select **All settings** for the full settings page or **Sign out** to end your session.

Open **All settings** in the account menu to change recording and settings-check intervals, retention, maximum chart points, the temperature difference allowed when combining hot water sensor curves, SmartGuard request timing or session timeouts. Each field shows the effective value and whether it comes from the dialog, an environment variable or the default. Its information button explains the purpose, format, range, default and when a change takes effect.

![Operating settings](doc/screenshots/settings.png)

The interface saves your language, display level, names for parts, circuit use and dashboard layout automatically. With a database, your saved view follows your sign-in. Without a database, it stays in this browser.

When upgrading a system without a database from 1.0.10 or earlier, each user starts with a fresh dashboard. Those versions kept one dashboard for the whole browser and recorded no owner. From 1.0.11, each sign-in has its own dashboard for each controller.

Operating settings and tariff entries save together after a pause in editing or when you leave the form. A validation error appears beside the affected field and your entries remain available for correction. **Use environment variable** clears an override. **Use default** does the same when the variable is unset. An empty retention period or session timeout means no limit. The next database maintenance applies changes to retention. The recorder credentials have their own removal action. See the [operator reference](#operating-settings-reference).

The [energy costs settings](#enter-your-tariff) are at the end of the page. The operator can disable the operating settings dialog. It also needs the history database and recording credentials. With OpenID Connect, a configured admin group limits who can change values; other signed-in users can view them.

### Read failures

An orange **Heating system offline** indicator means the server can still answer. It shows its last readings from SmartGuard with the time it received them. A red **Server offline** indicator means the open browser tab is using its own saved readings. A measurement that has never been read has no value to display. Heating controls are disabled during either outage.

![Last readings available while the server is offline](doc/screenshots/offline.png)

If just one datapoint fails while SmartGuard is responding, its row shows the cause and the last reading when available. Open the technical details when reporting the problem.

The browser retries a GET once when it loses the connection before receiving an answer. It does not automatically repeat a write. Separately, the backend retries a device connection once after 500ms if the connection could not be established, including a DNS lookup failure. This also applies before a write, since no request reached the device. It does not repeat a write after an established connection drops. Recheck the reported result before submitting a setting again. If the SmartGuard no longer accepts the session's login, the interface returns to sign-in and states that reason.

## Administration

### Installation

Install Docker Engine with Compose and Node.js with npm. Run the commands below from this repository.

### Try the simulator

With `SMARTGUARD_URL` unset or empty, this command starts the local simulator and the interface.

```sh
npm start
```

Open [localhost:8467](http://localhost:8467). Enter `demo` for both the username and password. You can adjust the simulated heating, watch its readings and export them. The simulator has its own database and recording key. To stop it, run `npm stop`.

### SmartGuard login

For your own heating system, the container must be able to reach the SmartGuard by its full DNS name or IP address. A short name such as `meier-tobler` resolves only if Docker supplies the host's DNS search domain. The controller accepts its existing API username and password. To create a login, use the controller's local setup page.

#### Credentials

| Access | Credentials |
| --- | --- |
| Controller setup Wi-Fi | The network key printed on the controller's QR label |
| SmartGuard API and meiertobler-ui | A username and password saved on the controller; the password needs at least 12 characters, including uppercase and lowercase letters, digits and special characters |

#### Setup connection

The **SmartGuard Wi-Fi** help on the sign-in page includes the controller setup address and Meier Tobler’s video guide. A short press of the upper Wi-Fi button enables the controller's setup network; use a thin pin to reach the button. Connect a phone or laptop to `SmartGuard_<GDI>` using the key from the QR label. `<GDI>` is the SmartGuard ID shown on that label.

#### API activation

While connected to that Wi-Fi, open `http://192.168.8.1` in a browser. Enter the chosen API username and password in the credentials area at the bottom of the page, then save with the floppy-disk icon. The saved login enables API access and can be used to sign in to meiertobler-ui.

The manufacturer's [SmartGuard – Netzwerk und Datenzugangspunkte](https://dokumente.meiertobler.ch/files/product-assets/90355/lvxlo.pdf), pages 6–7, specifies the controller's access requirements. The [datapoint catalogue](crates/catalogue/README.md) documents the source of the API data.

### Connect your SmartGuard

Set the device address and certificate fingerprint, then start the service:

```sh
SMARTGUARD_URL='https://<SmartGuard-full-name-or-IP>' SMARTGUARD_CERT_SHA256='<fingerprint>' npm start
```

The sample starts the interface and MariaDB. Open `http://localhost:8467`; the startup log names the published address. `PUBLIC_URL` sets the browser-facing origin, and `PORT` and `BIND_ADDRESS` set the host mapping, defaulting to 8467 and 127.0.0.1. The service listens on 8080 inside the container.

Sign in once with the SmartGuard account to enable recording. The service stores the username and encrypted password in the database and keeps the encryption key separately in its data volume. Recording then continues after signing out and after a restart. The sample preserves both volumes.

With an `http://` address on the standard port, the service first checks for a SmartGuard over HTTPS without a proxy or sign-in credentials. If that port refuses the connection, the service can use the configured HTTP address. If `SMARTGUARD_CERT_SHA256` is set, it uses HTTPS and checks the certificate. An `http://` address with a nonstandard port uses HTTP.

### Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `BIND_ADDRESS` | `127.0.0.1` | Host address used by the sample Compose port mapping |
| `PORT` | `8467` | Host port mapped to the application's container port 8080 in the sample stack |
| `SMARTGUARD_URL` | Local simulator with `npm start`, `https://meier-tobler` for the standalone server | Set the full `https://` or `http://` address to use your own SmartGuard |
| `SMARTGUARD_CERT_SHA256` | none, optional | SHA-256 fingerprint of the SmartGuard certificate, 64 hex digits, colons allowed; set, only the certificate with this fingerprint is accepted, not set, every certificate is trusted; no effect over `http://` |
| `SMARTGUARD_TIMEOUT` | `10s` | Timeout of every request to the SmartGuard |
| `SMARTGUARD_MIN_GAP` | `250ms` | Minimum gap between two requests; the service sends one request at a time |
| `SESSION_IDLE_TIMEOUT` | empty, without limit | A session ends after this time without a request, when a limit is set |
| `SESSION_MAX_AGE` | empty, without limit | A session ends this long after its login, when a limit is set |
| `LOGIN_RATE_LIMIT` | `10` | Login attempts allowed per client address within `LOGIN_RATE_WINDOW` |
| `LOGIN_RATE_WINDOW` | `15m` | Window of the login rate limit |
| `CLIENT_ADDRESS_HEADER` | none | Header that carries the client address behind a reverse proxy, for example `X-Forwarded-For`; without it the peer address counts |
| `TRUSTED_PROXIES` | `1` | Number of reverse proxies that append to `CLIENT_ADDRESS_HEADER`; the service counts the entry this many places from the right, the first one a client cannot forge |
| `HISTORY_MAX_POINTS` | `1000` | Maximum points per series sent for one chart; groups are averaged with their minimum and maximum kept; this limit leaves stored measurements unchanged |
| `CHART_TOGETHER_THRESHOLD` | `0.5` | Kelvin; a chart draws two hot water sensors as one line while they differ by at most this much on 95% of their paired readings |
| `SMARTGUARD_USERNAME_FILE` | none | Secret file with the username the recorder logs in with |
| `SMARTGUARD_PASSWORD_FILE` | none | Secret file with the password the recorder logs in with |
| `MYSQL_HOST` | none; the sample uses `meiertobler-ui-db` | MariaDB or MySQL hostname, optionally followed by `:port`; enables the `MYSQL_*` settings |
| `MYSQL_DATABASE` | `meiertobler` | MariaDB or MySQL database name |
| `MYSQL_USER` | `meiertobler` | MariaDB or MySQL database account |
| `MYSQL_PASSWORD` | none | Password for that database account; set this or `MYSQL_PASSWORD_FILE` |
| `MYSQL_PASSWORD_FILE` | none | Secret file containing that database account's password |
| `POSTGRES_HOST` | none | PostgreSQL hostname, optionally followed by `:port`; enables the `POSTGRES_*` settings |
| `POSTGRES_DB` | `meiertobler` | PostgreSQL database name |
| `POSTGRES_USER` | `meiertobler` | PostgreSQL database account |
| `POSTGRES_PASSWORD` | none | Password for that database account; set this or `POSTGRES_PASSWORD_FILE` |
| `POSTGRES_PASSWORD_FILE` | none | Secret file containing that database account's password |
| `DATA_DIR` | `/data` | Writable directory for preparing exports and storing the recorder's encryption key, `recorder.key`. The image declares `/data` as a volume. Mount a named volume there to keep the key when replacing the container. |
| `BASE_PATH` | `/` | Path prefix the service answers below, for example `/meiertobler/`; a reverse proxy passes it on without stripping it |
| `SESSION_COOKIE_SECURE` | `true` | Whether the session cookie carries `Secure`; `false` only where the interface is served over plain HTTP |
| `PUBLIC_URL` | none | Origin the browser uses, for example `https://swarm-01`, without a path; required with OpenID Connect; `npm start` sets it to the published address, which the start log names |
| `OIDC_ISSUER_URL` | none | Issuer of OpenID Connect, for example `http://swarm-01/auth/application/o/meiertobler/`; when set, users sign in there and the SmartGuard login form is gone |
| `OIDC_CLIENT_ID` | none | Client ID at the identity provider |
| `OIDC_CLIENT_SECRET_FILE` | none | Secret file with the client secret |
| `OIDC_SCOPES` | `openid profile email` | Scopes the service asks for |
| `OIDC_REQUIRED_GROUP` | none | Group the `groups` claim must contain, as a second check beside the policy of the identity provider |
| `OIDC_JWKS_FILE` | none | File with the signing keys of the provider (its JWKS document); when set, ID tokens are checked against these keys instead of the keys read from `jwks_uri` |
| `OIDC_ADMIN_GROUP` | none | Group whose members may change the settings dialog; without it every signed-in user may |
| `RECORDER_INTERVAL` | `60s` | Interval of device reads; also the refresh of the overview |
| `RECORDER_KEEPALIVE` | `15m` | Controls repeat storage of unchanged readings; reads still follow `RECORDER_INTERVAL` |
| `SETTINGS_INTERVAL` | `15m` | Interval in which the recorder reads every writable datapoint for the change log |
| `RECORDER_RAW_RETENTION` | empty, without limit | How long every sample is kept |
| `RECORDER_AGGREGATE_RETENTION` | empty, without limit | How long the 15-minute minimum, average and maximum are kept |
| `CHANGES_RETENTION` | empty, without limit | How long the settings history and the change log are kept |
| `EXPORT_MAX_BODY_BYTES` | `16777216` (16MB) | Maximum export request body in bytes. Locally stored overview settings travel in this body; larger requests are rejected with the configured limit |
| `SETTINGS_DIALOG` | `true` | Whether the settings dialog is on; `false` hides it, refuses changes and ignores its stored values, so only the variables apply |
| `METRICS_PORT` | empty, no metrics | Port inside the container on which the service answers `GET /metrics` for Prometheus; the port reserved for it is `8619`; 1 to 65535 other than 8080; see [Monitoring](#monitoring) |
| `METRICS_TOKEN_FILE` | `/run/secrets/meiertobler_ui_metrics_token` | Secret file with the bearer token `/metrics` requires; read only with `METRICS_PORT` set, and then a missing, empty or unreadable file, or a token with a space or a character outside printable ASCII, prevents startup |
| `RUST_LOG` | `info` | Log level |

Durations are written `250ms`, `10s`, `30m`, `12h`, `30d` or `10y`. The service listens on port 8080 in its container, and with `METRICS_PORT` set also on that port for `/metrics`. In production use `https://` with `SMARTGUARD_CERT_SHA256` set, so the certificate is checked against it; `http://`, and `https://` without the fingerprint, are meant for testing. [Device certificate](#device-certificate) explains how to read the fingerprint.

Configure one database through `MYSQL_HOST` and its settings or `POSTGRES_HOST` and its settings. The host settings require either the corresponding password variable or its secret file. Setting both database hosts or both password forms prevents startup. The sample uses the `MYSQL_*` settings for its MariaDB.

For an existing deployment, replace `DATABASE_URL`, `DATABASE_URL_FILE` and `DATABASE_PASSWORD_FILE` with the named settings above. These three old variables now prevent startup with a message naming the replacement settings; they are not ignored. For example, a PostgreSQL address becomes `POSTGRES_HOST`, `POSTGRES_DB`, `POSTGRES_USER` and `POSTGRES_PASSWORD_FILE`.

For SmartGuard credentials, use the first successful interface sign-in or configure both `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE` as Docker secrets. Configured files take precedence over stored recorder credentials. The old direct variables `SMARTGUARD_USERNAME` and `SMARTGUARD_PASSWORD` now prevent startup and name these two supported alternatives.

### Operating settings reference

Under **All settings** in the account menu, you can change these settings at runtime: `RECORDER_INTERVAL`, `RECORDER_KEEPALIVE`, `SETTINGS_INTERVAL`, `RECORDER_RAW_RETENTION`, `RECORDER_AGGREGATE_RETENTION`, `CHANGES_RETENTION`, `HISTORY_MAX_POINTS`, `CHART_TOGETHER_THRESHOLD`, `SMARTGUARD_MIN_GAP`, `SMARTGUARD_TIMEOUT`, `SESSION_IDLE_TIMEOUT` and `SESSION_MAX_AGE`.

Saved overrides take precedence over environment variables, which take precedence over defaults. Each field shows its effective value and source. The automatic save validates all requested server changes together and applies them after the database transaction succeeds. An invalid value leaves all requested changes unsaved. Use environment variable and Use default mark the override for removal on the next automatic save. `POST /api/settings` handles the combined save; the individual operating, energy and view endpoints use the same validation and persistence path.

The history database stores operating overrides even when recorder credentials are not yet available. `SETTINGS_DIALOG=false` disables operating-setting changes and ignores saved operating overrides. Personal preferences and energy settings remain available. Addresses, secrets, certificate trust, OpenID Connect, `BASE_PATH`, `SESSION_COOKIE_SECURE`, `TRUSTED_PROXIES` and the login rate limit remain environment settings.

Every user signed in with the SmartGuard login may change operating settings. With OpenID Connect, `OIDC_ADMIN_GROUP` limits changes to its members; without that group setting, every signed-in user may change them. The change history records each change with its user.

The same validation applies to dialog values and environment variables:

| Setting | Accepted values |
| --- | --- |
| `RECORDER_INTERVAL`, `SETTINGS_INTERVAL` | 1s to 1d |
| `RECORDER_KEEPALIVE` | 1m to 1d |
| `RECORDER_RAW_RETENTION`, `RECORDER_AGGREGATE_RETENTION`, `CHANGES_RETENTION` | empty for unlimited retention, or 1d to 1000y |
| `SMARTGUARD_TIMEOUT` | 1s to 5m |
| `SMARTGUARD_MIN_GAP` | 0s to 60s |
| `SESSION_IDLE_TIMEOUT`, `SESSION_MAX_AGE` | empty for no limit, or 1m to 1000y; an environment variable may be as short as 1s, so the tests produce an expired session in seconds, and the settings dialog keeps 1m; when both are set, maximum age must be at least the idle timeout |
| `HISTORY_MAX_POINTS` | an integer from 10 to 100000 |
| `CHART_TOGETHER_THRESHOLD` | a decimal from 0 to 5, with a point or a comma |

An invalid environment value prevents startup and names its reason. At startup, invalid saved overrides are ignored with a server-log warning, while valid overrides continue to apply. Changing the request gap also wakes a request waiting for the previous gap and applies the new value. New session limits apply to existing sessions from their next request. An empty session-limit environment variable uses the unlimited default, unless a saved dialog value takes precedence.

### Recording and change detection

The recorder reads every documented readable datapoint of the controller and active parts, including settings, using `RECORDER_INTERVAL` (default 60s). Catalogue changes automatically update this selection. The request gap, device response times and concurrent reads determine the time a round takes; the interval does not guarantee its duration. It stores the first value, changed values, missing-value transitions and repeat values when required by `RECORDER_KEEPALIVE` (default 15m). The repeat decision runs on actual recording rounds and accounts for their spacing; it can store a value early. A long recording interval can also leave more than the keepalive duration between saved values. Changing the interval or keepalive starts a new timing record and stores all series on the next successful recording round. Restart compares new readings with the latest saved values. Newly included datapoints acquire history from their first read; existing recorded data remains available.

For Panasonic Aquarea (model 1007), recording includes datapoint 1114 «Heizen/Kühlen/Warmwasser (Betriebsmodus)». Its original numeric value is preserved. The manufacturer's catalogue gives no code list, so the value is not assigned a heating mode or used to divide energy consumption.

Charts reconstruct unchanged values using the timing recorded with them. This reconstruction adds no device measurements. The history uses time-weighted 15-minute averages and retains minimum and maximum values. Each series uses the recorder interval and keepalive saved for its recording time. A recorded value holds until the next one if that arrives within their sum. While no following value has arrived, it can provisionally hold within that same allowance. If the allowance is exceeded, only the original recording interval counts and the rest is a gap. A missing value contributes no energy.

Database maintenance becomes due hourly and starts at the next recording round; a long recording interval can delay it. Maintenance computes closed aggregate buckets and applies configured retention. Before deleting raw readings it stores the energy that can be finalized and retains the samples still needed for open buckets and assignment. A calculation failure or occupied calculation lock leaves raw readings in place for a later maintenance. Stored energy estimates have no retention limit. Changing retention takes effect at a later maintenance, rather than at a guaranteed wall-clock deadline.

Changes lists setting changes newest first, with their time, component, datapoint, previous and new values, and user. Device writes record the SmartGuard username or the OpenID Connect name, chosen from `preferred_username`, then `email`, then `sub`, together with the sign-in method. OpenID Connect entries also include the subject identifier. A successful read-back records the reported value, including any difference from the request. A failed read-back records the requested value and the failure status.

Immediately before writing, the service reads the current device value. A change made elsewhere since the last settings check enters the log first, so the new entry identifies the value the write actually replaces. When a settings check is due, the recorder checks every writable datapoint of the controller and each component in use after a recording round. `SETTINGS_INTERVAL` sets this check interval; a long recorder interval can delay the next check. A difference from its previous sample creates an external entry, with the interval between the last old reading and the first new one. This log needs the history database and recording credentials.

Recording needs a configured history database and SmartGuard credentials. Without configured credentials, the first successful SmartGuard sign-in supplies the recorder. The database stores the username and an encrypted password; `DATA_DIR/recorder.key` holds the separate encryption key. Later sign-ins leave usable recording credentials unchanged. If the SmartGuard rejects the stored credentials, recording pauses until a successful sign-in replaces them. Logging out, expiry of an interface session and a refused interface sign-in leave usable recorder credentials and recording unchanged.

**All settings** in the account menu shows which credentials the recorder uses. Delete stored credentials removes the saved login. The current recording round may finish; afterwards, the recorder waits for the next successful SmartGuard sign-in. Users allowed to change operating settings may use this action. Adoption, replacement and removal enter the change history with the old and new usernames; storing credentials also records that the password changed, without its value. Operator-configured credentials take precedence and are preserved by this action.

On first use, the data directory must allow the service to create its key file. Later starts must be able to read that same key. Without a usable key, the server logs the reason and cannot adopt or load stored credentials. The history database can still open.

A successful interface sign-in can still open the overview when its recording credentials cannot be saved. System and the settings page then explain the storage problem: a missing data directory, a key file that could not be created or written, an invalid or unreadable key file, or a failed database save. Fixing the key storage requires a service restart; a later successful SmartGuard sign-in can then supply recording credentials. System also shows the time of the last completed recording round.

Without a configured database, graphs contain only readings collected since the page opened. An earlier measurement on an installation with two circuits, buffers and one heat pump counted 37 datapoints and roughly 10s per round with the default 250ms request gap. The actual number of reads depends on the parts and series being recorded. Browser requests share the same queue. The default recording interval is 60s.

### Stop, backup and logs

The sample stores its database in the named `db-data` volume at `/var/lib/mysql` and the recording encryption key in the `data` volume at `/data`. `npm stop`, restarting and rebuilding preserve both volumes. `docker compose down -v` deletes both. Back up the database and `DATA_DIR/recorder.key` before removing them. Keep the key backup protected and separate from the database backup. Restoring both lets the service reuse the stored recorder login; without the matching key, sign in again to store new credentials.

For the sample's fixed development database credentials:

```sh
docker compose exec meiertobler-ui-db mariadb-dump -umeiertobler -pmeiertobler meiertobler > meiertobler-backup.sql
```

Production uses its configured database account and secrets. The service creates its tables at startup. Run one service instance per history database; its settings lock applies within that process.

```sh
docker compose ps
docker compose logs meiertobler-ui meiertobler-ui-db
npm stop
```

The startup log reports the public address, recording status and certificate policy. System shows the latest recorder outcome and times. `RUST_LOG` selects the log level.

### OpenID Connect

Set `OIDC_ISSUER_URL`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET_FILE` and `PUBLIC_URL` to enable sign-in through the identity provider with the authorization code flow and PKCE. The service checks state, nonce, issuer, audience and the ID token's signature against the provider's keys. This replaces the SmartGuard login form. The service then requires its own SmartGuard username and password through `SMARTGUARD_USERNAME_FILE` and `SMARTGUARD_PASSWORD_FILE`. The identity-provider sign-in does not supply SmartGuard credentials.

Register `PUBLIC_URL` + `BASE_PATH` + `auth/callback` as the redirect URI, for example `http://swarm-01/meiertobler/auth/callback`. A plain-HTTP issuer is accepted; its [security implications](#security-trade-offs) require a trusted network.

In Authentik, create an OAuth2/OpenID provider with a confidential client, a signing key, and the scopes `openid`, `profile` with the `groups` claim, and `email`. Create an application for that provider and bind the permitted group, for example "Home", to the application. `OIDC_REQUIRED_GROUP` repeats that check in the service. Sign-out ends the application session and starts sign-in again. An active Authentik session opens the dashboard. Otherwise Authentik prompts for sign-in.

### Monitoring

With `METRICS_PORT` set, a Prometheus server reads the state of the heating from `GET /metrics` on that port. Its alert rules decide when the heating is not right, its Alertmanager sends the messages, for example to Telegram, and Grafana shows the values. The service sends no alarm itself; a threshold such as a deviation of more than 2°C is part of the alert rules of the monitoring deployment.

- The second listener serves `/metrics` at the root of `METRICS_PORT`, outside `BASE_PATH`, and answers 404 for every other path. Port 8080 has no metrics route, so a reverse proxy that publishes the interface does not publish the metrics.
- Every request needs `Authorization: Bearer <token>` with the token of `METRICS_TOKEN_FILE`. Without it, or with another token, the answer is 401. The service compares the token in constant time and writes it to no log.
- A scrape sends no request to the SmartGuard. The values come from the last recorder round and change at `RECORDER_INTERVAL`, so a scrape interval equal to it is enough. The recorder runs only with a database and a recorder login; without them `/metrics` holds the service values only, with `meiertobler_recorder_login_usable 0`.
- Monitoring uses the complete existing recorder round, including the controller fault inputs 1004 to 1006 and the heat pump datapoints 1024, 1026, 1028 and 1137 where the model has them. Enabling it adds no device reads. The missing-sensor flags cover the established monitoring inputs; additional catalogue points remain available in the full recording and export.

The service with the metrics and the token as a Docker secret at the default path of `METRICS_TOKEN_FILE`:

```yaml
services:
  meiertobler-ui:
    environment:
      METRICS_PORT: "8619"
    secrets: [meiertobler_ui_metrics_token]
secrets:
  meiertobler_ui_metrics_token:
    file: secrets/meiertobler_ui_metrics_token
```

The scrape job of Prometheus, with the same token in its own secret file:

```yaml
scrape_configs:
  - job_name: meiertobler-ui
    scrape_interval: 60s
    authorization:
      type: Bearer
      credentials_file: /run/secrets/meiertobler_ui_metrics_token
    static_configs:
      - targets: ["meiertobler-ui:8619"]
```

The names carry the prefix `meiertobler_` and their unit. `circuit` is `50`, `60` or `70` for the circuits 1/1 to 1/3, `hot_water`, `heating_buffer`, `cooling_buffer` or `heat_pump_<n>`; `heat_pump` is the instance number of a heat pump. A value the installation does not offer, whose last read failed or whose sensor reads −273.15 has no sample, so Prometheus sees it as absent and never as an old value.

| Metric | Value |
| --- | --- |
| `meiertobler_ui_build_info{version}` | 1, with the version of the interface |
| `meiertobler_device_reachable` | 1 when the SmartGuard answered the last round, 0 after no connection, a timeout or a certificate failure |
| `meiertobler_last_successful_poll_timestamp_seconds` | Unix time of the last round whose device reads succeeded |
| `meiertobler_poll_errors_total{reason}` | failed device reads of the sampling rounds and discoveries of the recorder by `unreachable`, `timeout`, `tls`, `unauthorized`, `http` or `invalid_response`; status 416 counts as none, the settings rounds are not counted |
| `meiertobler_recorder_last_write_timestamp_seconds` | Unix time of the last round the database accepted |
| `meiertobler_recorder_interval_seconds` | the recorder interval in effect |
| `meiertobler_recorder_login_usable` | 1 while the recorder has a login it can read with |
| `meiertobler_recorder_errors_total{source}` | failed recorder rounds by `device` or `database` |
| `meiertobler_outdoor_celsius` | outdoor temperature, controller 1115 |
| `meiertobler_flow_celsius{circuit}` | flow of a circuit (1001) or condenser outlet of a heat pump (1009) |
| `meiertobler_return_celsius{circuit}` | return of a circuit (1002) or condenser inlet of a heat pump (1008) |
| `meiertobler_actual_celsius{circuit}` | hot water (3/1 1001 where that part is in use, else 1021 of the heat pump), heating buffer (2/1 1001), cooling buffer (4/1 1001), heat pump condenser outlet (1009) |
| `meiertobler_setpoint_celsius{circuit}` | hot water (1137 on model 1009, else 1131) and heat pump (1026 for heating or 1028 for cooling as its operating mode 1024 says; model 1007 has 1026 only) |
| `meiertobler_room_setpoint_celsius{circuit,mode}` | room temperature setpoint of a circuit for `heating` (5201) and `cooling` (5202) |
| `meiertobler_flow_limit_celsius{circuit,limit}` | flow limits of a circuit: `design` 5222, `min_normal` 5223, `max` 5224, `min_reduced` 5225 |
| `meiertobler_circuit_mode{circuit,mode}` | 5003, one sample each for `standby`, `heating` and `cooling`, 1 for the current state |
| `meiertobler_heat_pump_status{heat_pump,status}` | 1154 on models 1004 and 1008, one sample each for `off`, `heating`, `pool`, `hot_water`, `cooling`, `defrost`, `flow_monitoring`, `delay` and `lock` |
| `meiertobler_defrost_active{heat_pump}` | 1 while 1154 reads 10, models 1004 and 1008 |
| `meiertobler_defrosts_total{heat_pump}` | defrosts seen between two rounds since the start of the service, models 1004 and 1008 |
| `meiertobler_evu_lock` | utility lock 2053 |
| `meiertobler_smart_grid_state{state}` | 2703, one sample each for `none`, `normal`, `push`, `eco` and `forced` |
| `meiertobler_controller_mode{mode}` | 1106, one sample each for `auto`, `manual` and `emergency`; absent where the SmartGuard refuses 1106 |
| `meiertobler_device_error{source,code,text}` | 1 while a fault input of the controller (`source="controller"`, `code` 1004 to 1006, `text` the name of the datapoint) or the alarm 1168 of a heat pump (`source="heat_pump_<n>"`, `code` the alarm number, `text="Alarm"`) is active |
| `meiertobler_heat_pump_alarm_code{heat_pump}` | 1168, 0 for no alarm; model 1003 has none |
| `meiertobler_device_errors_known` | 1 when every fault input and heat pump alarm answered in the last round, 0 otherwise and after a failed round |
| `meiertobler_reading_missing{unit,datapoint}` | for each monitoring input: 1 when it returned −273.15 or `null`, 0 when it returned a value; failed reads have no sample |
| `meiertobler_compressor_starts_total{heat_pump}` | 1038, or 1039 + 1040 × 10000; not on models 1004, 1005 and 1008 |
| `meiertobler_compressor_running_seconds_total{heat_pump}` | compressor hours times 3600, in steps of one hour |
| `meiertobler_electrical_power_watts{heat_pump}` | 1049 times 1000, in steps of 1000W |
| `meiertobler_heating_power_watts{heat_pump}` | 1050 times 1000, in steps of 1000W |

The SmartGuard provides no room temperature, no flow setpoint of a circuit, no compressor on/off state and no energy counter, so `/metrics` offers none of them. `tests/fixtures/metrics-exposition.txt` holds the answer of a round against the fake SmartGuard with heat pump model 1007, `tests/fixtures/metrics-exposition-1004.txt` one with model 1004, for the rule tests of the monitoring deployment. `npm run test:e2e` writes them again as `artifacts/metrics-exposition-1007.txt` and `artifacts/metrics-exposition-1004.txt`.

### Device certificate

The SmartGuard answers HTTPS (TLS 1.3) with a certificate from a private CA (issuer CN=IssuingCADevices), and also plain HTTP. The service checks the certificate against a fingerprint, or not at all:

- With `SMARTGUARD_CERT_SHA256`, the certificate must match this fingerprint. A different certificate fails the request with a certificate-mismatch message. When the device gets a new certificate, set its new fingerprint.
- Without `SMARTGUARD_CERT_SHA256`, the service trusts every certificate. It logs this when started with an `https://` address or when an `http://` address selects HTTPS.
- A plain HTTP connection on an explicit nonstandard port uses no certificate. The log reports when `SMARTGUARD_CERT_SHA256` has no effect on that connection.

`SMARTGUARD_CA_FILE` and `SMARTGUARD_TLS_NAME` of earlier versions have no effect any more; the log names each one that is still set.

Read the fingerprint of the device from inside the home network:

```sh
openssl s_client -connect meier-tobler:443 -tls1_3 </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256
```

### Deployment

```yaml
services:
  meiertobler-ui:
    image: mwaeckerlin/meiertobler-ui
    ports:
      - "127.0.0.1:8467:8080"
    environment:
      SMARTGUARD_URL: https://meier-tobler
      SMARTGUARD_CERT_SHA256: "<fingerprint>"
      SMARTGUARD_USERNAME_FILE: /run/secrets/smartguard_username
      SMARTGUARD_PASSWORD_FILE: /run/secrets/smartguard_password
      POSTGRES_HOST: database
      POSTGRES_DB: history
      POSTGRES_USER: recorder
      POSTGRES_PASSWORD_FILE: /run/secrets/database_password
    secrets: [smartguard_username, smartguard_password, database_password]
    read_only: true
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    restart: unless-stopped
  database:
    image: postgres
    user: postgres:postgres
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
  database_password:
    file: secrets/database_password
volumes:
  database:
```

`secrets/database_password` holds the password shared by the application's `POSTGRES_PASSWORD_FILE` and the database's `POSTGRES_PASSWORD_FILE`. The application uses `POSTGRES_HOST=database`, `POSTGRES_DB=history` and `POSTGRES_USER=recorder` to select that database. The database starts as its image's existing `postgres` user. A reused data directory must already belong to that user. The example mounts `/var/lib/postgresql`, as required by the official image from PostgreSQL 18 onward; earlier images use `/var/lib/postgresql/data`. See the [PostgreSQL image's data, secret and user settings](https://hub.docker.com/_/postgres).

For MariaDB or MySQL, use the `mariadb` or `mysql` image with `MARIADB_USER` or `MYSQL_USER`, its `…_PASSWORD_FILE` and `…_DATABASE` settings, and a volume at `/var/lib/mysql`. Configure the application with `MYSQL_HOST=database`, `MYSQL_DATABASE=history`, `MYSQL_USER=recorder` and `MYSQL_PASSWORD_FILE` pointing to its database password. The service creates its tables at startup; the test stack covers PostgreSQL, MariaDB and MySQL 8.

The session cookie carries the `Secure` flag, so browsers send it only over HTTPS (and to `localhost`): put the service behind a reverse proxy with TLS, such as `mwaeckerlin/reverse-proxy`, and set `CLIENT_ADDRESS_HEADER=X-Forwarded-For` there. Behind a proxy that serves the interface below a path, set `BASE_PATH` to that path and let the proxy keep it.

### Security trade-offs

- **No certificate check without a fingerprint.** Without `SMARTGUARD_CERT_SHA256` the service trusts every certificate, so whoever answers at the SmartGuard address on the network receives each user's SmartGuard login and can return arbitrary values. In production set the fingerprint; [Device certificate](#device-certificate) explains how to read it.
- **Plain HTTP.** Over `http://` the login travels unencrypted on the network, and the SmartGuard serves its datapoints over HTTP even without a login. Use it for tests only.
- **Session and recording credentials.** The backend keeps each session's SmartGuard credentials in memory for device requests; a restart ends the sessions. When a successful sign-in supplies the recorder, its password is also stored encrypted in the history database. The separate key in `DATA_DIR/recorder.key` allows recording to resume after a restart. Access to both the database and this key allows the password to be recovered. The API does not return the stored password to the browser. The browser keeps entered credentials in the login form after a failed attempt and does not save the password in browser storage.
- **Login rate limit.** 10 attempts in 15 minutes per address slow down guessing without locking out a user who mistypes. Behind a reverse proxy without `CLIENT_ADDRESS_HEADER` all users share the address of the proxy and therefore one limit. A proxy like `mwaeckerlin/reverse-proxy` appends the address it saw to `X-Forwarded-For`, after whatever the client sent, so the service counts the last entry (or the entry `TRUSTED_PROXIES` places from the right behind a chain of proxies). Set the header only behind a proxy that writes it, because a client could otherwise send any address.
- **Timeout.** The default SmartGuard request timeout is 10s, matching the [SmartGuard integration for Home Assistant](https://github.com/martins-netizen/ha-meiertobler-smartguard/blob/5b4bd7a6674ea67d75400ba19a6ead156a7a5b97/custom_components/meiertobler_smartguard/const.py). A longer timeout delays other queued device requests when the SmartGuard stops answering.
- **Cookie without `Secure`.** `SESSION_COOKIE_SECURE=false` lets the session cookie travel over plain HTTP, where anybody on the network path can read and reuse it. It is meant for a closed network only.
- **Issuer over HTTP.** An `http://` issuer exposes the discovery document to network interception and modification. That document selects the authorization, token and signing-key endpoints; an attacker who changes it can redirect those requests. If these endpoints also use HTTP, their keys, client secret, authorization code and ID token travel unencrypted. Restrict this configuration to a trusted network. `OIDC_JWKS_FILE` pins the signing keys; it does not encrypt a token exchange.
- **One origin for several services.** Served below a path such as `http://swarm-01/meiertobler/`, the interface shares its origin with every other service of that host. A script of any of them can call this interface in the user's browser and read the CSRF token from `/meiertobler/api/session`. A host name of its own isolates the interface.
- **Login request.** The login carries no CSRF token, because there is no session yet; it needs the JSON content type, which a form of a foreign site cannot send without the browser asking this service first.
- **Session timeouts.** 30 minutes idle and 12 hours in total limit how long a forgotten browser keeps access to the heating.
- **Metrics.** `/metrics` shows the operating data for the heating system to whoever holds its token: the temperatures, the setpoints, the utility lock and the faults, without a SmartGuard login. It is off until `METRICS_PORT` is set, always needs the token of `METRICS_TOKEN_FILE`, and stays inside the container network unless a port mapping publishes it. Give the token to the Prometheus server only, and keep the port on a network that only Prometheus shares.
- **Security headers.** Every answer carries a content security policy that allows only the service's own scripts and WebAssembly, `X-Frame-Options: DENY`, `nosniff` and `no-referrer`; API answers are not cached.

## Development

The application is written in Rust: the Axum backend (`crates/server`), the Leptos frontend compiled to WebAssembly and embedded in the binary (`crates/frontend` and its static assets), the browser interface crate (`crates/ui-kit`), the catalogue (`crates/catalogue`) and translations (`crates/i18n`). `crates/fake` provides the test SmartGuard. [DESIGN.md](DESIGN.md) records the visual system.

The normal build and test flow compiles Rust in Docker. The host needs Docker, Node.js/npm, Python 3.11 or later and the Playwright browsers:

```sh
npm install
npm run setup:browsers
npm test
```

| Command | Effect |
| --- | --- |
| `npm run build` | Build the application image with Compose |
| `npm start`, `npm run start:dev` | Build and recreate the sample stack in the foreground |
| `npm run start:daemon` | Build and recreate the sample stack in the background |
| `npm stop` | Remove the sample containers and network while preserving named data volumes |
| `npm run deploy` | Push the Compose image to its configured registry |
| `npm run lock` | Generate `Cargo.lock` through the Docker build's lock target |
| `npm run build:doc` | Render the PlantUML diagrams in FEATURES and ARCHITECTURE; needs the `plantuml` command |
| `npm test` | Run the test inventory and record results in its journal; see [TESTS.md](TESTS.md) |
| `npm run test:list` | List execution IDs, states and prerequisites |
| `npm run test:docs` | Select documentation checks |
| `npm run test:i18n` | Select dictionary and translation-key checks |
| `npm run test:compose` | Select Compose configuration checks |
| `npm run test:unit` | Select Rust unit and integration tests |
| `npm run test:store` | Select database tests |
| `npm run test:image` | Select the image contract and its prerequisites |
| `npm run test:e2e` | Select browser end-to-end tests |
| `npm run test:audit` | Select dependency audits |
| `npm run test:ci -- <phase>` | Run a phase of the GitHub Actions pipeline; refused outside that environment |
| `npm run test:clean` | Remove the recorded test stack |
| `npm run screenshots` | Capture the README's real interface against the fake SmartGuard and seeded history in `doc/screenshots` |
| `npm run screenshots:review` | Capture the review views in Chromium and Firefox, light and dark, at 1280 and 400 pixels in `build/screenshots` |
| `npm run check` | Check the Rust code locally without network access; needs Rust/Cargo and cached dependencies |
| `npm run setup:browsers` | Install Chromium and Firefox for Playwright |

For each release, run `npm run screenshots` and review the images. The command checks that it captured every PNG linked here. Commit the updated files under `doc/screenshots` with the release. GitHub displays the files from the same revision as this README.

The [catalogue README](crates/catalogue/README.md) identifies the manufacturer source for `crates/catalogue/datapoints.json`.

### Continuous integration

The Docker workflow runs on pushes to `master`, every hour and when started by hand. It keeps the image family's rebuild conditions: a push or a human start, changed parent images or downloaded sources, an image older than seven days, a missing image or a missing version tag. A build publishes `latest`, the UTC date, the package version and the version with that date. Before replacing public tags, it preserves the previous manifest under its own creation date.

Each architecture runs on its native runner. The compiler preparation, application and fixture images, Rust tests, Cargo audit, source checks, database and image checks, and browser ranges have separate jobs. Every job has a 20-minute limit. Each architecture runs the complete browser inventory in its own GitHub Actions matrix. Browser ranges follow inventory order and allow seven minutes of measured case time per range; a new case initially gets five minutes. `tests/ci/durations.json` records the earlier case measurements. These estimates leave time for dependency installation, image transfer, stack startup and cleanup. A cold build or a slower runner can still exceed its limit and fail the pipeline; native CI timings determine whether the ranges need to be reduced.

The pipeline prepares compiler layers once and builds the application, fake SmartGuard, database-test and Authentik images once per architecture. Test jobs import their archive and check its SHA-256 checksum, source identity, architecture and image IDs before use. They also record the IDs of running application and fixture containers. The final check requires every test of `npm test` to pass on both architectures, with no missing or duplicate result. It then uploads the exact tested application images and joins their immutable registry digests into the public tags. Publication performs no rebuild. Build and test jobs receive no registry credentials.

### ui-kit

The crate `ui-kit` (library `ui_kit`) provides reusable browser components: styles and tokens, header with language choice and account menu, display levels, configurable overview, charts, help popovers and value fields (F27 to F32 of [FEATURES.md](FEATURES.md)). meiertobler-ui is its only consumer; it uses the crate through the workspace path and serves `crates/ui-kit/ui-kit.css` from its container image. Another application can use the same implementation through this repository:

```toml
[dependencies]
ui-kit = { git = "https://github.com/mwaeckerlin/meiertobler-ui", package = "ui-kit" }
```

The [crate README](crates/ui-kit/README.md) describes the stylesheet, the setup, the text keys and the public items.

## Internals

- **The browser never talks to the device.** The backend accepts only datapoints and parts the catalogue names, validates every write, sends one request at a time and classifies every failure; the frontend translates the code of a failure into a sentence.
- **The API has no history.** The device answers 404 for every history, statistics or event path tried and 501 for the datapoint listings, so the recorder samples the graph datapoints into a database.
- **Device answers that differ from the document** are interpreted, not rejected: 2053 sends a boolean where the document names an integer, a missing sensor reads −273.15°C, and a datapoint may be refused or not offered on an installation.
- **Paths.** Controller datapoints use `/api/v1/1001/<serial>/datapoints/<id>`; component datapoints add `/<subsystem>/<instance>` before `/datapoints/<id>`. Some core points in the [SmartGuard integration for Home Assistant](https://github.com/martins-netizen/ha-meiertobler-smartguard/blob/5b4bd7a6674ea67d75400ba19a6ead156a7a5b97/custom_components/meiertobler_smartguard/const.py) use 100000 plus the controller ID. Those paths returned 403 on the measured device, so this interface uses the documented controller IDs.

## Licence

The [GPL-3.0-or-later licence](LICENSE) covers this repository. The vendored crate `vendor/paste` keeps its own licences, [MIT](vendor/paste/LICENSE-MIT) and [Apache-2.0](vendor/paste/LICENSE-APACHE). The interface uses Lucide SVG icons. Their ISC licence and the MIT licence for icons derived from Feather are included in [crates/ui-kit/LICENSE-lucide](crates/ui-kit/LICENSE-lucide).
