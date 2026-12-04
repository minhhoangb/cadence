# Cadence Telegram relay

Single owner, single active desktop writer. Rust/axum + one SQLite database on a local persistent volume. The relay receives messages and durably queues immutable commands; only the desktop owns the Finance ledger. The pure Rust `finance-input` crate is the shared parser/DTO/rules boundary. The bot has no trading or bank credentials.

Run credential-free tests with `cargo test --locked --manifest-path services/cadence-telegram/Cargo.toml`. Deployment templates are **review material**, not a running bot. No host, bot token or QA account has been supplied. Do not register a webhook, buy hosting or run production services without a separate explicit request.

See [operations](../../docs/TELEGRAM_OPERATIONS.md), [provider evidence](../../docs/FINANCE_PROVIDERS.md) and [API](../../docs/FINANCE_API.md).

Required secret-file variables: `TELEGRAM_BOT_TOKEN_FILE`, `TELEGRAM_WEBHOOK_SECRET_FILE`, `RELAY_BOOTSTRAP_FILE`, `RELAY_RECOVERY_EPOCH_FILE`. Use distinct random values of at least32 characters, a short bootstrap expiry in `RELAY_BOOTSTRAP_EXPIRES`, and a public username in `TELEGRAM_BOT_USERNAME`. Secrets are not command-line arguments. Never bake them into an image or put them in a URL. Bot API itself requires a token path; the sender never logs request URLs or HTTP errors.

The default listener is loopback; container Compose exposes only Caddy80/443. Never proxy the desktop Agent port. One replica only; SQLite must not be shared over NFS or an ephemeral volume. Configure encrypted volume/backup storage and a separate off-host monitor before live operation.
