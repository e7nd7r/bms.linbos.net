# bms.linbos.net

**Biodiversity Management System** — the unified, graph-backed platform for the LINBOS / Cerambícidos
biological species catalog.

This repository is a greenfield rewrite that replaces the legacy stack:

| Legacy | Stack | Replaced by |
|---|---|---|
| `linbos-catalog-frontend` | Django 1.8 + AngularJS + MySQL | Rust API + new public catalog |
| `catalog-admin-app` | Yii 1.1 / PHP + MySQL | Rust API + new admin UI |
| `linbos-cms` | WordPress ×2 + Docker/infra | (out of scope for now) |

Core change: the relational `catalogo_linbos` schema (taxonomy tree + synonym graph +
polymorphic citation links) is migrated to a **self-hosted Neo4j Community Edition**
property graph, served by a **Rust** backend (axum + async-graphql, with targeted REST
endpoints for media/ops).

## Status

🏗️ **Phase A — Scaffold** (`[EPIC001-F1]`). Cargo workspace + `serve|migrate`
CLI stubs in place; no domain logic yet. Build roadmap A→E in DES-001 §Build.

## Workspace layout

Pragmatic layered modular monolith (DES-001) — one crate per bounded context,
one-way dependency `entomology → core`; `app` is the thin front door.

```
crates/
  core/         bms-core        generic context (taxonomy, people, projects, media, …)
  entomology/   bms-entomology  extension context (specimens, collections, determinations)
  app/          bms-app (bin: bms)  CLI front door: `serve` (API) + `migrate` (ETL)
```

Each context crate uses the same intent folders:
`domain/ repositories/ infra/ actions/ api/{graphql,rest}`.

## Development

Prerequisites: Rust (stable, see `rust-toolchain.toml`), Docker + Compose.

```bash
cp .env.example .env          # local dev config (gitignored)
docker compose up -d          # Neo4j CE (7474/7687) + MinIO (9000/9001)

cargo build --workspace       # builds green; no domain logic in Phase A
cargo run -p bms-app -- serve     # no-op stub (API arrives Phase C)
cargo run -p bms-app -- migrate   # no-op stub (ETL arrives Phase B)

cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

CI (`.github/workflows/ci.yml`) runs fmt + clippy + build + test on every PR.
`main` is branch-protected — all changes flow through pull requests.

## Documentation

- [`docs/designs/`](docs/designs/) — design documents (DES-XXX)
- [`docs/adr/`](docs/adr/) — architecture decision records (ADR-XXX)

Start here: [`docs/designs/DES-001-foundational-architecture.md`](docs/designs/DES-001-foundational-architecture.md)
