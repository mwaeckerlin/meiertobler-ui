# The vendor publishes release tags and no latest tag; 2026.8.4 is the release the cluster runs.
ARG AUTHENTIK_TAG=2026.8.4
FROM ghcr.io/goauthentik/server:${AUTHENTIK_TAG}
COPY --chown=1000:1000 blueprints /blueprints/custom
USER 1000:1000
