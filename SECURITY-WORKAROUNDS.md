# Security workarounds

## paste

SECURITY-WORKAROUND: RUSTSEC-2024-0436, paste 1.0.15, reviewed 2026-11-29, next review 2026-12-29.

`paste` is unmaintained and has no successor release under its name. Leptos 0.8 (`either_of`, `leptos`, `reactive_graph`, `reactive_stores`, `tachys`) uses it as a macro at compile time; no code of it runs in the service or the browser. `vendor/paste` is `pastey` 0.2.3, the maintained fork that declares itself a drop-in replacement, under the package and library name `paste` and the version `1.0.15+pastey.0.2.3`; nothing else is changed. `Cargo.toml` puts it in place of the registry crate with `[patch.crates-io]`.

Remove the vendored copy and its patch when the Leptos release the project uses no longer depends on `paste`. The documentation test fails after the review date until this workaround has been checked again.

Source: https://rustsec.org/advisories/RUSTSEC-2024-0436
