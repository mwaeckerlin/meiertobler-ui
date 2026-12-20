- 2026-12-20 **1.0.67**
    - Use the current shared stylesheet and inline value editor.
    - Build WebAssembly in a separate CI job before bundling the tested images.

- 2026-12-20 **1.0.66**
    - Wait for the heating curve's measured limits before opening its menu in the browser check.
    - Wait for the reset temperature adjustment in the recorded change-log check.

- 2026-12-20 **1.0.65**
    - Use the shared browser cache for SmartGuard display reads and retain the existing storage keys.
    - Measure the neighbouring chart from its mounted card when checking that opening a table preserves its height.
    - Retry starting the test stack once when an image pull reports an authentication error.

- 2026-12-20 **1.0.64**
    - Keep a chart visible as soon as its measurements can be displayed, including during the initial live update.
    - Verify the first timeline table after a complete live round and confirm the server's outdoor reading before delaying the pump response in the dashboard layout check.

- 2026-12-20 **1.0.63**
    - Keep socket-covered readings off HTTP polling when the browser already has a newer confirmed sample.
    - Use each measurement's server observation time to reconcile HTTP and WebSocket updates.
    - Retry a temporary container registry failure when starting the browser test stack.

- 2026-12-20 **1.0.62**
    - Preserve the marked drop position when the dashboard reflows during a drag.
    - Update the live dashboard and charts from server observations without requiring a history database.
    - Verify that the recorder has observed a baseline before testing changes made at the device panel.
    - Wait for a live snapshot of every initial state before testing timeline changes.
    - Verify the restored boolean reading before exercising the switch editor.
    - Verify the cached controller reading and saved layout before holding an unrelated pump reading in the dashboard geometry check.

- 2026-12-20 **1.0.61**
    - Show newer confirmed readings when the browser receives an older recorder round.
    - Keep browser test pauses scoped to the request being tested.

- 2026-12-20 **1.0.60**
    - Use the same reported reading for the pool temperature display and its editor.

- 2026-12-20 **1.0.59**
    - Translate the response sent while the server collects its first SmartGuard readings.
    - Update the fault status and hot-water controls as new readings arrive.
    - Keep the server observation time when a write is read back.
    - Use shared session startup and dashboard period navigation from lib-rust.
    - Update a displayed reading and its unchanged editor from the same live observation.

- 2026-12-20 **1.0.58**
    - Open signed-in pages with the last data available in the browser and apply the server's observations as they arrive.
    - Refresh SmartGuard readings and configuration in the server, including installations without a history database.
    - Show the startup retry action after a failed load.
    - Distinguish a failed reading from a device outage and keep background refreshes from extending idle sessions.

- 2026-12-19 **1.0.57**
    - Share the interface, device settings and recorder with VistaPool and ToDo through lib-rust.
    - Preserve the recorder format for stored readings and change-log authors.

- 2026-12-18 **1.0.56**
    - Measure card title styles while the titles are connected and report the browser requests when startup fails.

- 2026-12-18 **1.0.55**
    - Measure the visible legend label itself in the phone-size browser test.

- 2026-12-18 **1.0.54**
    - Start all utility-lock history fixtures from an inactive recorder sample and check subsequent status rounds.

- 2026-12-18 **1.0.53**
    - Start the utility-lock browser test from an observed inactive recorder sample.

- 2026-12-17 **1.0.52**
    - Include the sequence of readings and requests when the utility-lock browser test fails.

- 2026-12-17 **1.0.51**
    - Keep the recorded start of a utility lock through a missing reading.
    - Finish held history responses before the drag tests close the page.

- 2026-12-17 **1.0.50**
    - Keep navigation visible when opening tariff settings or scrolling.
    - Install the utility-lock history fixture before the status component starts.

- 2026-12-17 **1.0.49**
    - Give the container build user a writable cache for Git dependencies.

- 2026-12-17 **1.0.48**
    - Fit notices to their text using the shared message layout.
    - Link to the energy settings when the report has no configured tariff.

- 2026-12-16 **1.0.47**
    - Keep energy chart controls active while the report updates.

- 2026-12-16 **1.0.46**
    - Verify the status and account menu destinations and align the guide with the shared interface.

- 2026-12-16 **1.0.45**
    - Check the shared system layout and wait for stable chart controls in browser tests.

- 2026-12-16 **1.0.44**
    - Compile the accessible confirmation dialog in both device interfaces.

- 2026-12-16 **1.0.43**
    - Share the startup screen, navigation, device panels and editing controls with VistaPool.

- 2026-12-16 **1.0.42**
    - Keep newer recorder readings and availability authoritative in unit tables.

- 2026-12-16 **1.0.41**
    - Use the same verified base images when loading the compiler cache.

- 2026-12-16 **1.0.40**
    - Verify digest-pinned build inputs by their recorded digest throughout CI.

- 2026-12-16 **1.0.39**
    - Update the System inventory from confirmed live datapoint availability.

- 2026-12-16 **1.0.38**
    - Update fault indicators when a later recorder reading arrives.

- 2026-12-16 **1.0.37**
    - Return recorder status after clearing the saved sign-in.

- 2026-12-16 **1.0.36**
    - Keep the shared settings notice available when the form is reopened.

- 2026-12-16 **1.0.35**
    - Use the WebAssembly URL setter to select the WebSocket protocol.

- 2026-12-16 **1.0.34**
    - Share WebSockets, settings and error views with VistaPool. Keep menu icons visible and refresh pages automatically.

- 2026-12-16 **1.0.33**
    - Use more of the transparent MRW icon for the heating symbol.

- 2026-12-16 **1.0.32**
    - Keep both the field and its label available when compiling the shared filter.

- 2026-12-16 **1.0.31**
    - Use the same dashboard heading, date control, measurement cards, page styling and account navigation as VistaPool.
    - Start OpenID Connect directly on a missing session and after signing out of the app.
    - Enlarge the heat waves in the transparent MRW icon.
    - Check the counter bars across Swiss calendar days in the rolling 24-hour browser test.
    - Open the status panel by keyboard when verifying the refreshed network operator.
    - Check EVU lock history across completed status reads on the changes page.

- 2026-12-16 **1.0.30**
    - Give extrema lines their intrinsic height in Chromium and Firefox.
    - Verify that the pointer reaches the plot before inspecting the live chart in the browser test.

- 2026-12-15 **1.0.29**
    - Measure the neighbouring chart after it has drawn before comparing its height with the data table open.
    - Centre the chart drawing in the viewport before testing pointer interaction below the sticky toolbar.
    - Stack the minimum and maximum in measurement cards without depending on percentage heights in Firefox.

- 2026-12-15 **1.0.28**
    - Wait for in-flight energy report handlers before closing the browser in the cost adjustment test.
    - Install browser dependencies independently of the runner's Microsoft package repository.
    - Wait for the dashboard and baseline flow temperature before opening the menu in the chart focus test.
    - Measure both System inventory cards in one layout when testing their alignment.

- 2026-12-15 **1.0.27**
    - Use the 3D MRW heating logo in the header, startup screen and browser tab.

- 2026-12-13 **1.0.26**
    - Check the header at double text size in a separate browser case for each installation status.
    - Supply recorded energy when checking dashboard card controls at double text size.

- 2026-12-12 **1.0.25**
    - Measure live reading cards together after each viewport change in the dashboard browser test.
    - Leave more time for stack startup in each native browser CI job.

- 2026-12-12 **1.0.24**
    - Supply recorded energy in the dashboard reorder test independently of when the test recorder starts.
    - Measure both charts after their responsive drawing sizes settle in the plot alignment test.

- 2026-12-12 **1.0.23**
    - Make the chart and recorder browser checks independent of earlier test settings and live refresh timing.

- 2026-12-12 **1.0.22**
    - Keep large dashboard values within their column beside the maximum and minimum on narrow screens.
    - Update CI browser timings from the full local runs so jobs group cases by their recorded durations.

- 2026-12-12 **1.0.21**
    - Connect to a SmartGuard that requires HTTPS when its device address was entered with `http://`.
    - Open SmartGuard directly through the identity provider on installations that use only OpenID Connect.
    - Put Changes, Errors, System and Settings in the profile menu. Show an icon with each menu command.
    - Edit energy and cost sources in the same card editor as other readings. Show hot-water costs in the default cost card when the report supplies them.
    - Set the first selected reading above the table in large type on any reading card.
    - Add the Energy consumption card, with the same displays as Energy costs. Select peak and off-peak energy and costs when a dual rate applies.
    - Show the first selected value above the pie legend in large type when selected.
    - Group the first value, sum and title options under «Grosser Wert» in reading and pie cards. Show the optional label below the large value.
    - Choose time or the first selected series as the horizontal axis. Keep a visible track for each state series. Use the same colour for a state in every track and list each state once in the legend.
    - Show one amount per energy or cost source in the chart data, hover labels and CSV. Fill gaps and future intervals automatically.
    - Allocate measured heat-pump electricity by the interval readings, comparable recorded hours and the known consumers. Keep the measured total and original tariff, including in older recordings.
    - Rename datapoints directly in reading cards, chart legends and installation tables. Use the saved name across the interface and clear the text to restore its default.
    - Label the circuit operating mode status «Betriebsmodus» and its normal state «Normal» in German.
    - Hide uninstalled sensors from the device tables. Open the diagnostic message for a reading from its warning or error dot.
    - Give active and absent installation parts their own cards in System. Show «Nicht vorhanden» for parts the controller reports as absent.
    - Align tariff labels and controls side by side when their field group is wide enough.
    - Give the chart editor title more room at large text sizes.
    - Align the plot height, legend and captions across line, scatter and bar charts. Give scatter plot labels enough room for precise values on narrow scales.
    - Keep the navigation menu at its scroll position when the header recalculates its layout.
    - Verify dashboard layout and drag-and-drop from a fresh installation.
    - Verify that help closes with its button and with Escape.
    - Use the same automatic title on a card and in its editor.
    - Hide distributions without amounts and keep their settings and position.
    - Include all selected amounts in the calculated sum, including an installation total selected together with individual consumers. Move only the chosen large value above the pie legend and retain every source in the data table.

- 2026-12-10 **1.0.20**
    - Keep typed room, pool and hot water temperatures when the cost report refreshes. Sending stays disabled during a pending write. Invalid setpoints stay blocked, and unrelated report changes preserve keyboard focus.
    - Keep keyboard focus on the selected control when the date picker opens.
    - Remove the pool temperature-sensor status from cost adjustment.
    - Fill recording gaps in the 24-hour energy and cost charts from the same Swiss clock hour in nearby recorded days, with preference for the same weekday.
    - Use open dashboard space for existing charts. Show a transparent heat pump illustration when one reading slot remains.
    - Align the current values in reading cards. Place the maximum above the minimum in the last column, at the original row height.
    - Arrange Settings as sections with full-width labels, and show the detected use and pool control in the automatic options.
    - Show the individual installation parts in the navigation when they fit. Put the unit status next to the title and give datapoint labels more room.
    - Show the configured pool water target on the overview, including for an externally controlled pool.
    - Group active and inactive parts separately in System, put the configuration refresh in the header and simplify the export layout.
    - Refresh readings, tables and current charts from authenticated recorder updates over WebSocket.
    - Show heating changes directly with their datapoint, previous and new values, and origin. Local settings history remains available through data export.
    - Compare several readings or states against time or another datapoint. Show building and pool flow temperatures on one outdoor-temperature axis.
    - Show the energy or cost distribution of the selected period as a pie chart.
    - Add a common close button to popup panels and place it beside Download in chart tables.

- 2026-12-10 **1.0.19**
    - Reorder the same visible cards with the keyboard or by dragging. Cards that are temporarily unavailable keep their saved position.
    - Hold the overview toolbar at its measured height during a drag so live updates keep the drop target in place.
    - Keep the navigation panel within the visible area below the header when text is enlarged.
    - Wait for the active grid reading before measuring the complete dashboard order in the circuit drag test.

- 2026-12-10 **1.0.18**
    - Remove unused translations for the former energy report weather table and calibration details.

- 2026-12-10 **1.0.17**
    - On narrow reading cards, minimum and maximum move below the main reading. At large font sizes their labels and values wrap inside the card.
    - Reading rows can stack their labels and values at large font sizes. Numeric values and their trailing units stay within the card.
    - Heating-curve axis values and names have separate lines, including when a name wraps at large font sizes. Time and date labels stay inside their drawings, including on narrow screens.
    - Dashboard cards keep their positions while being dragged, including when new readings change which cards are available.
    - Close chart tables and the tile editor with Escape or by clicking outside. Escape returns keyboard focus to the control that opened them.
    - A failed view save leaves its retry button accessible below the navigation, including when a chart menu is open. When large text leaves very little space, the period controls scroll with the page so the charts stay reachable.
    - The tile editor shows available datapoints and keeps recorded history selectable. The System page lists confirmed unavailable datapoints and parts «Nicht in Betrieb».
    - Restoring a saved tariff value clears its validation message and field marking.
    - Saving a new tariff from a template confirms the stored start date without treating the date proposal as a conflict.
    - Restore the native tests for recorded extrema and shared circuit consumption after the overview’s value format changed. The local frontend check now compiles these tests.

- 2026-12-10 **1.0.16**
    - The overview keeps readings and charts in separate groups. Cards in each group have equal dimensions and keep their saved order. Reading cards share one layout for a large current value, readings in rows and minimum and maximum for the selected period.
    - A common card heading uses the same typography and spacing for readings and charts. Personal component names appear in card titles, and units follow their values, including CHF.
    - The overview and energy costs share the same sticky period selector. The overview's add button sits to its left. The main navigation remains visible as the page scrolls.
    - Inspect a chart by pointer, touch or keyboard. Its timestamp and values appear over the plot without moving the surrounding content. The inspection and keyboard focus survive a refresh and a window resize.
    - Scatter plots label both axes. Chart tables open in a large dialog with CSV download. Card menus close when you select their trigger again, click outside or press Escape.
    - Readings without a value and charts without any recorded values stay out of the overview. System lists known unavailable datapoints under «Nicht in Betrieb».
    - Settings use a flat layout with columns where the screen has room. Valid edits save as you enter them. Help buttons stay beside the last word even when the label wraps.
    - Component pages show the device type and operating state next to the name. Related tables sit in columns on wide screens. The operating history follows the tables and shows when each recorded state started and ended. Long selections load in bounded pages while retaining the transitions available in the recording.
    - Changes lists configured areas for filtering. The login form explains how to activate the SmartGuard WLAN and set the credentials, with a link to Meier Tobler's video.
    - Energy costs show one summary and two charts. Consumers without amounts stay out of the summary, and the displayed consumption and cost shares each add to 100%. Light blue dashed bars show projections.
    - Choose the MeteoSwiss station for the installation. The projection uses recorded outside temperatures where available and the selected station's climate normals for other hours.
    - Compare costs by adjusting the building's heating and cooling settings, the pool water temperature or the hot water target. The report updates as you edit. Reset restores the original values, and Send applies eligible settings to the controller.
    - Configure whether a circuit serves a building or a pool and how the pool is controlled. A fresh device configuration read updates the automatic classification for energy costs. An externally controlled pool has pool-specific simulation inputs. An internally controlled pool with a sensor offers its water target under «Temperaturanpassung».
    - Restoring a hidden dashboard card returns it to its previous position.
    - Cards and selected readings keep their drop targets in place while new values arrive.
    - The state timeline adjusts the number of time labels to the available width so adjacent times stay readable.
    - Following a help link to another setting now updates the address. The Back button returns to the previous datapoint.
    - Browser test groups start the Authentik provider only when they exercise sign-in through it.
    - Use Serde 1.0.228 in place of the withdrawn 1.0.229 release.

- 2026-12-08 **1.0.15**
    - Move any dashboard card by its handle. The card follows the pointer and the dashboard saves its new position when you release it.
    - Click a card title to rename it. Choose Edit in its menu to select readings by circuit or reorder them by their handles. The default title follows the selection until you give it a name.
    - Reading and chart cards share the Table, Edit and Remove actions. Select a reading on the card to open its datapoint.
    - Choose current readings or a time chart when adding or editing a card. Current-reading cards can also show daily highs and lows. The editor displays the latest reading alongside each datapoint.
    - Use the arrows on the overview and energy report to move through the recording. The date shows the last day in view. Select it to return to today.
    - Compare electricity consumption and cost per heating circuit. Shared operation uses circuit flow and temperature readings, recent compressor pauses or equal shares, depending on the available measurements.
    - Time-series exports include the cooling rate of each circuit during compressor pauses. When tariff prices cover only part of a period, the energy report shows the known cost.
    - The hot water row distinguishes zero consumption from an unknown share of heat pump electricity. It includes the immersion heater’s contribution when available.
    - The loading screen follows your browser’s preferred language and offers a retry if the application fails to load. Set a different language on the login form or in the account menu.
    - Find circuits by number or name. Beginner and Standard hide readings confirmed missing for the selected period. Expert can select them.
    - Click a component name to use your own label throughout the application. Clearing the name restores the label supplied by SmartGuard.
    - Refresh the readings from the header. Each datapoint has its help beside its name. Expert view also shows the datapoint number.
    - The browser test now keeps the Save button at the lower window edge while checking the position of its confirmation on desktop and phone.

- 2026-12-08 **1.0.14**
    - The release job takes the digest from each successful Docker push. It can verify and publish both architectures without pulling the images again.

- 2026-12-08 **1.0.13**
    - Keyboard focus stays on the selected chart control when new readings arrive. Pressing Enter on Table opens the readings for that chart.
    - Clicking another control while a chart menu is open closes the menu and activates the selected control.
    - The equipment type below a component name uses the same text size as other secondary labels on desktop and phone.

- 2026-12-08 **1.0.12**
    - Run every browser test on both CPU architectures in separate GitHub Actions matrices. The release checks both matrices before publishing images.

- 2026-12-08 **1.0.11**
    - Arrange readings and charts together anywhere on the overview. Every tile has a move handle. The plus button adds a reading, a chart template or a custom chart. Existing arrangements retain their order.
    - Beginner pairs the outdoor and hot water temperatures and each active circuit's measured flow temperature with their histories. Selecting a reading opens its datapoint.
    - The outdoor temperature card shows the minimum and maximum for the selected period, including the extremes retained in aggregated measurements. The energy report links directly to the tariff settings. Its information button explains how missing readings and fixed fees affect costs. Selecting a circuit opens its operating history for the same period.
    - Use the names reported by SmartGuard throughout the interface. Users can give a part a personal name in Settings and restore its current device name by clearing the field.
    - Switching to Expert from a datapoint keeps its editor open and the input focused. Compact state charts keep the last time label on the axis.
    - The test runner can select an individual browser test inside an unnamed Playwright group, including the touch-enabled heating curve.
    - The test runner writes the complete list of tests when another process reads it through a pipe. This preserves every case in the GitHub Actions matrix for large test suites.

- 2026-12-07 **1.0.10**
    - An orange header indicator identifies a heating system outage. A red indicator identifies a server outage. The interface shows the last readings and their original times and disables heating controls until the connection returns.
    - Run `npm start` without a SmartGuard address to try the interface with a local simulator. The demo keeps its readings and recording key in separate volumes. Set `SMARTGUARD_URL` to connect to your controller.
    - The README screenshots show the simulator with a fictional device identity. The screenshot command checks that it captured every image referenced by the README.
    - The heating curve labels its horizontal outdoor temperature and vertical flow temperature. A pointer or the arrow keys select a measured pair and show both temperatures below the plot. Half-degree ticks retain their decimal places on small screens.
    - The overview keeps charts the same size across each row. The legend below a curve shows each series and its value at the selected time. The chart menu contains the series switches, explanations and data table. The selected time and keyboard focus survive a background refresh.
    - Rename a chart by selecting its title, move it by its handle or arrow keys, and edit its measurements in the chart menu. Custom charts support several components and separate scales for different units. Personal preferences save automatically.
    - Give each heating or cooling circuit a personal name and choose Building or Swimming pool. The circuit pages, overview and cost report keep the technical circuit number. Pool controls distinguish the pool water target, heating-water flow temperature and sensor presence. Circuit display choices do not split energy costs.
    - When an electric immersion heater ran without a configured power rating, the report and overview mark the known totals as incomplete and link to the power setting.
    - When hot water is inferred from a temperature rise, a tank immersion heater running during the same ten-minute comparison makes the heat source uncertain. The total retains that electricity and discloses the amount whose use is uncertain.
    - Energy costs show consumption and cost for the selected period, including projections. Operating states identify individual circuits. When several circuits can receive heat, the summary shows their combined amount and the circuit details show each possible cost range. Select a circuit name to see the recorded states.
    - Series exports use format version 4 and identify the possible circuits for each shared heating or cooling interval.
    - System uses the same gutter between cards as the overview. All display levels can reach Settings from the account menu. Server and tariff changes share one Save.
    - Update serde_json to 1.0.157, which includes the fixes for RUSTSEC-2026-0649 and RUSTSEC-2026-0650.

- 2026-12-07 **1.0.9**
    - on narrow phones the overview shows the four periods in two rows. Each button keeps its full label even with wider letters.
    - with double text size on a phone, the menu stays beside the SmartGuard name. The navigation, device status and account panels fit the window, including the language selector.

- 2026-12-07 **1.0.8**
    - the System page keeps Open settings beside its title, within reach while device details load. Data export is the first section below the title.
    - Data series and Table stay under the pointer when an hourly energy report arrives or a reading changes the height of a card above the chart. Releasing the control opens it on the first click.
    - at 200% text size, the overview title, period selector, description and Customize overview control remain readable on phones and desktops.
    - the export choices stack below the introduction when the available width is too narrow for the reader's text size.
    - the phone header keeps the menu and full brand name together when text is enlarged to 200%. Device status and account share the next row.

- 2026-12-07 **1.0.7**
    - on the overview, Table and Data series open or close on the first click, even when new readings arrive or the first daily energy report appears during that click.
    - heating charts keep labels legible over the measured curves. When space is tight, the legend below the chart gives each name and temperature. On touchscreens, the page can also be enlarged with two fingers over the plot.
    - on a narrow phone with enlarged text, the overview places each reading below its label. The period selector wraps, and both the full values and links to their settings fit on screen.
    - on phones, the first device status reading keeps the Download button in place. The status button shows the full message when opened, and a fault is also named in the header.

- 2026-12-07 **1.0.6**
    - after you select a city tariff, its prices, fees and tax fields stay visible and editable in Chromium.
    - at 1280 pixels, the page links fit beside the brand, device status and account even with a wider system font and a scrollbar. On a 390-pixel phone, the menu and account keep their labels when the installation reports normal operation.

- 2026-12-07 **1.0.5**
    - a read-only container can export current readings and browser settings without a database. The image provides a writable `/data` volume for preparing the download.
    - the System page opens with the data export. On phones the choices and download button come before the privacy note. Download stays in place while the device identity and versions load below it.
    - the phone header keeps the menu, device status and account within reach when a scrollbar takes up space. At large text sizes the menu and brand wrap above the status and account controls.
    - charts leave room between the first time on the horizontal axis and the lowest value on the vertical axis. Values at the ends of the curves are spaced apart even when several series reach the same temperature.
    - selecting a time on a chart lists every selected series. A missing observation has its own label, and a measured zero keeps its value and unit. The same readings are available from the keyboard.
    - temperature and power charts keep older readings visible when the sampling interval changes. Gaps in the recording break the line and a single reading appears as a dot. The heat pump’s coefficient of performance also breaks where either power reading is missing or the electrical input is zero.
    - new 15-minute averages retain the start, end, minimum, time-weighted average and maximum for each continuous stretch. These values appear in the JSON and CSV time-series exports under `history_aggregate.coverage_runs`. Existing averages keep their stored values.
    - browser test jobs select their assigned cases by name from the saved release plan. Rounding a time estimate during transfer to GitHub's runners no longer prevents the tests from starting.

- 2026-12-07 **1.0.4**
    - after a write to the controller, the result shows what the device read back and whether the change could be recorded. It distinguishes a missing history database from a failed log entry.
    - the energy comparison table keeps complete names and amounts at its content width inside the existing horizontal scroll area; all seven columns remain available on phones and at enlarged text sizes, printed consumer rows align all their values beside the same translated column labels, while unassigned energy cells retain their labels without repeated status dots
    - missing-sensor monitoring labels retain their established input inventory when recording expands to the full catalogue; named metrics, complete recording and export snapshots remain available without additional device requests
    - the current-readings export reads every catalogue point of discovered active parts directly, retains raw answers and individual times, and preserves the earlier recorder snapshot separately in schema version 3
    - all chart types adapt to their own card width and the selected base font; full-width plots precede compact series controls, long tooltips wrap, and names and totals stay below the plot with their colour and projection markers; hovering or focusing a selected control identifies its curve
    - recording includes every documented readable datapoint of the controller and active parts, including settings and the original numeric value of Panasonic 1007 operating-mode datapoint 1114; catalogue additions need no separate recording list and existing history is retained
    - the current tariff can identify published Stadtwerk Winterthur guidance in the status panel and blocking-signal help, with official sources in all four languages; active device signals stay visible before and after the announced 1 January 2028 shutdown, and saving another tariff updates the context immediately
    - System shows progress while the service reads the installation, prepares the export and transfers the file. Reloading the page finds the user's export again. Download stays visible and disabled while a job is in progress.
    - the overview editor puts the card catalogue and chart builder above the dashboard. Search finds measurements by name, circuit, unit or datapoint and keeps checked series when the search changes.
    - energy costs list actual circuits, hot water and immersion heaters directly; simultaneous circuits remain unassigned instead of receiving temperature-based shares; house/pool grouping, pool selection and the additional house-baseload estimate are removed, with historical data retained; unknown circuit shares display as unassigned rather than zero consumption, while explicit fixed fees remain visible
    - when the heat pump's operating mode is unavailable and its circuits report both heating and cooling, their shared electricity remains unassigned. Earlier quarter hours are recalculated wherever the raw readings still provide sufficient coverage.
    - the Docker pipeline splits the complete test inventory across native amd64 and arm64 jobs with 20-minute limits, shares each architecture's built images with the tests and publishes the exact tested application image IDs; parent/source/age rebuild conditions and dated/versioned tags remain in effect
    - «System» lets signed-in users select «Aktuelle Messwerte», «Messreihen», «Protokoll» and «Benutzerkonfiguration», individually or together, for one JSON download; adding CSV for «Messreihen» produces a ZIP archive containing that JSON file and five CSV files, with the log and configuration in JSON and no separate README; headers describe versions, times, selected data, table counts, retention and units
    - export excludes recorder credentials, passwords, keys, tokens and secret columns; other users' overview layouts and unreadable audit items of another or unidentified user are replaced by secret markers; database tables share a consistent snapshot, and interrupted downloads remain incomplete with their cause recorded in the service log
    - the settings page uses one draft and one Save/Cancel bar for language, display level, overview reset, operating values and energy settings; server changes validate and save together, invalid fields retain their drafts, and browser-only preferences apply after a successful save
    - logged local changes are grouped into one «Änderungen» entry per save under «Lokale Einstellungen», with the user and complete old/new values; browser-only preferences and automatic view bookkeeping create no entry; recorder credentials log usernames and a password-changed marker without secret values
    - «Änderungen» labels device entries «Heizung» and local entries «Lokale Einstellungen»; «Art» and «Herkunft» filter by type and origin, and changes detected outside this interface use `<external>` with the interval between the old and new readings
    - a save of the energy costs refused because another save changed them keeps the draft unchanged; the user chooses for each value both changed between «Ihr Wert» and «Gespeicherter Wert», and «Auswahl übernehmen» carries the draft over; no value of the user is replaced without his choice, also not one he changed after the refusal
    - a list or a tariff period both changed shows the differing values of both sides, line by line, before the user chooses
    - a number field of the energy costs holding a text that is no number keeps the text, also when its period is re-dated or a line before it is removed, and is refused before anything is sent, named «‹Text› ist keine Zahl.»; it never removes a stored value, and an empty optional field saves as none
    - another user's overview stays hidden in the latest entry of a part as well, as in «Änderungen»
    - device writes record the SmartGuard user with «SmartGuard-Anmeldung» or the identity-provider user with «Single Sign-on, Kennung ‹subject›»; historical entries retain their usernames
    - «Energiekosten», day: today shows exactly the 24 hours up to now in hourly bars across midnight, with partial first and last hours; «Früher» and «Später» move by 24 hours, and past now «Später» shows tomorrow's calendar day; any other date shows its calendar day; a report reaches at most 100 years after now
    - the projection covers the rest of the selected day, month or year after now as well, with the fixed fees after now as projected costs
    - where a degree-hour regression is not possible, for fewer than 48 recorded hours or a factor not above 0, the heating follows the recorded energy per heating degree hour, so summer months without heating degree hours get no heating
    - projected energy is priced: time before the first tariff period at its prices, named on the page; without any tariff period the costs are marked incomplete and the kWh without a tariff are named, never shown as free
    - where operating states or temperatures do not allow energy to be assigned to individual circuits, it is shown as «Heizung (Kreis unbekannt)» or «Kühlung (Kreis unbekannt)», with an explanation; stored estimates are recalculated once
    - both charts show each consumer's projected amount as a series of its own, «‹Verbraucher›: Hochrechnung»
    - the table comes first, followed by one line of coverage and the notices; the projection methods, the estimate ranges and the climate normals stand in «Mehr dazu»
    - a share above 0 and below 1% reads «< 1%», one between 99% and 100% «> 99%»
    - «Berechnung» shows a short summary; the details stand in «Mehr dazu»
    - first applying a template to a new 2026 tariff period moves its proposed date to 2026-01-01 where no other period starts in between; dates entered by hand stay unchanged
    - the range of the projected costs stays ordered with zero and negative prices
    - `METRICS_PORT` switches on the values for a Prometheus server: the service answers `/metrics` on that port, outside `BASE_PATH`, in the Prometheus text format, so the monitoring deployment can show the heating and send its alarms, for example to Telegram; the port reserved for it is 8619, and the metrics stay off while it is empty
    - `/metrics` always needs the bearer token of `METRICS_TOKEN_FILE` (default `/run/secrets/meiertobler_ui_metrics_token`); with `METRICS_PORT` set, a missing, empty or unreadable token file, or a token with a space or a character outside printable ASCII, prevents startup and names the setting
    - the metrics show the last recorder round without asking the SmartGuard again: reachability, failed reads by cause, recorder times and failures, temperatures, setpoints, flow limits, circuit and heat pump states, utility lock, Smart Grid status, fault inputs and heat pump alarms, missing sensors, compressor starts and hours, and power; with them on, the recorder also reads and records the fault inputs 1004 to 1006 and the heat pump setpoints 1024, 1026, 1028 and 1137 where the model has them
    - the header chooses its layout from the available width and the space needed by its contents: one row with page links, one row with «Menü», or two rows with «Menü» and «SmartGuard» above the status, running commands and account button; navigation destinations and running command buttons remain available; the two-row layout shows the account icon, with the full user name in the account menu; the brand gains a gradient mark and band, the current page uses the accent colour, navigation has page icons, and controls have hover, pressed and focus styles
    - «Summe Haus» and the other totals on «Energiekosten» use bold text, a tinted background and an accent bar; consumer names are indented beneath them; card and chart titles use the secondary text colour to give values more prominence
    - the header holds the pages of the display level, «Anlagenteile» with the page of every part in use, a status button with dot and text whose panel shows the faults, the connection to the SmartGuard, the recording and the electricity grid, a button for each running grid signal, and the account menu with language, display level, «Alle Einstellungen» and «Abmelden»; the fault banner of the overview stands only while a fault is active
    - three display levels, «Einsteiger», «Standard» for a new user and «Profi», choose the pages of the navigation, the overview, the depth of the help and the settings a datapoint page lets you change; «Profi» adds the address and the raw value of each datapoint; a level only changes the view, never a permission
    - each user arranges the overview for himself: «Übersicht anpassen» moves, sizes, hides and adds cards, among them a value card for any datapoint and own charts of up to four recorded values; «Speichern» stores the arrangement for the sign-in on every device, without a database in this browser, and «Standard wiederherstellen» returns to the default of the level
    - the overview starts with «Jetzt» (outdoor temperature with the lowest and highest value of the period, hot water, today's estimated energy costs against yesterday, each heat pump) and «Räume» (each circuit, the electricity grid), followed by the charts in rows
    - charts label each measured line at its endpoint; constant recorded values use named dashed references, with «Alle Grenzen zeigen» for values outside the scale; room targets are initially hidden and remain selectable in «Datenreihen»; hot water sensors can share a line when at least 95% of paired readings fall within `CHART_TOGETHER_THRESHOLD`, with «Einzeln zeigen» to separate them; unchanged operating states have an expandable list
    - the «Datenreihen» list shows each series' colour and uses dashed line symbols for constant recorded values
    - update pin-project-lite to 0.2.19; the registry marks 0.2.18 as yanked
    - the stacked bars of «Energiekosten» list each consumer with its sum and colour marker below the full-width plot
    - the grid datapoints keep their document names «EVU-Sperre Befehl», «EVU-Sperre Status», «Smart Grid Befehl» and «Smart Grid Status», and their help explains EVU and Smart Grid; the names at the line ends of the charts use the document terms, for example «Raumtemperatur SOLL Heizen», «Sollwert Warmwasser» and «Vorlauf Min. normal»
    - page content fills the window inside a 1rem margin; cards fill their rows and charts their cards; page introductions are shortened or removed where the controls already explain the page
    - «Einstellungen» starts with «Sprache», «Darstellung» and «Übersicht»; the account menu, the login page and «Einstellungen» offer the four languages in one select, each by its full name in its own language; the account menu applies a language or a level at once, «Einstellungen» with its «Speichern»
    - reusable browser components are provided by the `ui-kit` crate and consumed by meiertobler-ui
    - every abbreviation of the interface, such as «EVU», «COP», «WP» or «CHF», shows its expansion in the current language when the pointer rests on it, in names, headings, tables, help texts and charts
    - a failed store of the display level or the overview, and a stored view that cannot be read, show a line below the header with the reason and «Erneut versuchen»; the default view then stores nothing over the stored one
    - retrying a failed view save keeps the interface responsive, so display levels and chart-series choices can still be changed and saved afterwards
    - a fault input whose latest read failed keeps the status «Störmeldungen nicht lesbar» until it answers again
    - the cost card of the overview counts exactly up to now and yesterday up to the same Swiss clock time, names a time the clock skipped or showed twice, and marks missing or assumed prices as «Energiekosten» does; the charts per day of the overview carry the projection of each consumer and the unallocated fixed fees
    - a series or operating state with a gap or a single reading no longer folds as unchanged; the heating curve offers «Alle Grenzen zeigen»; a changed `CHART_TOGETHER_THRESHOLD` applies to the charts as soon as «Einstellungen» stored it
    - at «Einsteiger», «Einstellungen» shows every group with «Alle Einstellungen» or a direct link; a help stays inside the window after «Mehr dazu», which moves the keyboard focus to the revealed text
    - three text sizes, the full account name in the header, and no frame around cards, charts and blocks of a page
    - a setting on the page of a part stands in one line: the pencil «Bearbeiten» beside its value opens its editor, or names the level that changes it with «Zu ‹Stufe› wechseln»; the clock «Verlauf» leads to its change log and names the last change on hover and keyboard focus; the help of a setting says how it is changed; help links and addresses with `#dp-…` open the editor
    - the forms of «Einstellungen» and of the energy costs set label and field in aligned columns, with the unit beside the field and no frame around each field; the bar with «Speichern» and «Abbrechen» stays at the foot of the window and shows unsaved changes, a changed field is marked beside its label and a refused one in the colour of an error; rows narrower than 35rem stack controls below their labels, keeping control columns at least 20rem wide when beside labels; help buttons stay beside wrapping labels, and selects can grow for longer options within their column
    - the manual tariff choice reads «Preise selbst eintragen»
    - «Energiekosten» shows each heating/cooling circuit as a consumer of its own, named as in the navigation; several active circuits retain their common energy in an unassigned row, and known fixed fees remain visible separately; stored estimates are recalculated once from the remaining raw readings
    - time without power data is projected for every day, month, year and range where recordings support a model, already from a few recorded minutes or hours: by heating or cooling degree hours, a weekly or daily hot water profile or the mean power, with the MeteoSwiss 1991–2020 normals of Aadorf/Tänikon where no outdoor temperature is recorded; the table and both charts show projected amounts apart, with the method per consumer and, with sufficient covered hours, a model-based estimate range
    - the tariff and assignment settings are the group «Energiekosten» of «Einstellungen», saved with the other settings of the page; the former address leads there
    - «Energiekosten» estimates electricity use and costs by consumer, with tables, charts, tariff periods, VAT and fixed fees; it explains power-data gaps, whole-kilowatt precision and estimated assignment
    - household tariff examples for ten Swiss cities contain kWh-dependent components only; supply area, product, meter, eligibility and missing components require checking against the actual tariff; fixed fees remain manual
    - tariff templates identify explicitly required manual prices, including the CKW municipal concession levy, in the cost report, link to their settings and mark table amounts as incomplete; assigned zero and negative prices remain valid
    - conditional tariff options retain their own association after a component is renamed; switching one off removes its line and switching it on adds it once
    - the test runner keeps source-bound results, selects exact browser cases and checks ownership and cleanup; image IDs record builds and controlled reuse across calls on unchanged source
    - the recorder stores changed readings and repeat readings controlled by `RECORDER_KEEPALIVE`, with timing saved for historical hold and gap rules; chart averages are weighted by covered time
    - retention preserves raw inputs still needed for open energy buckets, and serializes raw deletion with energy reassignment
    - session idle timeout and maximum age default to no limit (previously 30m and 12h); an empty environment value or saved dialog field means no limit, and existing sessions use changed limits from their next request
    - each of the eleven operating settings has an information button explaining its meaning, input format, bounds, default and effect; empty retention and session-limit fields show an unlimited placeholder, and other empty fields show the effective value
    - logout, session expiry and a refused interface sign-in leave usable recorder credentials and recording unchanged
    - «Speichern» stays inactive while a field holds the value in effect, on the pages of the parts and in the settings dialog
    - a help text can link the setting it names: the link leads to the row of that setting on the page of the same part, marks it and puts the focus into its field; a setting the installation does not offer stands without a link
    - an environment variable sets `SESSION_IDLE_TIMEOUT` and `SESSION_MAX_AGE` down to 1s, the settings dialog keeps 1m; the expiry tests set the idle timeout to a few seconds and repeat a request until the service answers with the expiry, where they waited 95s on the clock
    - the project is licensed under GPL-3.0-or-later: the full text stands in `LICENSE`, and `package.json` and every crate (through `[workspace.package]`) name the licence
    - detail pass of the design: values of a tile row and axes of a chart row on one line, numbers of the value column aligned with the digits of their field, on a phone every page table stacks its rows and the charts fit their card, the change log wraps a time span inside its cell, the operating settings stand in groups side by side as far as the width allows, disabled buttons read as disabled, «Einstellungen öffnen» looks like the buttons beside it
    - Room temperature provides separate heating and cooling room temperature setpoint corrections for each circuit in use, with 0.5K steps from −5 to +5K, write validation and read-back; the change log records the setting change and user when a database is configured
    - Overview shows each circuit's current operating status, operating mode status and heating room temperature setpoint correction, with status help and links to the circuit and Room temperature
    - the navigation marks the current page and folds into a menu on narrow screens; every destination remains available
    - System groups all heat pump model links in expandable sections
    - datapoint tables use consistent columns, right-aligned numbers and a separate unit column; numeric editors accept both minus signs and a decimal point or comma
    - confirmation, validation errors and write results appear in a popover at Save, with keyboard cancellation and focus return
    - information buttons open 83 original explanations in German, French, Italian and English, including documented model limits and chart relationships
    - a successful write's actual read-back becomes the last known device answer, including a differing read-back; a later failed read preserves it, its timestamp and an age that follows the clock
    - a non-ASCII or non-hex certificate fingerprint is rejected with a settings error; a multibyte character can no longer panic the parser
    - Errors lists failed datapoint reads with their cause and time; a successful read removes the entry, and unsupported status 416 datapoints have no component-page row
    - a failed connection setup, including DNS lookup, is retried once after 500ms; an established connection that drops does not repeat a write
    - startup addresses omit userinfo, query and fragment; rejected URL settings use fixed reasons, and device errors and retry warnings omit the request URL while retaining the cause
    - the check of the SmartGuard certificate is optional: without `SMARTGUARD_CERT_SHA256` the service starts, trusts every certificate and says so once in the log; with it, only the certificate with that fingerprint is accepted
    - the CA option is gone: `SMARTGUARD_CA_FILE` and `SMARTGUARD_TLS_NAME` have no effect any more, and the log names each one that is still set
    - remove the unused `x509-parser` dependency and its unused transitive packages
    - `SMARTGUARD_URL` accepts `http://` and `https://`; `SMARTGUARD_CERT_SHA256` has no effect over `http://`, and the log says so
    - `npm start` starts MariaDB and opens the history database independently of recording credentials; the first successful SmartGuard sign-in supplies the recorder unless its secret-file login is configured
    - the recorder password is encrypted in the database, with its key in the separate data volume; restart resumes with the stored credentials, a refused stored login pauses until the next successful sign-in, and authorized users can clear it in settings
    - database configuration uses the existing family names `MYSQL_*` or `POSTGRES_*`; the former database URL variables and direct SmartGuard username/password variables prevent startup with migration instructions
    - `npm start` publishes the interface on port 8467 (before 8080), and the start log names the address to open and whether the history is recorded, with the reason when it is not
    - after a failed login the form keeps the typed username and password
    - the interface speaks French (Switzerland) and Italian (Switzerland) beside German and English, chosen in the selector or from the language of the browser
    - unavailable datapoints have no tile or state-timeline row; permanent refusals other than status 416 retain an unavailable row with details
    - the Smart Grid status reads in words, and the utility lock shows «Deaktiviert» without a note
    - the state timeline starts every bar at its first value, names its rows in full, shows a time axis and a table with a header row; text in the bars and muted text reach a contrast of 4.5:1; axis ticks no longer repeat
- 2026-11-30 **1.0.3**
    - when the SmartGuard no longer accepts the login of a session, the login page always names that reason, «Der SmartGuard nimmt die Anmeldung dieser Sitzung nicht mehr an», and no longer «Bitte melden Sie sich an» when a page was reading in several requests at that moment
- 2026-11-30 **1.0.2**
    - the build uses `sha2` 0.11.1 again: its maintainers withdrew 0.11.2 from crates.io on 2026-11-30, and the dependency audit of the build refuses a withdrawn version, so no image was built
- 2026-11-30 **1.0.1**
    - «Änderungen»: every change of a setting with time, old and new value and the user; a write through this interface is logged with its user, also when the device reports another value or its read-back fails, a change on the device or in another app as «extern» after the next read of the settings (`SETTINGS_INTERVAL`, default 15 minutes) or right before the next write of that setting
    - the page of a part shows under every writable field when it last changed and by whom, with a link to its history
    - settings dialog on the system page for the intervals, the retentions, the most points per curve, the timing toward the SmartGuard and the session timeouts; its values take precedence over the variables and apply without a restart, `SETTINGS_DIALOG=false` switches it off, `OIDC_ADMIN_GROUP` names who may change it with OpenID Connect; every operating setting stays within bounds that keep the service usable, from the dialog and from its variable
    - a variable outside the bounds of its setting now stops the start with its reason, for example `SMARTGUARD_TIMEOUT=500ms` («is below its minimum 1s») or `SESSION_IDLE_TIMEOUT=30s`; a stored value of the dialog that no longer fits the variables is left out with a warning in the log
    - every retention defaults to without limit: `RECORDER_RAW_RETENTION` (before 30 days), `RECORDER_AGGREGATE_RETENTION` (before 10 years) and the new `CHANGES_RETENTION`
    - the timeout message names whole seconds («3 Sekunden», before «3.0 Sekunden»)
    - the login page names the expiry of a session also after the server took it out of memory
    - below a base path the page answers at the prefix itself, so the start page and the return from an OpenID Connect sign-in work
    - «Anmelden» with OpenID Connect leads to the identity provider
    - the note of an unusual value stands below the value of its tile in small type
    - the crosshair of a graph and its tooltip stay while the pointer stays, also when new values arrive
    - a read the browser loses in the network, for example when its network changes, is sent once more instead of showing «Diese Oberfläche antwortet zurzeit nicht»
    - screenshots in the README
- 2026-11-29 **1.0.0**
    - log in with the SmartGuard login; sessions end on logout, after the idle and absolute timeouts, and when the SmartGuard refuses the login
    - read every datapoint of the manufacturer document on one page per part of the installation, with unit, range and a clear state for every unusual answer
    - write every writable datapoint with a field that fits its type, after validation and confirmation, with read-back
    - system page with identity, versions and the configuration of every part, parts not in use listed apart, every heat pump model reachable
    - overview with current faults, live tiles and graphs of temperatures, power and coefficient of performance, compressor running hours and cycles per day, heating curve and operating states
    - history in PostgreSQL, MariaDB or MySQL with every sample for 30 days and 15-minute averages for 10 years; without a database the graphs show the values since the page opened
    - messages that tell an unreachable device, a timeout, a certificate that does not match, a refused login and a refused value apart
    - German and English
    - sign-in through OpenID Connect (Authentik) as an alternative to the SmartGuard login, with an optional group check and logout at the identity provider
    - runs below a path prefix such as `/meiertobler/`, and over plain HTTP with a session cookie without `Secure` where the operator chooses it
    - the database password can come from a secret of its own
