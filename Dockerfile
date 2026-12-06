# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY schema ./schema
COPY fixtures/tools-schema.json ./fixtures/tools-schema.json
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked && install -Dm755 target/release/skillrouter /out/skillrouter

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir /data && chown 65534:65534 /data
COPY --from=build /out/skillrouter /usr/local/bin/skillrouter
ENV XDG_DATA_HOME=/data SKILLROUTER_DB=/data/index.db SKILLROUTER_LEGACY_STORE=/data/skillrouter.db SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH=/data/evidence.db SKILLROUTER_MCP_ADDR=0.0.0.0:8081 SKILLROUTER_DASHBOARD_ADDR=0.0.0.0:7788
USER 65534:65534
EXPOSE 8081 7788
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/7788; printf 'GET /api/v1/health HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' >&3; read -r line <&3; [[ $line == *' 200 '* ]]"]
ENTRYPOINT ["/usr/bin/tini","--"]
CMD ["skillrouter","serve"]
