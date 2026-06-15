---
title: "DES-007: Authentication & Authorization"
date: 2026-05-22
status: draft
iteration: 1
author: Esteban Dorador
tags: [design, bms, auth, identity, oidc, workos, local-password, providers, rbac, user, phase-c, epic002, f2]
priority: high
related_adrs: []
related_designs: [DES-001, DES-002, DES-004]
supersedes: [DES-006]
changelog:
  - 2026-05-22 (v1): Initial draft. **Consolidates DES-006 (Identity
    Providers) + DES-004 §14 (`:User`, roles, capability matrix,
    audit-by-stamp, user-management GraphQL) into a single coherent
    design for EPIC002-F2.** DES-006 is preserved with a "superseded by
    DES-007" header note for audit trail; DES-004 §14 collapses to a
    pointer back here. Two-layer model made explicit: **authentication**
    (an `IdentityProvider` registry, two transports, JWT-issuer dispatch)
    answers "who is this caller"; **authorization** (a `:User` node,
    three roles, capability matrix, audit-by-stamp) answers "what may
    they do". Two concrete providers in v1: local username/password
    (`:LocalCredential` + Argon2id + BMS-signed session JWT) and
    WorkOS (JWKS verification). Adding-a-new-provider checklist
    preserved so future SAML / Auth0 / Google Workspace / etc. work
    cleanly. `:User` join key is the composite `(providerId, subject)`.
    No semantic changes to DES-006 or DES-004 §14; this is reorganisation.
---

# DES-007: Authentication & Authorization

> **History:** DES-007 supersedes [DES-006 — Identity Providers](DES-006-identity-providers.md)
> and replaces the auth content that used to live in DES-004 §14.
> DES-006 is preserved (with a header pointer to here) for audit trail.
> No design decisions changed in the merge.

## Overview

The BMS backend needs to answer two distinct questions on every
authenticated request:

1. **Who is this caller?** — Authentication. Owned by an
   `IdentityProvider` abstraction with a registry that lets multiple
   providers (local username/password, WorkOS, future SAML/Auth0/etc.)
   coexist behind a uniform `verify_bearer(token)` /
   `verify_password(u, p)` surface.
2. **What may this caller do?** — Authorization. Owned by a `:User`
   node in `bms-core` keyed on the composite `(providerId, subject)`
   produced by whichever provider authenticated the request. The
   `:User` carries a flat three-role model: `VIEWER` (read), `EDITOR`
   (read + domain mutations), `ADMIN` (+ user management).

Keeping the two concerns explicit means a provider implementation
doesn't need to know about roles, and the role model doesn't need to
know how the subject was authenticated. Adding a third provider
doesn't touch the authorization layer; adding a fourth role (unlikely
in v1) doesn't touch any provider.

Supersedes DES-001 §6, which originally chose "API-layer
authentication only, no `:User` nodes." The catalogue needs in-app
authorization, so v6 of DES-004 introduced `:User`; DES-007 makes the
full picture coherent in one place.

## Scope

- The two-layer model: when authentication runs, when authorization
  runs, and how they hand off.
- The `IdentityProvider` trait and the registry that composes
  providers at startup.
- HTTP-level entry points: `POST /v1/auth/login` (password / non-bearer
  flows), `Authorization: Bearer <token>` (any provider that issues a
  token), `GET /v1/auth/local/jwks` (local provider's public-key
  endpoint).
- The `:User` node — shape, constraints, lifecycle, audit semantics.
- Three-role capability matrix.
- User-management GraphQL surface (`Query.me`, `Query.users`,
  `Mutation.createUser` / `updateUserRole` / `setUserStatus`,
  `Mutation.changePassword` / `setUserPassword`).
- Concrete provider implementations for v1: **Local** (always on) and
  **WorkOS** (opt-in).
- Adding a new provider — checklist for future SAML, Auth0, Google
  Workspace, etc.
- Explicit admin invitation of all users (no auto-provisioning).
- Bootstrap admin policy.

## Non-Goals

- **Per-record / per-field ACLs.** Authorization is the flat three-role
  model — `VIEWER`/`EDITOR`/`ADMIN` apply uniformly across the whole
  catalogue. No "user X may edit only family Y" granularity.
- **IdP-side user sync (SCIM, directory/group import).** The `:User`
  node is populated by BMS admins, not synced from the identity
  provider's directory. The IdP authenticates; it does not own role
  assignments.
- **Refresh tokens** in v1. Local-provider sessions are short-lived
  (1h); re-login on expiry. Add refresh-token rotation later if the UX
  becomes painful (Open Question 1).
- **Multi-factor authentication** on the local realm. WorkOS handles
  MFA upstream when its SSO connection requires it; BMS local does
  single-factor only.
- **Token revocation lists.** Server-side, we honour `exp`. There is
  no "log this token out everywhere now" button beyond disabling the
  `:User` (which takes effect on the next request).
- **Session storage.** All credentials we accept are stateless tokens
  (verifiable from the token alone + the provider's signing material).
  No server-side session table.
- **OAuth client/M2M flows.** A future DES doc will cover
  machine-to-machine if ETL services start hitting the API. v1 ETL
  paths run locally and bypass HTTP auth.
- **Self-service signup / auto-provisioning.** All users — local and
  federated — are created explicitly by an admin (`createUser`); a
  valid token for an uninvited subject is rejected, never auto-created.
- **Operation-level audit trail as a first-class feature.** Mutations
  stamp `updatedBy`/`updatedAt` ("Audit-by-stamp" below) so "who last
  changed this" is answerable, but a full append-only audit log /
  history view is a later concern.

## The two layers

```
┌───────────────────────────────────────────────────────────────┐
│ AUTHENTICATION  (who?)                                         │
│ ──────────────────────────────                                 │
│  Owned by:  IdentityProvider registry                          │
│  Returns:   AuthenticatedSubject { providerId, subject, ... }  │
│  v1 providers: Local, WorkOS                                   │
│  v1 transports: POST /v1/auth/login, Authorization: Bearer     │
└───────────────────────────────────────────────────────────────┘
                            │
                            │ (providerId, subject)
                            ▼
┌───────────────────────────────────────────────────────────────┐
│ AUTHORIZATION  (may?)                                          │
│ ──────────────────────────────                                 │
│  Owned by:  :User node (bms-core)                              │
│  Join key:  (providerId, subject) — composite unique           │
│  Carries:   role (VIEWER/EDITOR/ADMIN), status, displayName …  │
│  Enforced via: async-graphql field guards + REST middleware    │
└───────────────────────────────────────────────────────────────┘
```

Each layer evolves independently. A new provider doesn't touch
authorization. A new role (unlikely v1) doesn't touch any provider.

---

## Authentication

### The `IdentityProvider` trait

One trait. Two methods (one for bearer flows, one for password
flows). Every provider implements `verify_bearer`; only
password-style providers implement `verify_password`. Default impls
return `NotSupported`.

```rust
// crates/core/src/auth/provider.rs

#[async_trait]
pub trait IdentityProvider: Send + Sync + 'static {
    /// Stable provider id, used as the first half of the `:User`
    /// composite key. Examples: "local", "workos", "auth0-unam",
    /// "google-workspace".
    fn id(&self) -> &str;

    /// Verify a bearer token issued by this provider (or, for the
    /// local provider, by us on this provider's behalf). Validates
    /// signature, claims (iss, aud, exp, nbf), provider-specific
    /// assertions. Returns the normalised identity.
    async fn verify_bearer(&self, token: &str) -> Result<AuthenticatedSubject, AuthError>;

    /// Verify a username/password pair. Default: unsupported.
    /// Only `LocalProvider` (and any future password-style provider)
    /// overrides this.
    async fn verify_password(
        &self,
        _username: &str,
        _password: &str,
    ) -> Result<AuthenticatedSubject, AuthError> {
        Err(AuthError::NotSupported)
    }

    /// The JWT `iss` value(s) tokens from this provider will carry.
    /// Used by the bearer-routing middleware to dispatch incoming
    /// tokens to the right provider.
    fn issuers(&self) -> &[&str];
}

pub struct AuthenticatedSubject {
    /// Stable identifier inside this provider. For OIDC: the `sub`
    /// claim. For local: the username (immutable post-creation).
    pub subject: String,
    /// Optional profile claims the provider can supply. Informational
    /// only (e.g. to prefill an admin invite); never authoritative —
    /// the :User's own fields win once it exists.
    pub email_hint: Option<String>,
    pub display_name_hint: Option<String>,
}

#[derive(thiserror::Error, Debug)]
pub enum AuthError {
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("token expired")]
    TokenExpired,
    #[error("malformed token: {0}")]
    MalformedToken(String),
    #[error("unknown issuer")]
    UnknownIssuer,
    #[error("provider does not support this operation")]
    NotSupported,
    #[error("provider unavailable: {0}")]
    Unavailable(String),
}
```

The trait carries **no** notion of role. A provider's responsibility
ends when it has produced a verified `(providerId, subject)` pair.
Role lookup happens in the authorization layer (next section).

### Provider registry

The app composes a `ProviderRegistry` at startup. Each provider that
ships in the binary registers itself (or doesn't, based on its own
env config).

```rust
// crates/app/src/auth/registry.rs

pub struct ProviderRegistry {
    providers: HashMap<String, Arc<dyn IdentityProvider>>,
    by_issuer: HashMap<String, Arc<dyn IdentityProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self { /* ... */ }

    pub fn register(&mut self, p: Arc<dyn IdentityProvider>) {
        for iss in p.issuers() {
            self.by_issuer.insert(iss.to_string(), Arc::clone(&p));
        }
        self.providers.insert(p.id().to_string(), p);
    }

    pub fn by_id(&self, id: &str) -> Option<&Arc<dyn IdentityProvider>>;
    pub fn by_issuer(&self, iss: &str) -> Option<&Arc<dyn IdentityProvider>>;
}

// crates/app/src/main.rs

let mut registry = ProviderRegistry::new();
registry.register(Arc::new(LocalProvider::from_env()?));     // always on
if let Some(workos) = WorkOsProvider::from_env_opt()? {
    registry.register(Arc::new(workos));                      // only if env says so
}
// future providers: same pattern, each gated by its own env config
```

Adding a provider = one new `impl IdentityProvider` + one conditional
`registry.register(...)` line in `main`. Nothing else changes — not
the `:User` schema, not the auth middleware, not the GraphQL schema.

### Two transports

| Transport | Used by | Endpoint |
|---|---|---|
| Bearer token | Any provider that hands the caller a JWT (WorkOS, Auth0, future SAML-with-JWT exchange) **and** the local provider's session tokens after login | Standard: `Authorization: Bearer <jwt>` on every request |
| Password POST | The local provider (and any future password-style provider) | `POST /v1/auth/login {providerId, username, password}` → returns a BMS-signed bearer token to use on subsequent calls |

A federated provider's caller never hits `/v1/auth/login` — they
obtain their token from the IdP directly (browser redirect flow) and
pass it on the `Authorization` header.

#### `POST /v1/auth/login`

```json
// request
{ "providerId": "local", "username": "esteban", "password": "..." }

// response (HTTP 200)
{
  "token":     "<bms-signed-jwt>",
  "expiresAt": "2026-05-22T22:30:00Z",
  "user": {
    "id":          "user_01KS241G7JBVHTNJ98K9PWQX4K",
    "displayName": "Esteban Dorador",
    "role":        "ADMIN"
  }
}
```

`providerId` is part of the request body so a future second
password-style provider doesn't need a new endpoint. The endpoint
dispatches to `registry.by_id(providerId).verify_password(...)`.

Failure cases:
- Unknown `providerId` or one that doesn't support password → `400`
- Wrong password / unknown username → `401 INVALID_CREDENTIALS` (same
  error for both to avoid username enumeration)
- Lockout active → `429 LOCKED_OUT` with `Retry-After`

#### Bearer middleware — issuer dispatch

The middleware never embeds knowledge of *which* providers are
configured. It does:

1. Read `Authorization: Bearer <jwt>`.
2. Decode the JWT header + payload **without** verifying signature
   (just to read the `iss` claim).
3. `let provider = registry.by_issuer(&iss).ok_or(UnknownIssuer)?;`
4. `provider.verify_bearer(jwt).await?` — *now* the signature gets
   checked against that provider's JWKS / signing key.
5. Hand the resulting `AuthenticatedSubject` to the authorization
   layer for `:User` lookup.

The "decode-without-verify-to-read-iss" step is the standard JWT
pattern (`decode` vs `verify` in every JWT library) and safe: we
don't *trust* the `iss` value until step 4 verifies the signature.
We only use it to pick which key to verify against.

---

## Authorization

### `:User` node

`:User` is **operational data**, not catalogue data. It lives in the
same Neo4j instance as the catalogue (one database to back up, one to
monitor) but has **no edges** to taxa, specimens, references, or any
other catalogue entity. Conceptually a separate subgraph.

```cypher
(:User {
  userId:       <ULID>,                 // surrogate id (DES-002 principle 1)
  providerId:   <string>,               // e.g. 'local', 'workos', 'auth0-unam'
  subject:      <provider-specific>,    // for OIDC: the `sub` claim; for local: username
  email:        <string>,               // contact only; never used for join
  displayName:  <string>,
  role:         'ADMIN' | 'EDITOR' | 'VIEWER',
  status:       'ACTIVE' | 'DISABLED',
  createdAt:    <datetime>,
  lastSeenAt:   <datetime>              // touched on each successful auth
})
```

Constraints (created at migration time):

- `CREATE CONSTRAINT user_provider_subject_unique IF NOT EXISTS FOR (u:User) REQUIRE (u.providerId, u.subject) IS UNIQUE`
- `CREATE CONSTRAINT user_id_unique IF NOT EXISTS FOR (u:User) REQUIRE u.userId IS UNIQUE`

This node is owned by `bms-core` and survives discipline toggling
(DES-005). The composite `(providerId, subject)` join means a WorkOS
user and a local user with the same string don't collide — each
provider has its own subject space.

### Request lifecycle (auth middleware)

For every request that is not a public endpoint (§"Public endpoints"
below):

1. Extract `Authorization: Bearer <jwt>` header. Missing →
   `401 UNAUTHORIZED`.
2. Hand the token to the `ProviderRegistry`. The registry decodes
   the JWT header to read `iss`, dispatches to the matching provider,
   and asks it to verify.
3. Provider verification fails → `401 UNAUTHORIZED` or the more
   specific code (`UNKNOWN_ISSUER`, `PROVIDER_UNAVAILABLE`, …).
4. Provider verification succeeds → returns
   `AuthenticatedSubject { providerId, subject, email_hint, display_name_hint }`.
5. `MATCH (u:User {providerId: $pid, subject: $sub}) RETURN u.userId, u.role, u.status`.
   - Found, `status = ACTIVE` → attach
     `(userId, providerId, subject, role)` to request extensions;
     update `lastSeenAt`; proceed.
   - Found, `status = DISABLED` → `403 USER_DISABLED`.
   - Not found → see "Provisioning" below.
6. Resolvers and REST handlers read the role from request extensions
   to authorize.

### Provisioning

**BMS does not auto-provision. Every `:User` is created explicitly by
an admin** — for every provider, local and federated alike (amended
2026-06-15, F2-03; supersedes the earlier per-provider
auto-provisioning design).

A verified subject (valid token, signature + claims check out) with no
matching `:User` is rejected with `403 USER_NOT_PROVISIONED`, full
stop. The token proving SSO membership is **not** sufficient to grant
access; an admin must have invited the user first.

Onboarding a federated (e.g. WorkOS) user is therefore a two-step,
admin-driven flow:

1. The user authenticates once against the IdP so their stable
   provider `subject` (the token `sub`) is known — or the admin reads
   it from the IdP dashboard.
2. An admin calls `createUser(providerId, subject, email, displayName,
   role)` to mint the `:User`. The next request with that subject's
   token then resolves to the new `:User` and is admitted.

Rationale: a valid SSO token only proves the person exists in the
IdP's directory, which is typically broader than the set who should
have BMS access (and at a finer grain than role). Explicit invitation
keeps the BMS population and its role assignment under deliberate
admin control. Email-keyed invitations (invite `foo@org`; first login
binds the `sub`) are a possible future convenience — see Open
Questions — but v1 keys invitations on the provider `subject`.

There is no `BMS_AUTH_<PROVIDER>_AUTO_PROVISION_ROLE`; the
`AuthenticatedSubject` profile hints (`email_hint`,
`display_name_hint`) are currently informational only.

### Bootstrap admin

`BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID` +
`BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT` + (for local)
`BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD`.

Because there is no auto-provisioning, the bootstrap admin is the
**only** way to get the first usable account onto a fresh database
(otherwise no one could log in to invite anyone). v1 seeds a **local**
admin only; federated first-admins are onboarded via the local admin
(below).

**Recommendation**: always bootstrap on the **local provider**, even
if the deployment intends to use WorkOS for everyone else. This
guarantees a break-glass admin that doesn't depend on WorkOS being
reachable (e.g. if WorkOS misconfiguration locks out the SSO realm).
The local admin can then create the first WorkOS admin once SSO is up.

### Bootstrap admin

`BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID` +
`BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT` + (for local)
`BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD`.

**Recommendation**: always bootstrap on the **local provider**, even
if the deployment intends to use WorkOS for everyone else. This
guarantees a break-glass admin that doesn't depend on WorkOS being
reachable (e.g. if WorkOS misconfiguration locks out the SSO realm).
The local admin can then create the first WorkOS admin once SSO is up.

Bootstrap effect at startup:

```cypher
MERGE (u:User {providerId: 'local', subject: $subject})
  ON CREATE SET u.userId = <new-ULID>,
                u.role = 'ADMIN',
                u.status = 'ACTIVE',
                u.email = $subject || '@local',
                u.displayName = $subject,
                u.createdAt = datetime(),
                u.lastSeenAt = datetime()
MERGE (u)-[:HAS_LOCAL_CREDENTIAL]->(c:LocalCredential)
  ON CREATE SET c.passwordHash = $hashedPassword,
                c.passwordAlgo = 'argon2id',
                c.passwordSetAt = datetime(),
                c.failedAttempts = 0
```

Env vars can be removed after the first run; the user (and its
credential) persist.

### Role model

```graphql
enum Role        { ADMIN EDITOR VIEWER }
enum UserStatus  { ACTIVE DISABLED }
```

Roles are **hierarchical, totally ordered**: `ADMIN > EDITOR >
VIEWER`. An endpoint that requires `EDITOR` accepts both `EDITOR`
and `ADMIN`.

| Capability | VIEWER | EDITOR | ADMIN |
|---|:-:|:-:|:-:|
| GraphQL queries (catalogue browse, search, details) | ✓ | ✓ | ✓ |
| `Query.me` | ✓ | ✓ | ✓ |
| `Query.capabilities` (public — see DES-005) | ✓ (unauthenticated) | ✓ | ✓ |
| `GET /v1/media/{imageId}/{size}` | ✓ | ✓ | ✓ |
| Domain mutations (taxon edits, specimen edits, dedup merges, etc.) | ✗ | ✓ | ✓ |
| `POST /v1/media` (upload) | ✗ | ✓ | ✓ |
| `Query.users`, `Query.user(id)` | ✗ | ✗ | ✓ |
| `Mutation.createUser` / `updateUserRole` / `setUserStatus` | ✗ | ✗ | ✓ |
| Future module-toggle admin endpoints | ✗ | ✗ | ✓ |

Forbidden access returns `403 FORBIDDEN` (or `errors[].extensions.code = "FORBIDDEN"` on GraphQL).

### Self-edit guards

Server-side, not just UI:

- An `ADMIN` cannot demote or disable themselves. The mutation
  rejects with `409 SELF_DEMOTION_FORBIDDEN` if `id == ctx.user.id`.
  Forces another admin to do it, prevents the
  last-admin-locks-themselves-out scenario.
- The last active `ADMIN` cannot be deleted while it is the only one.
  Same rationale.

### Audit-by-stamp

Every mutation resolver stamps two fields on every node it creates
or updates:

```cypher
SET node.updatedBy  = $callerUserId,   // from request extensions
    node.updatedAt  = datetime(),
    node.createdBy  = coalesce(node.createdBy, $callerUserId),
    node.createdAt  = coalesce(node.createdAt, datetime())
```

This answers "who last changed this record" without a full
append-only audit log. The full log stays a Non-Goal in v1.

### User-management GraphQL

Lives in `bms-core`:

```graphql
type User implements Node {
  id:           ID!
  providerId:   String!         # which identity provider authenticates this user
  subject:      String!         # provider-specific subject — admin-only field
  email:        String!
  displayName:  String!
  role:         Role!
  status:       UserStatus!
  createdAt:    DateTime!
  lastSeenAt:   DateTime
}

extend type Query {
  me:               User!                                     # any authenticated role
  user(id: ID!):    User                                      # ADMIN
  users(
    filter:   UserFilter,
    orderBy:  [UserSort!],
    first:    Int = 20,
    after:    String
  ): UserConnection!                                          # ADMIN
}

extend type Mutation {
  createUser(input: CreateUserInput!):                User!   # ADMIN
  updateUserRole(id: ID!, role: Role!):               User!   # ADMIN — see self-edit guards
  setUserStatus(id: ID!, status: UserStatus!):        User!   # ADMIN — see self-edit guards
}

input CreateUserInput {
  providerId:   String!         # which provider this user authenticates via
  subject:      String!         # for OIDC: the `sub` value; for local: the username
  email:        String!
  displayName:  String!
  role:         Role!           # admins may create at any role
  # For providerId = 'local', the admin also calls Mutation.setUserPassword(id, password)
  # after creation. Other providers don't need a password.
}
```

`subject` is returned only to ADMINs (resolver returns `null` for
other callers).

### Enforcement mechanics

- **GraphQL**: async-graphql field guards. Mutations annotated with
  `#[graphql(guard = "Role::editor()")]` (or `Role::admin()`). Queries
  that are `ADMIN`-only get the same treatment. Guards live in
  `bms-core::api::auth`. Failure returns the `FORBIDDEN` error code.
- **REST**: a single axum middleware (`require_role(Role::Editor)`)
  wraps writable REST routes. Failure returns RFC 7807 with
  `status: 403`.
- **`me` and unauthenticated access**: `Query.me` requires any
  authenticated role. `Query.capabilities` (DES-005) is the only
  authenticated-or-not query — it must work for unauthenticated
  callers so the UI can render a login screen with the right branding
  before token acquisition.

### Public endpoints

Still unauthenticated:

- `GET /health`
- `GET /readyz`
- `GET /metrics` (Prometheus scrape — protect by network policy at
  the gateway)
- `GET /graphql` with `query { capabilities { ... } }` only — every
  other query/mutation requires a valid token. The capabilities
  resolver is the only one in the schema marked `#[graphql(guard =
  "Public::yes()")]`.

---

## Local password provider

The always-on provider. Stores credentials in the same Neo4j instance
as `:User`. No external dependencies.

### Storage — `:LocalCredential`

Separate node, not a property on `:User`, so password material is
co-located with `:User` only when local-provider is the user's
authentication source:

```cypher
(:User {providerId: 'local', subject: <username>})-[:HAS_LOCAL_CREDENTIAL]->(:LocalCredential {
  passwordHash:      <argon2id string>,
  passwordAlgo:      'argon2id',
  passwordSetAt:     <datetime>,
  passwordSetBy:     <userId>,         // for "force-change" workflows
  failedAttempts:    <int>,            // running counter, reset on success
  lockedUntil:       <datetime|null>,  // when set, login is refused
})
```

Constraint: `(:User)-[:HAS_LOCAL_CREDENTIAL]->(:LocalCredential)` is
1-to-1 with a `:User` whose `providerId = 'local'`. A `:User` from
WorkOS or any other provider has no `:LocalCredential`.

### Hashing — Argon2id

Parameters chosen for ~100ms verification on a modern CPU. Tune to
your deployment with a one-time calibration script; persist the
parameters in the hash string (Argon2id encodes them) so future
tightening can roll forward without breaking existing hashes.

```
Variant:        argon2id
Memory cost:    19 MiB (m=19456)
Time cost:      2 iterations (t=2)
Parallelism:    1 lane (p=1)
Salt length:    16 bytes (random per password)
Output length:  32 bytes
```

These are the OWASP 2023 minimum recommendations. Re-evaluate annually.

### Password policy

- Minimum length: 12 characters.
- Blocked against the OWASP top-1000 most-common passwords list
  (bundled at build time; ~5KB compressed).
- No max length (Argon2id handles long inputs cheaply).
- No complexity requirements (mixed case / digits / symbols) —
  research shows they don't help and they push users toward
  predictable patterns.
- Rejected passwords return `400 PASSWORD_TOO_WEAK` with
  `details.reason` identifying which rule (length / common / etc.).

### Lockout

Per-`:LocalCredential` exponential backoff:

| Consecutive failures | Lockout |
|---|---|
| 1–4 | none |
| 5 | 1 minute |
| 6 | 5 minutes |
| 7 | 15 minutes |
| 8+ | 1 hour |

Successful login resets the counter to 0. `lockedUntil` checked at
login time; if `lockedUntil > now()`, return `429 LOCKED_OUT`.

Lockout state is **per-credential**, not per-IP. Defence-in-depth
IP-based throttling is not in scope for v1 (DES-004 §10 deferred).

### BMS-issued session JWT

Local-provider sessions are short-lived JWTs signed by the API
itself. This keeps the verification pathway uniform with federated
providers (`verify_bearer` always does signature + claim checks
against a known key, regardless of where the token originated).

| Claim | Value |
|---|---|
| `iss` | `bms-local` (literal — used by the registry for routing) |
| `sub` | the `:User.subject` (i.e. the local username) |
| `aud` | `bms-api` |
| `iat` | issuance timestamp |
| `exp` | issuance + 1 hour |
| `provider` | `local` (redundant with `iss` but explicit for log readability) |

Signing: RS256 with a key pair generated at first startup and
persisted to the configured secret store
(`BMS_AUTH_LOCAL_SIGNING_KEY_PATH`). The public key is exposed at
`GET /v1/auth/local/jwks` so the local provider can verify its own
tokens uniformly via JWKS lookup — same code path as WorkOS.

Rotation: generate a new key, add to JWKS alongside the old one,
wait for old tokens to expire (1h), retire the old key. Standard
JWKS rotation.

### Password mutations

```graphql
extend type Mutation {
  changePassword(currentPassword: String!, newPassword: String!): Boolean!  # self, any role
  setUserPassword(id: ID!, newPassword: String!): Boolean!                   # ADMIN — force-set
}
```

- `changePassword` requires the caller's current password as a
  guardrail against session-theft attacks. Resets `failedAttempts`
  to 0 on success, stamps `passwordSetBy = ctx.user.id`.
- `setUserPassword` is admin-only, intended for "the user forgot
  their password, here's a temporary one" workflows. For v1 we skip
  forced-reset-on-next-login; admin communicates the temporary
  password and trusts the user to change it.

Both mutations only operate on users with `providerId = 'local'`.
Calling either on a WorkOS user returns `400 NOT_LOCAL_USER`.

### Local-provider configuration

| Env | Default | Purpose |
|---|---|---|
| `BMS_AUTH_LOCAL_ENABLED` | `true` | Always on by default; `false` disables `/v1/auth/login` for `local`, password mutations, and rejects local-user creation. |
| `BMS_AUTH_LOCAL_SIGNING_KEY_PATH` | `/var/lib/bms/local-signing-key.pem` | RSA private key for session JWTs. Generated at first startup if absent. |
| `BMS_AUTH_LOCAL_TOKEN_TTL_SECONDS` | `3600` | Session lifetime. Cannot exceed 3600 in v1 (no refresh tokens — Open Question 1). |

---

## WorkOS provider

WorkOS is a federation provider — it aggregates SSO connections
(Google Workspace, Okta, Azure AD, etc.) on the customer's behalf.
From the BMS side it's another OIDC-shaped issuer.

### Configuration

```
BMS_AUTH_WORKOS_ENABLED=true               # off by default; register when on
BMS_AUTH_WORKOS_CLIENT_ID=client_01...     # WorkOS dashboard
BMS_AUTH_WORKOS_API_KEY=sk_live_...        # for the optional code-exchange callback
BMS_AUTH_WORKOS_JWKS_URL=https://api.workos.com/sso/jwks/<connection-id>
BMS_AUTH_WORKOS_ISSUER=https://api.workos.com/user_management/<connection-id>
```

`ENABLED` plus the three required fields (`CLIENT_ID`, `JWKS_URL`,
`ISSUER`) register the provider; if `ENABLED` is set but any is
missing, `bms serve` fails fast rather than registering a provider
that can never verify a token. WorkOS users are invited by an admin
like any other (no auto-provisioning).

The `from_env_opt()` constructor returns `None` if `_ENABLED` is
unset or false, allowing the same binary to ship to deployments that
don't use WorkOS without surfacing the configuration in their env.

### Token verification

Implements `verify_bearer` by:

1. Decoding the JWT header to pick a key id (`kid`).
2. Fetching the JWKS from `JWKS_URL` (cached 1h).
3. Verifying the RS256 signature with the matching key.
4. Validating `iss == BMS_AUTH_WORKOS_ISSUER`, `exp`, `nbf`, `aud`.
5. Returning `AuthenticatedSubject { subject: claims.sub, email_hint:
   claims.email, display_name_hint: format!("{} {}", claims.first_name,
   claims.last_name) }`.

### SSO login flow (browser)

Mostly a UI concern; documented here for completeness:

1. UI sends the user to
   `https://api.workos.com/.../authorize?client_id=...&redirect_uri=https://app.bms.linbos.net/auth/callback&...`.
2. WorkOS authenticates against whichever SSO connection the
   customer set up and redirects back with a `code`.
3. The UI exchanges `code` for the actual ID + access tokens by
   calling WorkOS directly (or via a BMS-hosted callback — see below).
4. UI sends the access token to BMS as `Authorization: Bearer <jwt>`.
5. BMS bearer middleware routes to `WorkOsProvider` by `iss`,
   verifies, joins to `:User`.

**Optional BMS-hosted callback**: `POST /v1/auth/workos/callback`
accepts the code and performs the exchange server-side, keeping the
WorkOS client-secret out of the UI. Defer until needed.

---

## Adding a new provider — checklist

1. **Implement the trait** in a new module under
   `crates/core/src/auth/` (or a new crate if substantial — e.g.
   `bms-auth-saml`).
   - `id()` — kebab-case, stable identifier.
   - `issuers()` — JWT `iss` value(s) tokens will carry. May be
     multiple (e.g. multi-tenant Auth0 with one issuer per tenant).
   - `verify_bearer()` — signature + claim verification, returns
     `AuthenticatedSubject`.
   - `verify_password()` — leave as default unless this is a
     password-style provider.

2. **Config struct + `from_env_opt()`** — returns `None` when env
   vars are unset, so binaries can ship to deployments that don't
   configure it.

3. **Conditional `registry.register(...)`** in
   `crates/app/src/main.rs`. One line.

4. **No provisioning config.** Users on the new provider are invited
   by an admin via `createUser` like any other; a verified-but-unknown
   subject is rejected with `USER_NOT_PROVISIONED`. Nothing per-provider
   to configure.

5. **Documentation** — add a subsection here in DES-007 mirroring
   the WorkOS section. Then add a row to the configuration matrix
   below.

6. **Smoke test** — an integration test signs a JWT with a mock
   signing key, registers a fake JWKS endpoint, calls `Query.me`
   with the bearer, asserts the user is recognised.

No surgery on `:User`, on the GraphQL schema, on the role model, or
on existing providers. The trait + registry are the only contracts.

---

## Configuration matrix

| Variable | Provider | Purpose |
|---|---|---|
| `BMS_AUTH_LOCAL_ENABLED` | local | Always-on by default; set `false` to disable |
| `BMS_AUTH_LOCAL_SIGNING_KEY_PATH` | local | RSA key for session JWTs |
| `BMS_AUTH_LOCAL_TOKEN_TTL_SECONDS` | local | Session lifetime, default 3600 |
| `BMS_AUTH_WORKOS_ENABLED` | workos | Register the provider |
| `BMS_AUTH_WORKOS_CLIENT_ID` | workos | from WorkOS dashboard |
| `BMS_AUTH_WORKOS_API_KEY` | workos | server-side code exchange |
| `BMS_AUTH_WORKOS_JWKS_URL` | workos | for signature verification |
| `BMS_AUTH_WORKOS_ISSUER` | workos | `iss` claim value |
| `BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID` | any | always `local` recommended |
| `BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT` | any | the username/sub to make admin |
| `BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD` | local-only | first password |
| `BMS_OIDC_JWKS_CACHE_TTL_SECONDS` | global | default 3600 |

Per-provider env follows the pattern `BMS_AUTH_<PROVIDER_ID_UPPER>_*`.

---

## Security considerations

- **Username enumeration**: login returns the same error code
  (`INVALID_CREDENTIALS`) for unknown users and wrong passwords,
  with the same latency (a synthetic Argon2id verify is performed on
  unknown usernames so timing analysis can't distinguish).
- **CSRF**: bearer-only auth on state-changing endpoints; the login
  endpoint accepts JSON only and rejects
  `Content-Type: application/x-www-form-urlencoded`. Cookies are
  not used.
- **TLS**: assumed terminated at the gateway. The API refuses to
  start if `BMS_REQUIRE_TLS_ASSURANCE=true` and the configured
  listen address is not behind a trusted proxy.
- **Logging**: the password value never appears in any log, span,
  or metric. The local-provider's auth pathway is annotated with a
  `tracing::field::Empty` placeholder for any field that might
  accidentally accept the password, with a static-analysis lint to
  flag divergence (Open Question 4).
- **Bootstrap password rotation**: the bootstrap env vars are read
  once at startup. The user is expected to `changePassword` after
  first login. We don't enforce this in v1.
- **`subject` immutability**: once a `:User` is created, its
  `(providerId, subject)` pair never changes. If a person's WorkOS
  subject rotates (rare; happens on connection re-issuance), an
  admin disables the old `:User` and creates a new one.
  Re-attribution of historical edits is out of scope.

---

## Error codes

Authentication & authorization codes (also in DES-004 §18):

| Code | HTTP | Scope | When |
|---|---|---|---|
| `UNAUTHORIZED` | 401 | operation | Missing or invalid bearer token |
| `FORBIDDEN` | 403 | operation \| field | Role insufficient for the operation |
| `USER_NOT_PROVISIONED` | 403 | operation | Token valid, but no `:User` row — an admin must invite the user first |
| `USER_DISABLED` | 403 | operation | `:User.status = DISABLED` |
| `SELF_DEMOTION_FORBIDDEN` | 409 | operation | Admin tried to demote / disable themselves |
| `INVALID_CREDENTIALS` | 401 | operation | Local-login wrong username/password |
| `PASSWORD_TOO_WEAK` | 422 | field | Local-provider password rejected by policy |
| `NOT_LOCAL_USER` | 400 | field | Password mutation called on a non-local user |
| `LOCKED_OUT` | 429 | operation | Per-credential exponential lockout active |
| `UNKNOWN_ISSUER` | 401 | operation | JWT's `iss` not registered with any provider |
| `PROVIDER_UNAVAILABLE` | 503 | operation | Provider verification dependency unreachable |

---

## Open Questions

### Open Question 1 — Refresh tokens

1-hour sessions force re-login every hour for local users.
Sufficient for v1 (the local realm is small — admins and
break-glass). When painful: adopt the OAuth refresh-token rotation
pattern with sliding-window expiry and one-time-use refresh tokens
stored in HttpOnly cookies (the one place we'd accept a cookie).
Federated providers (WorkOS, Auth0) already manage their own
refresh; this is a local-only concern.

### Open Question 2 — Multi-factor on the local realm

For high-value deployments, the local provider should support TOTP /
WebAuthn second factors. Architecture is straightforward (a
`:LocalSecondFactor` node, an enrollment mutation, a `verify` step
between password and JWT issuance). Defer until a real customer
needs it.

### Open Question 3 — Forced password reset

When an admin uses `setUserPassword`, the affected user should be
required to change it on next login. v1 skips this. Add
`User.passwordResetRequired: Boolean` and a gate on `changePassword`
in v2.

### Open Question 4 — Static lint to keep passwords out of spans

A custom clippy lint that forbids
`tracing::Span::record("password", ...)` or
`tracing::field::display(password)` would catch logging mistakes at
build time. Worth ~½ day if we hit a near-miss in code review.

### Open Question 5 — API keys for ETL services

A future DES will cover machine-to-machine credentials (issued to
ETL services, monitoring agents, etc.). Likely a separate `:ApiKey`
node with scoped permissions and rotation. v1 ETL runs locally and
bypasses HTTP auth.

### Open Question 6 — Email-keyed invitations

v1 keys invitations on the provider `subject` (for WorkOS, the token
`sub`), which an admin must obtain from the IdP dashboard or a prior
login — workable but clunky. A nicer flow: an admin invites by email
(`createUserInvite(email, role)`), and the first login whose verified
token carries that email binds the `:User`'s `subject` to the pending
invite. Deferred — keys-on-`subject` is sufficient for the initial
small admin population.

---

## Build path

EPIC002-F2 slices:

| Card | Scope |
|---|---|
| `EPIC002-F2-01` | **Authorization core — `:User` + roles.** `:User` node migration with the composite `(providerId, subject)` unique constraint; placeholder auth middleware that always denies (until F2-02 provides verification); `Query.me`, `Query.user(id)`, `Query.users`, `Mutation.{createUser,updateUserRole,setUserStatus}`; async-graphql `Role::viewer()` / `editor()` / `admin()` guards; REST `require_role` middleware; `FORBIDDEN` / `USER_NOT_PROVISIONED` / `USER_DISABLED` / `SELF_DEMOTION_FORBIDDEN` error codes; `updatedBy`/`updatedAt` stamping helper available to mutation resolvers. |
| `EPIC002-F2-02` | **Identity provider abstraction + local provider.** `IdentityProvider` trait, `ProviderRegistry`, `LocalProvider` (`:LocalCredential`, Argon2id, BMS-signed session JWT, `POST /v1/auth/login`, password mutations, lockout). Bootstrap-admin env handling. Unit tests + live verification cover the login happy path, lockout escalation, and password mutations (no DB integration tests, per project convention). |
| `EPIC002-F2-03` | **WorkOS provider.** `WorkOsProvider`, cached JWKS verification, registered when configured; **no auto-provisioning** (verified-but-unknown subjects rejected; admins invite via `createUser`). Mock-JWKS unit tests. |
| (future) | One slice per added provider (SAML, Auth0, …). |

---

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
  (§6 was superseded; DES-007 owns auth end-to-end)
- [DES-002 — Graph Data Model](DES-002-graph-data-model.md)
  (graph-model additions for `:User`, `:LocalCredential`, audit-by-stamp,
  and the "no edges into the catalogue subgraph" invariant are
  captured in [DES-002.002 — User & Audit Subgraph](DES-002.002-user-and-audit-subgraph.md))
- [DES-004 — API Surface Design](DES-004-api-surface-design.md)
  (§14 now collapses to a pointer here; DES-004 §18 carries the
  error-code registry that includes the codes listed above)
- [DES-005 — Discipline Modules](DES-005-discipline-modules.md)
  (the capabilities endpoint at `Query.capabilities` is the only
  unauthenticated GraphQL field; everything else requires DES-007)
- [DES-006 — Identity Providers](DES-006-identity-providers.md)
  (**superseded by this document**; preserved for audit trail)
