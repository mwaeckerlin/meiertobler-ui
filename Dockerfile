ARG BUILD_BASE=mwaeckerlin/very-base
ARG RUNTIME_BASE=mwaeckerlin/scratch
FROM ${BUILD_BASE} AS tools
RUN $PKG_INSTALL rust cargo rust-wasm gcc g++ musl-dev pkgconf
WORKDIR /app
RUN $ALLOW_BUILD /app
USER coder
RUN test "$(id -u coder)" = 101 && test "$(id -g coder)" = 1001
ENV CARGO_BUILD_JOBS=2

FROM tools AS lockfile
COPY --chown=coder:coder Cargo.toml ./
COPY --chown=coder:coder vendor vendor
COPY --chown=coder:coder crates crates
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 cargo generate-lockfile

FROM scratch AS lock
COPY --from=lockfile /app/Cargo.lock /Cargo.lock

# Docker can hand a cached copy of the sources with older times to a RUN, while the target
# cache already holds a newer build of other sources; every build step therefore touches the
# sources first, so cargo never takes a stale artefact for a current one.
FROM tools AS wasm-tools
COPY --chown=coder:coder Cargo.lock ./
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 WBG="$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;}' Cargo.lock)" && test -n "$WBG" && cargo install wasm-bindgen-cli --version "$WBG" --locked --root /home/coder/tools

FROM wasm-tools AS build
COPY --chown=coder:coder Cargo.toml ./
COPY --chown=coder:coder vendor vendor
COPY --chown=coder:coder crates crates
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 --mount=type=cache,target=/app/target,uid=101,gid=1001 find crates -type f -exec touch {} + && cargo build --locked --release -p frontend --target wasm32-unknown-unknown && /home/coder/tools/bin/wasm-bindgen --target web --no-typescript --remove-name-section --out-dir crates/server/web/pkg target/wasm32-unknown-unknown/release/frontend.wasm
RUN cp crates/frontend/static/* crates/ui-kit/ui-kit.css crates/server/web/
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 --mount=type=cache,target=/app/target,uid=101,gid=1001 find crates -type f -exec touch {} + && TARGET="$(rustc -vV | sed -n 's/host: //p')" && RUSTFLAGS="-C target-feature=+crt-static" cargo build --locked --release --target "$TARGET" -p meiertobler-ui -p smartguard-fake && cp "target/$TARGET/release/meiertobler-ui" "target/$TARGET/release/smartguard-fake" /app/
RUN mkdir /app/trust /app/data

FROM tools AS test
COPY --chown=coder:coder Cargo.toml Cargo.lock ./
COPY --chown=coder:coder vendor vendor
COPY --chown=coder:coder crates crates
RUN mkdir -p crates/server/web && cp crates/frontend/static/* crates/ui-kit/ui-kit.css crates/server/web/
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 --mount=type=cache,target=/app/target,uid=101,gid=1001 find crates -type f -exec touch {} + && cargo check --locked -p frontend -p ui-kit --target wasm32-unknown-unknown
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 --mount=type=cache,target=/app/target,uid=101,gid=1001 find crates -type f -exec touch {} + && cargo test --locked --no-fail-fast -p catalogue -p i18n -p ui-kit -p live-server -p frontend -p smartguard-fake; first=$?; cargo test --locked --no-fail-fast -p meiertobler-ui --lib --bins --test proxy --test start --test metrics; second=$?; cargo test --locked -p meiertobler-ui --features test-support --test store --no-run; third=$?; test "$first" = 0 && test "$second" = 0 && test "$third" = 0

FROM build AS store-build
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/home/coder/.cargo/git,uid=101,gid=1001 --mount=type=cache,target=/app/target,uid=101,gid=1001 find crates -type f -exec touch {} + && TARGET="$(rustc -vV | sed -n 's/host: //p')" && RUSTFLAGS="-C target-feature=+crt-static" cargo test --locked --no-run --target "$TARGET" -p meiertobler-ui --features test-support --test store --message-format=json > /app/store-build.json && cp "$(sed -n 's/.*"executable":"\([^"]*\/store-[^"]*\)".*/\1/p' /app/store-build.json | tail -n 1)" /app/store-tests

FROM tools AS audit
# Package installation stays in this build-only stage; application stages keep their existing tools.
USER root
RUN $PKG_INSTALL python3
USER coder
ENV PATH="${PATH}:/home/coder/tools/bin" CARGO_TARGET_DIR="/app/audit-target"
COPY --chown=coder:coder audit-tool.py ./
RUN --mount=type=cache,target=/home/coder/.cargo/registry,uid=101,gid=1001 --mount=type=cache,target=/app/audit-target,uid=101,gid=1001 python3 audit-tool.py --root /home/coder/tools
COPY --chown=coder:coder Cargo.lock ./
ARG AUDIT_RUN=unset
RUN echo "audit run $AUDIT_RUN" && /home/coder/tools/bin/cargo-audit audit --deny warnings --file Cargo.lock

FROM ${RUNTIME_BASE} AS store-tests
ENV CONTAINERNAME="meiertobler-ui-store-tests"
COPY --from=store-build /app/store-tests /usr/bin/store-tests
ENTRYPOINT ["/usr/bin/store-tests", "--test-threads=1"]

FROM ${RUNTIME_BASE} AS fake
ENV CONTAINERNAME="smartguard-fake"
COPY --from=build --chown=somebody:somebody /app/trust /trust
COPY --from=build /app/smartguard-fake /usr/bin/smartguard-fake
EXPOSE 8443 8081
ENTRYPOINT ["/usr/bin/smartguard-fake"]

FROM ${RUNTIME_BASE}
ENV CONTAINERNAME="meiertobler-ui" RUST_LOG="info"
EXPOSE 8080
# Private export files and the key for the recorder login use this writable volume.
COPY --from=build --chown=somebody:somebody /app/data /data
VOLUME ["/data"]
COPY --from=build /app/meiertobler-ui /usr/bin/meiertobler-ui
ENTRYPOINT ["/usr/bin/meiertobler-ui"]
