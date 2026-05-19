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

🚧 Pre-implementation. Architecture is being defined in `docs/designs/`.

## Documentation

- [`docs/designs/`](docs/designs/) — design documents (DES-XXX)
- [`docs/adr/`](docs/adr/) — architecture decision records (ADR-XXX)

Start here: [`docs/designs/DES-001-foundational-architecture.md`](docs/designs/DES-001-foundational-architecture.md)
