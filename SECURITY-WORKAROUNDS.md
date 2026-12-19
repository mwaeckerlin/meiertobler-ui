# Security workarounds

## paste

SECURITY-WORKAROUND: RUSTSEC-2024-0436, paste 1.0.15, reviewed 2026-11-29, next review 2026-12-29.

The upstream `paste` crate is unmaintained. The [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2024-0436) lists no patched release and names `pastey` as a possible replacement. Leptos 0.8 requires the macro through `either_of`, `leptos`, `reactive_graph`, `reactive_stores` and `tachys`. The compiler expands the macro while building the application.

## Local replacement

The [`paste` replacement in `lib-rust`](https://github.com/mwaeckerlin/lib-rust/tree/v0.1.9/vendor/paste) contains the `pastey` 0.2.3 fork, adapted to use the package and library name `paste` and the version `1.0.15+pastey.0.2.3`. The root `Cargo.toml` selects it with `[patch.crates-io]`.

## Removal and review

Remove the application's patch when the Leptos version used by the project no longer depends on `paste`. The documentation check rejects an overdue review date, so the workaround must be reviewed again by 2026-12-29.

The root `Cargo.toml` names the replacement and `Cargo.lock` records its revision.

## cargo-audit build dependency

SECURITY-WORKAROUND: upstream pin-project-lite issue 100, reviewed 2026-12-04, next review 2027-01-03.

The published cargo-audit 0.23.0 archive locks pin-project-lite 0.2.17. The [maintainer's changelog](https://github.com/taiki-e/pin-project-lite/blob/main/CHANGELOG.md) and [issue 100](https://github.com/taiki-e/pin-project-lite/issues/100) identify a Drop-guarantee violation and macro-check defects fixed in 0.2.19; the earlier releases were withdrawn. The application's own lockfile already selects 0.2.19. This workaround changes the audit tool's build dependency. It makes no claim that the audit tool exercises the faulty macro combinations.

`audit-tool.py` selects the current stable cargo-audit release from crates.io, verifies its published archive SHA256 and copies the sources into a private build directory. If its pin-project-lite is older than the first fixed release, Cargo resolves a compatible current version of that package. The installer rejects every unrelated lock change and retains the locked installation. It logs the exact tool version, archive URL/checksum and before/after lock hashes. The original project lockfile remains the audit target.

A newly published cargo-audit with a fixed lock, or without pin-project-lite, uses its original dependencies without an update. Remove the temporary lock-repair branch once the published tool no longer needs it. The installer refuses a still-required repair after 2027-01-03 until its security review is updated.

The WebAssembly build also reports the withdrawn 0.2.17 dependency when Cargo installs the upstream locked release of `wasm-bindgen-cli` 0.2.130. The CLI runs in the build stage and must match the application's `wasm-bindgen` version. The final container contains the compiled service and frontend. The CLI's lockfile is separate from the application lockfile checked by `cargo audit`.
