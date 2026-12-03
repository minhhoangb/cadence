# Cadence

A personal workspace for planning, notes, and finances. Built for Windows with Rust, Tauri 2, and plain HTML, CSS, and JavaScript.

- **Planner & Projects:** weekly timelines, monthly calendars, checklists, and task scheduling.
- **Quick Notes & Notebook:** capture ideas, write, track goals, and organize links.
- **Finance:** cash flow, budgets, investments, debts, real income, reports, and import/export with SQLite backup and restore.
- **Archive:** review previous weeks and completed work.

Cadence runs in the system tray. Press **Ctrl+Shift+Space** to toggle the window; use **Quit** in the tray menu to exit.

Finance includes CoinGecko/Frankfurter price adapters, an opt-in native worker, and a durable Telegram relay service. Public provider access and isolated fixtures have been checked; authenticated provider keys and actual Telegram delivery, pairing, 23:00 learning, hosting/TLS and offsite operations still require separate live verification. Relax remains planned.

## Development

Use Node.js 24+, Rust stable, the MSVC build tools and Windows SDK, and WebView2.

```powershell
npm ci
npm run dev
```

Frontend-only preview (native Finance features require the desktop app):

```powershell
node tools/serve.mjs
```

## Build and test

```powershell
npm test
cargo test --offline --manifest-path src-tauri/Cargo.toml
cargo test --offline --manifest-path crates/finance-input/Cargo.toml
cargo test --offline --manifest-path services/nhip-telegram/Cargo.toml
npm run build -- --debug --no-bundle
npm run build -- --no-bundle
npm run build
```

Finance lists use pages of at most 100 rows. Reports keep their complete source history; detail tables paginate and CSV/JSON/print exports yield during generation. Native report/full-archive operations may take longer on large histories. Full-report UI requests allow up to 120 seconds without automatic retry; the Agent transport retains its bounded response size.

The release executable is `src-tauri/target/release/cadence.exe`. The Windows installer is generated in `src-tauri/target/release/bundle/nsis/`.

## Agent CLI

```powershell
npm run agent -- help
npm run agent -- help --method tasks.update
node tools/nhip-agent.cjs help --method finance.cashflow.create
```

The CLI manages tasks, projects, Quick Notes, and allowlisted Finance business operations. Use `help --method METHOD` for required parameters and types, then a filtered list and `get` before changing an item. Workspace updates use their own latest `--ifRevision`.

Every Finance mutation requires the native `--expectedDatabaseEpoch`, numeric `--ifRevision`, and a stable `--requestId`. Money, quantities and FX stay exact strings; use `--input` for nested or multiline UTF-8 JSON. After an unknown write outcome, look up `finance.requests.get` with the original epoch and ID before an explicit unchanged retry; `--summary true` confirms oversized receipts. The CLI never mints a replacement ID or rebases guards. Secrets, connection configuration, restore, raw SQL and filesystem import/export are excluded. The transport remains authenticated loopback TCP; the desktop worker does not depend on an open WebView.

## Compatibility

Previously named **Nhịp**. The app identifier `com.personal.oceanworkspace`, storage keys, Finance archive format identifiers, and the existing `tools/nhip-agent.cjs` command and `NHIP_*` environment variables remain unchanged to preserve existing data and integrations.
