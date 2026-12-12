# TODO

## Open work

- 2026-12-11 · Marc · Open. Add «Summe berechnen» to reading and pie cards when the selected numeric values use one unit. Group «1. Wert», «Summe» and «Titel» under «Grosser Wert». Verify the saved setting, the caption and its placement on both card types.

- 2026-12-11 · Marc · Open. Rename datapoints and series directly in the overview, legends, tables and device pages. Use the name throughout the profile and restore its default when cleared. Use «Betriebsmodus» and «Normal» for the operating mode status.

- 2026-12-11 · Marc · Open. Hide uninstalled sensors in unit tables. Show a warning or error dot with the exact reading error in a popup and remove the generic sentence about missing sensors.

- 2026-12-11 · Marc · Open. Give active and absent installation parts separate System cards. Write «Nicht vorhanden» for status 416 and remove the redundant heat-pump subsystem line.

- 2026-12-11 · Marc · Open. Offer an «Energieverbrauch» card with the same choices as «Energiekosten». Offer the amounts in each rate for both series types. In a pie, «1. Wert» places the first selected value above the legend to the right of the drawing.

- 2026-12-11 · Marc · Open. Start the dashboard directly on OIDC-only installations. Keep Overview, Temperature adjustment, plant components and Energy costs in the main navigation. Display the components as individual links when they fit. Move Changes, Errors and System into the profile menu, which contains the single Settings link. Use an icon and visible text for every menu item, including chart and card menus. Verify the served revision and the release pipeline.
- 2026-12-11 · Marc · Open. Edit the energy and cost cards through the same series picker and display modes as the other overview cards. Include Warmwasser in the cost card when the energy report has a value for it. Verify changes against actual energy report data.
- 2026-12-11 · Marc · Open. Verify that switching the first source in the editor changes the large value and its caption and survives reload.

- 2026-12-11 · Marc · Open. Verify that charts, tooltips, tables and export present one amount per energy source and period. Report why 2.68 kWh were unattributed in the installation export and verify the allocation for the intervals where the recordings establish a consumer.

- 2026-12-11 · Marc · Open. Select time or the first series as the X axis. Keep existing comparison axes when opening the editor. Draw every recorded binary or categorical series with a track on the time axis, including constant states and intervals with gaps.

- Check the current release's native amd64 and arm64 results and its published multi-architecture image in the [release workflow](.github/workflows/docker.yml).
- Marc reviews the Meier-Tobler interface on his installation, including the overview, chart settings and phone layout. After his acceptance, apply the shared `ui-kit` design to `vistapool-ui`.
- The development/coder deployment has a separate manual step to connect its Prometheus service to the protected metrics endpoint. The [monitoring guide](README.md#monitoring) describes the port and bearer token.

## Verified for 1.0.4

- The System export reports preparation and transfer progress. Chromium and Firefox tests cover returning to a running job, a second tab, a blocked automatic download and manual retrieval. The [export guide](README.md#system) lists the four data selections and the JSON and ZIP formats.
- Chromium and Firefox confirmed that the heating editor displays the device's reply alongside the audit warning on installations without a database. Tests on PostgreSQL, MariaDB and MySQL cover the signed-in device user, the single sign-on identity, externally detected changes and the warning after a database write fails.
- Energy costs list the actual circuits, hot water and immersion heaters. Several active circuits retain a shared amount. The calculation distinguishes a missing allocation from measured zero consumption. Tests on all three databases compared energy calculated from change-only storage with the same readings stored at every sample.
- The [user guide](README.md) includes release screenshots of the overview, phone layout, chart settings, tariff editor and export. The [change log](CHANGELOG.md) lists the remaining changes delivered in this release.
