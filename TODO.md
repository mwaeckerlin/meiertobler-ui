# TODO

## Open work

- Confirm that the native amd64 and arm64 workflows for release 1.0.4 pass and that the published image manifest contains the tested image for each architecture. The [release workflow](.github/workflows/docker.yml) records the test and publication results.
- Identify what circuits 50 and 60 serve using the hydraulic diagram or the installer's circuit labels. If separate heat meters are installed, compare the heat delivered by each circuit over the same period. The available recordings contain operating states and temperatures and lack a flow measurement for either circuit. The [energy guide](README.md#energy-costs) explains how shared electricity consumption appears.
- Marc reviews the Meier-Tobler interface on his installation, including the overview, chart settings and phone layout. After his acceptance, apply the shared `ui-kit` design to `vistapool-ui`.
- The development/coder deployment has a separate manual step to connect its Prometheus service to the protected metrics endpoint. The [monitoring guide](README.md#monitoring) describes the port and bearer token.

## Verified for 1.0.4

- The System export reports preparation and transfer progress. Chromium and Firefox tests cover returning to a running job, a second tab, a blocked automatic download and manual retrieval. The [export guide](README.md#system) lists the four data selections and the JSON and ZIP formats.
- Chromium and Firefox confirmed that the heating editor displays the device's reply alongside the audit warning on installations without a database. Tests on PostgreSQL, MariaDB and MySQL cover the signed-in device user, the single sign-on identity, externally detected changes and the warning after a database write fails.
- Energy costs list the actual circuits, hot water and immersion heaters. Several active circuits retain a shared amount. The calculation distinguishes a missing allocation from measured zero consumption. Tests on all three databases compared energy calculated from change-only storage with the same readings stored at every sample.
- The [user guide](README.md) includes release screenshots of the overview, phone layout, chart settings, tariff editor and export. The [change log](CHANGELOG.md) lists the remaining changes delivered in this release.
