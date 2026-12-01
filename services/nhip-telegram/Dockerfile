FROM rust:1.94-bookworm AS build
WORKDIR /app
COPY crates/finance-input crates/finance-input
COPY services/nhip-telegram services/nhip-telegram
RUN cargo build --locked --release --manifest-path services/nhip-telegram/Cargo.toml
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* && useradd --uid 10001 --create-home relay && mkdir /data && chown relay:relay /data
COPY --from=build /app/services/nhip-telegram/target/release/nhip-telegram /usr/local/bin/relay
COPY --from=build /app/services/nhip-telegram/target/release/relay-backup /usr/local/bin/relay-backup
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8787
ENTRYPOINT ["relay"]
