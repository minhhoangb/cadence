FROM rust:1.94-bookworm AS build
WORKDIR /app
COPY crates/finance-input crates/finance-input
COPY services/cadence-telegram services/cadence-telegram
RUN cargo build --locked --release --manifest-path services/cadence-telegram/Cargo.toml
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* && useradd --uid 10001 --create-home relay && mkdir /data && chown relay:relay /data
COPY --from=build /app/services/cadence-telegram/target/release/cadence-telegram /usr/local/bin/relay
COPY --from=build /app/services/cadence-telegram/target/release/relay-backup /usr/local/bin/relay-backup
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8787
ENTRYPOINT ["relay"]
