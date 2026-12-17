# syntax=docker/dockerfile:1.7
# Multi-arch (linux/amd64, linux/arm64) pure-Rust static musl OCI image for zetik-relay.
# Build context: repository root.
# Example:
#   docker buildx build --platform linux/amd64,linux/arm64 \
#     -f docker/zetik-relay/Dockerfile -t ghcr.io/zetik-hq/zetik-relay:1.0.0 .

ARG RUST_VERSION=1

FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-alpine3.21 AS builder
ARG BUILDARCH
ARG TARGETARCH
WORKDIR /src

RUN apk add --no-cache musl-dev

COPY Cargo.toml Cargo.lock LICENSE ./
COPY crates ./crates
COPY relay ./relay

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    set -eu; \
    case "${TARGETARCH}" in \
      amd64) RUST_TARGET="x86_64-unknown-linux-musl" ;; \
      arm64) RUST_TARGET="aarch64-unknown-linux-musl" ;; \
      *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 2 ;; \
    esac; \
    rustup target add "${RUST_TARGET}"; \
    if [ "${TARGETARCH}" != "${BUILDARCH}" ]; then \
      LINKER_FLAGS="-C linker=rust-lld"; \
    else \
      LINKER_FLAGS=""; \
    fi; \
    RUSTFLAGS="-C target-feature=+crt-static ${LINKER_FLAGS}" \
      cargo build --release --locked --target "${RUST_TARGET}" -p zetik-relay --bin zetik-relay; \
    mkdir -p /out /out/tmp; \
    install -m 0755 "target/${RUST_TARGET}/release/zetik-relay" /out/zetik-relay; \
    install -m 0644 LICENSE /out/LICENSE; \
    chmod 1777 /out/tmp

FROM scratch

LABEL org.opencontainers.image.title="zetik-relay" \
      org.opencontainers.image.description="Zetik Community stateless blind HTTPS 443 relay (static pure-Rust musl)" \
      org.opencontainers.image.vendor="Zetik" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.source="https://github.com/zetik-hq/zetik"

COPY --from=builder --chown=65532:65532 /out/zetik-relay /usr/local/bin/zetik-relay
COPY --from=builder --chown=65532:65532 /out/LICENSE /usr/share/licenses/zetik/LICENSE
COPY --from=builder --chown=65532:65532 /out/tmp /tmp

USER 65532:65532
EXPOSE 8443
ENTRYPOINT ["/usr/local/bin/zetik-relay"]
