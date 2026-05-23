---
title: "DES-006: Identity Providers — Multi-Provider Authentication"
date: 2026-05-21
status: superseded
superseded_by: DES-007
iteration: 1
author: Esteban Dorador
tags: [design, bms, auth, identity, oidc, workos, local-password, providers, extensibility, phase-c, superseded]
priority: high
related_adrs: []
related_designs: [DES-001, DES-004, DES-007]
changelog:
  - 2026-05-22 (header): **Superseded by [DES-007 — Authentication &
    Authorization](DES-007-authentication-authorization.md).** DES-007
    consolidates DES-006's content with DES-004 §14 (`:User`, roles,
    capability matrix, audit-by-stamp, user-management GraphQL) into a
    single coherent design for EPIC002-F2. No design decisions changed
    in the merge — DES-006 is preserved here for audit trail. Reading
    order: go directly to DES-007.
  - 2026-05-21 (v1): Initial draft. Establishes a provider-agnostic
    authentication layer behind an `IdentityProvider` trait, with two
    transports (`POST /v1/auth/login` for password flows, `Authorization:
    Bearer` for token flows) and routing by the JWT `iss` claim. Two
    concrete providers in v1: local username/password (`:LocalCredential`
    + Argon2id + BMS-signed session JWT) and WorkOS (JWKS verification).
    Adding-a-new-provider checklist documented so future SAML / Auth0 /
    Google Workspace / etc. work cleanly. `:User` join key updated from
    `subject` alone to `(providerId, subject)`. Per-provider
    auto-provisioning. Companion to DES-004 §14, which retains the
    authorization model.
---

# DES-006: Identity Providers — Multi-Provider Authentication

## Overview

DES-004 §14 specifies *authorization* — `:User` carries a role, three roles
(`VIEWER` / `EDITOR` / `ADMIN`), self-edit guards, audit-by-stamp. DES-004
deliberately leaves *authentication* as a one-paragraph "an OIDC provider".

In a real deployment that's not enough:

- BMS will run with **local username/password** for a small set of internal
  users (curators, ops, break-glass admin) who don't have an SSO account.
- It will also run with **WorkOS** (or Auth0, or the customer's own OIDC
  issuer) for federated SSO when the customer brings one.
- **More providers will arrive** — SAML in some institutional deployments,
  machine-to-machine API keys for ETL services, etc.

DES-006 is the abstraction that prevents these from coupling into the
codebase as parallel one-off implementations. It defines a single
`IdentityProvider` trait, a registry composed at startup, JWT-issuer-based
routing, and concrete implementations for the two providers needed in v1.

## Scope

- The `IdentityProvider` trait and the data it returns.
- HTTP-level entry points: `POST /v1/auth/login` (password / non-bearer
  flows) and `Authorization: Bearer <token>` (any provider that hands the
  caller a token).
- Issuer-based dispatch from the bearer middleware to the right provider.
- Local password provider: storage, hashing, login, password mutations,
  lockout policy, BMS-issued session JWT.
- WorkOS provider: configuration, JWKS verification, redirect flow notes.
- Per-provider auto-provisioning.
- Checklist for adding a future provider.

## Non-Goals

- **Refresh tokens** in v1. Local-provider sessions are short-lived (1h);
  re-login on expiry. Add refresh-token rotation later if the UX becomes
  painful (Open Question 1).
- **Multi-factor authentication.** WorkOS handles MFA upstream when its SSO
  connection requires it; the BMS local provider does single-factor only.
  Revisit if a customer mandates MFA on the local realm.
- **Token revocation lists.** Server-side, we honour `exp`. There is no
  "log this token out everywhere now" button beyond disabling the `:User`
  (which takes effect on the next request).
- **Session storage.** All credentials we accept are stateless tokens
  (verifiable from the token alone + the provider's signing material).
  No server-side session table.
- **OAuth client/M2M flows.** A future DES-007 will cover machine-to-machine
  if ETL services start hitting the API. v1 ETL paths run locally and
  bypass HTTP auth.
- **Self-service signup.** Admins create local users; auto-provisioning is
  for federated providers only (and disabled by default — see DES-004 §14).

## The `IdentityProvider` trait

One trait. Two methods (one for bearer flows, one for password flows). Every
provider implements `verify_bearer`; only password-style providers implement
`verify_password`. Default impls return `NotSupported`.

```rust
// crates/core/src/auth/provider.rs

#[async_trait]
pub trait IdentityProvider: Send + Sync + 'static {
    /// Stable provider id, used as the first half of the `:User`
    /// composite key and as the value persisted on `User.providerId`.
    /// Examples: "local", "workos", "auth0-unam", "google-workspace".
    fn id(&self) -> &str;

    /// Verify a bearer token issued by this provider (or, for the local
    /// provider, by us on this provider's behalf). Returns a normalised
    /// identity. Implementations validate signature, claims (iss, aud,
    /// exp, nbf), and any provider-specific assertions.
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
    /// Used by the bearer-routing middleware (see "Provider routing"
    /// below) to dispatch incoming tokens to the right provider.
    fn issuers(&self) -> &[&str];
}

pub struct AuthenticatedSubject {
    /// Stable identifier inside this provider. For OIDC: the `sub` claim.
    /// For local: the username (immutable post-creation).
    pub subject: String,
    /// Optional profile claims the provider can supply. Used for
    /// auto-provisioning convenience only; never authoritative once the
    /// :User exists.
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

The trait carries **no** notion of role. Authorization is `:User`'s job
(DES-004 §14). A provider's responsibility ends when it has produced a
verified `(providerId, subject)` pair.

## Provider registry

The app composes a `ProviderRegistry` at startup. Each provider that ships
in the binary registers itself (or doesn't, based on its own env config).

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

    pub fn by_id(&self, id: &str) -> Option<&Arc<dyn IdentityProvider>> { /* ... */ }
    pub fn by_issuer(&self, iss: &str) -> Option<&Arc<dyn IdentityProvider>> { /* ... */ }
}

// crates/app/src/main.rs

let mut registry = ProviderRegistry::new();
registry.register(Arc::new(LocalProvider::from_env()?));  // always on
if let Some(workos) = WorkOsProvider::from_env_opt()? {
    registry.register(Arc::new(workos));                   // only if env says so
}
// future providers: same pattern, each gated by its own env config
```

Adding a provider = one new `impl IdentityProvider` + one conditional
`registry.register(...)` line in `main`. Nothing else changes — not the
`:User` schema, not the bearer middleware, not the GraphQL schema.

## Two transports

| Transport | Used by | Endpoint |
|---|---|---|
| Bearer token | Any provider that hands the caller a JWT (WorkOS, Auth0, future SAML-with-JWT exchange) **and** the local provider's session tokens after login | Standard: `Authorization: Bearer <jwt>` on every request |
| Password POST | The local provider (and any future password-style provider) | `POST /v1/auth/login {username, password}` → returns a BMS-signed bearer token to use on subsequent calls |

A federated provider's caller never hits `/v1/auth/login` — they obtain
their token from the IdP directly (browser redirect flow) and pass it on
the `Authorization` header. The login endpoint exists *only* for password
flows; absent the local provider it could be turned off, but it ships on
by default because the local provider is always compiled in.

### `POST /v1/auth/login`

```json
// request
{ "providerId": "local", "username": "esteban", "password": "..." }

// response (HTTP 200)
{
  "token":     "<bms-signed-jwt>",
  "expiresAt": "2026-05-21T22:30:00Z",
  "user": {
    "id":          "01KS241G7JBVHTNJ98K9PWQX4K",
    "displayName": "Esteban Dorador",
    "role":        "ADMIN"
  }
}
```

`providerId` is part of the request body so a future second password-style
provider doesn't need a new endpoint. The endpoint dispatches to
`registry.by_id(providerId).verify_password(...)`.

Failure cases:
- Unknown `providerId` or one that doesn't support password → `400`
- Wrong password / unknown username → `401 INVALID_CREDENTIALS` (same error
  for both to avoid username enumeration)
- Lockout active (see "Lockout" below) → `429 LOCKED_OUT` with `Retry-After`

### Bearer middleware — issuer dispatch

The middleware never embeds knowledge of *which* providers are configured.
It does:

1. Read `Authorization: Bearer <jwt>`.
2. Decode the JWT header + payload **without** verifying signature
   (just to read the `iss` claim).
3. `let provider = registry.by_issuer(&iss).ok_or(UnknownIssuer)?;`
4. `provider.verify_bearer(jwt).await?` — *now* the signature gets checked
   against that provider's JWKS / signing key.
5. Look up `MATCH (u:User {providerId: provider.id(), subject: $subject})`
   per DES-004 §14.

The "decode-without-verify-to-read-iss" step is a common pattern and safe:
we don't *trust* the `iss` value until step 4 verifies the signature. We
only use it to pick which key to verify against. (Same as Auth0's
`@auth0/node-jsonwebtoken` and every other JWT library — `decode` vs
`verify` is the documented distinction.)

## Local password provider

The always-on provider. Stores credentials in the same Neo4j instance as
`:User`. No external dependencies.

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

Parameters chosen for ~100ms verification on a modern CPU. Tune to your
deployment with a one-time calibration script; persist the parameters in
the hash string (Argon2id encodes them) so future tightening can roll
forward without breaking existing hashes.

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
- Blocked against the OWASP top-1000 most-common passwords list (bundled
  at build time; ~5KB compressed).
- No max length (Argon2id handles long inputs cheaply).
- No complexity requirements (mixed case / digits / symbols) — research
  shows they don't help and they push users toward predictable patterns.
- Rejected passwords return `400 PASSWORD_TOO_WEAK` with `details.reason`
  identifying which rule (length / common / etc.).

### Lockout

Per-`:LocalCredential` exponential backoff:

| Consecutive failures | Lockout |
|---|---|
| 1–4 | none |
| 5 | 1 minute |
| 6 | 5 minutes |
| 7 | 15 minutes |
| 8+ | 1 hour |

Successful login resets the counter to 0. `lockedUntil` checked at login
time; if `lockedUntil > now()`, return `429 LOCKED_OUT`.

Lockout state is **per-credential**, not per-IP. IP-based throttling is
covered by `tower-governor` (DES-004 §10) — defence in depth, but it's not
the primary lockout mechanism.

### BMS-issued session JWT

Local-provider sessions are short-lived JWTs signed by the API itself.
This keeps the verification pathway uniform with federated providers
(`verify_bearer` always does signature + claim checks against a known key,
regardless of where the token originated).

| Claim | Value |
|---|---|
| `iss` | `bms-local` (a literal string, used by the registry for routing) |
| `sub` | the `:User.subject` (i.e. the local username) |
| `aud` | `bms-api` |
| `iat` | issuance timestamp |
| `exp` | issuance + 1 hour |
| `provider` | `local` (redundant with `iss` but explicit for log readability) |

Signing: RS256 with a key pair generated at first startup and persisted to
the configured secret store (`BMS_AUTH_LOCAL_SIGNING_KEY_PATH`). The public
key is exposed at `GET /v1/auth/local/jwks` so the local provider can verify
its own tokens uniformly via JWKS lookup — same code path as WorkOS.

Rotation: generate a new key, add to JWKS alongside the old one, wait for
old tokens to expire (1h), retire the old key. Standard JWKS rotation.

### Password mutations

```graphql
extend type Mutation {
  changePassword(currentPassword: String!, newPassword: String!): Boolean!  # self, any role
  setUserPassword(id: ID!, newPassword: String!): Boolean!                   # ADMIN — force-set
}
```

- `changePassword` requires the caller's current password as a guardrail
  against session-theft attacks. Resets `failedAttempts` to 0 on success,
  stamps `passwordSetBy = ctx.user.id`.
- `setUserPassword` is admin-only, intended for "the user forgot their
  password, here's a temporary one" workflows. Sets a flag (next-login
  forced reset, Open Question 3) — for v1 we skip the forced reset, admin
  communicates the temporary password and trusts the user to change it.

Both mutations only operate on users with `providerId = 'local'`. Calling
either on a WorkOS user returns `400 NOT_LOCAL_USER`.

### Local-provider configuration

| Env | Default | Purpose |
|---|---|---|
| `BMS_AUTH_LOCAL_ENABLED` | `true` | The local provider is always on by default. Setting `false` disables `/v1/auth/login` for `local`, password mutations, and rejects local-user creation. |
| `BMS_AUTH_LOCAL_SIGNING_KEY_PATH` | `/var/lib/bms/local-signing-key.pem` | RSA private key for session JWTs. Generated at first startup if absent. |
| `BMS_AUTH_LOCAL_TOKEN_TTL_SECONDS` | `3600` | Session lifetime. Cannot exceed 3600 in v1 (no refresh tokens — Open Question 1). |
| `BMS_AUTH_LOCAL_AUTO_PROVISION_ROLE` | unset (closed) | Same shape as in DES-004 §14 — see "Per-provider auto-provisioning" below. Note: local-provider auto-provisioning makes no sense (admins must set the password explicitly), so this is documented as **not honoured** for the local provider. |

## WorkOS provider

WorkOS is a federation provider — it aggregates SSO connections (Google
Workspace, Okta, Azure AD, etc.) on the customer's behalf. From the BMS
side it's just another OIDC-shaped issuer: WorkOS gives the user a JWT,
WorkOS publishes a JWKS, BMS verifies.

### Configuration

```
BMS_AUTH_WORKOS_ENABLED=true               # off by default; register when on
BMS_AUTH_WORKOS_CLIENT_ID=client_01...     # WorkOS dashboard
BMS_AUTH_WORKOS_API_KEY=sk_live_...        # for the optional code-exchange callback
BMS_AUTH_WORKOS_JWKS_URL=https://api.workos.com/sso/jwks/<connection-id>
BMS_AUTH_WORKOS_ISSUER=https://api.workos.com/user_management/<connection-id>
BMS_AUTH_WORKOS_AUTO_PROVISION_ROLE=VIEWER # see DES-004 §14 and below
```

The `from_env_opt()` constructor returns `None` if `_ENABLED` is unset or
false, allowing the same binary to ship to deployments that don't use
WorkOS without surfacing the configuration in their env.

### Token verification

Implements `verify_bearer` by:

1. Decoding the JWT header to pick a key id (`kid`).
2. Fetching the JWKS from `JWKS_URL` (cached 1h per DES-004 §14).
3. Verifying the RS256 signature with the matching key.
4. Validating `iss == BMS_AUTH_WORKOS_ISSUER`, `exp`, `nbf`, `aud`.
5. Returning `AuthenticatedSubject { subject: claims.sub, email_hint:
   claims.email, display_name_hint: format!("{} {}", claims.first_name,
   claims.last_name) }`.

### SSO login flow (browser)

This is mostly a UI concern; documented here for completeness:

1. UI sends the user to `https://api.workos.com/.../authorize?client_id=...&redirect_uri=https://app.bms.linbos.net/auth/callback&...`.
2. WorkOS authenticates against whichever SSO connection the customer
   set up (Google / Okta / etc.) and redirects back with a `code`.
3. The UI exchanges `code` for the actual ID + access tokens by calling
   WorkOS directly (or via a BMS-hosted callback — see below).
4. UI sends the access token to BMS as `Authorization: Bearer <jwt>`.
5. BMS bearer middleware routes to `WorkOsProvider` by `iss`, verifies,
   joins to `:User`.

**Optional BMS-hosted callback**: `POST /v1/auth/workos/callback` accepts
the code and performs the exchange server-side, keeping the WorkOS
client-secret out of the UI. Defer to F3-01c if needed; the v1 default is
UI-driven exchange.

### Per-provider auto-provisioning

DES-004 §14 introduced `BMS_AUTH_AUTO_PROVISION_ROLE` as a global flag.
With multiple providers, the safer shape is per-provider:

```
BMS_AUTH_LOCAL_AUTO_PROVISION_ROLE      # not honoured (see above)
BMS_AUTH_WORKOS_AUTO_PROVISION_ROLE     # WorkOS-authenticated unknown subjects
BMS_AUTH_<NEW>_AUTO_PROVISION_ROLE      # future providers
```

Rationale: SSO providers are typically *already* restricted to the right
population (UNAM Google Workspace = UNAM staff). Auto-provisioning is
safe there. The local realm has no such gating — every local user must be
explicit. Per-provider config makes this asymmetry expressible.

When auto-provisioning fires, the new `:User` gets:

```cypher
CREATE (u:User {
  userId:      <new-ULID>,
  providerId:  <provider.id>,
  subject:     <authenticated.subject>,
  email:       authenticated.email_hint  OR '<unknown>',
  displayName: authenticated.display_name_hint OR authenticated.subject,
  role:        <env-configured role>,
  status:      'ACTIVE',
  createdAt:   datetime(),
  lastSeenAt:  datetime(),
})
```

An admin can edit `email`/`displayName`/`role` afterward via the normal
user-management mutations.

## Bootstrap admin (revisited for multi-provider)

DES-004 §14 introduced `BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT`. With multiple
providers we need to know which one to bootstrap against:

```
BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID=local
BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT=esteban
BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD=<initial>   # only meaningful for local
```

**Recommendation**: always bootstrap on the **local provider**, even if the
deployment intends to use WorkOS for everyone else. This guarantees a
break-glass admin that doesn't depend on WorkOS being reachable (e.g. if
WorkOS misconfiguration locks out the SSO realm). The local admin can then
create the first WorkOS admin once SSO is up.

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

Env vars can be removed after the first run; the user (and its credential)
persist.

## Adding a new provider — checklist

1. **Implement the trait** in a new module under `crates/core/src/auth/`
   (or a new crate if substantial — e.g. `bms-auth-saml`).
   - `id()` — a kebab-case, stable identifier.
   - `issuers()` — the JWT `iss` value(s) tokens will carry. May be
     multiple (e.g. multi-tenant Auth0 with one issuer per tenant).
   - `verify_bearer()` — signature + claim verification, returns
     `AuthenticatedSubject`.
   - `verify_password()` — leave as default unless this is a
     password-style provider.

2. **Config struct + `from_env_opt()`** — returns `None` when the
   provider's env vars are unset, so binaries can ship to deployments that
   don't configure it.

3. **Conditional `registry.register(...)`** in `crates/app/src/main.rs`.
   One line.

4. **Per-provider auto-provision env**:
   `BMS_AUTH_<PROVIDER>_AUTO_PROVISION_ROLE`. The registry's wrapper for
   `verify_bearer` reads it after a successful verification.

5. **Documentation** — add a subsection here in DES-006 mirroring the
   WorkOS section. Then add a row to the "Configuration matrix" below.

6. **Smoke test** — an integration test signs a JWT with a mock signing
   key, registers a fake JWKS endpoint, calls `Query.me` with the bearer,
   asserts the user is recognised.

No surgery on `:User`, on the GraphQL schema, on the role model, on the
existing providers. The trait + registry are the only contracts.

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
| `BMS_AUTH_WORKOS_AUTO_PROVISION_ROLE` | workos | enable auto-provisioning |
| `BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID` | any | always `local` recommended |
| `BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT` | any | the username/sub to make admin |
| `BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD` | local-only | first password |
| `BMS_OIDC_JWKS_CACHE_TTL_SECONDS` | global | default 3600 |

Per-provider env follows the pattern `BMS_AUTH_<PROVIDER_ID_UPPER>_*`.

## Security considerations

- **Username enumeration**: login returns the same error code
  (`INVALID_CREDENTIALS`) for unknown users and wrong passwords, with the
  same latency (a synthetic Argon2id verify is performed on unknown
  usernames so timing analysis can't distinguish).
- **CSRF**: bearer-only auth on state-changing endpoints; the login
  endpoint accepts JSON only and rejects `Content-Type:
  application/x-www-form-urlencoded`. Cookies are not used.
- **TLS**: assumed terminated at the gateway. The API refuses to start if
  `BMS_REQUIRE_TLS_ASSURANCE=true` and the configured listen address is
  not behind a trusted proxy.
- **Logging**: the password value never appears in any log, span, or
  metric. The local-provider's auth pathway is annotated with a
  `tracing::field::Empty` placeholder for any field that might
  accidentally accept the password, with a static-analysis lint to flag
  divergence (Open Question 4).
- **Bootstrap password rotation**: the bootstrap env vars are read once
  at startup. The user is expected to `changePassword` after first login.
  We don't enforce this in v1 (no forced-reset flag) but the runbook will
  say to do it.
- **`subject` immutability**: once a `:User` is created, its
  `(providerId, subject)` pair never changes. If a person's WorkOS subject
  rotates (rare; happens on connection re-issuance), an admin disables the
  old `:User` and creates a new one. Re-attribution of historical edits is
  out of scope.

## Error codes (extends DES-004 §18)

| Code | Category | HTTP | Note |
|---|---|---|---|
| `INVALID_CREDENTIALS` | client_input | 401 | Bad username/password (or unknown username — same error to avoid enumeration) |
| `LOCKED_OUT` | rate_limited | 429 | Exponential lockout active; `Retry-After` set |
| `UNKNOWN_ISSUER` | client_input | 401 | JWT's `iss` is not registered with any provider |
| `PROVIDER_UNAVAILABLE` | internal | 503 | Provider verification dependency (e.g. WorkOS JWKS) is unreachable |
| `PASSWORD_TOO_WEAK` | client_input | 400 | Local-provider password rejected by policy |
| `NOT_LOCAL_USER` | client_input | 400 | Password mutation called on a non-local user |

Plus DES-004's `UNAUTHORIZED`, `FORBIDDEN`, `USER_NOT_PROVISIONED`,
`USER_DISABLED`, `SELF_DEMOTION_FORBIDDEN`.

## Open Questions

### Open Question 1 — Refresh tokens

1-hour sessions force re-login every hour for local users. Sufficient for
v1 (the local realm is small — admins and break-glass). When painful:
adopt the OAuth refresh-token rotation pattern with sliding-window expiry
and one-time-use refresh tokens stored in HttpOnly cookies (the one place
we'd accept a cookie). Federated providers (WorkOS, Auth0) already manage
their own refresh; this is a local-only concern.

### Open Question 2 — Multi-factor on the local realm

For high-value deployments, the local provider should support TOTP /
WebAuthn second factors. Architecture is straightforward (a
`:LocalSecondFactor` node, an enrollment mutation, a `verify` step
between password and JWT issuance). Defer until a real customer needs it.

### Open Question 3 — Forced password reset

When an admin uses `setUserPassword`, the affected user should be
required to change it on next login. v1 skips this; the admin tells the
user out-of-band to change immediately. Add `User.passwordResetRequired:
Boolean` and a gate on `changePassword` in v2.

### Open Question 4 — Static lint to keep passwords out of spans

A custom clippy lint that forbids `tracing::Span::record("password", ...)`
or `tracing::field::display(password)` would catch logging mistakes at
build time. Worth ~½ day if we hit a near-miss in code review.

### Open Question 5 — API keys for ETL services

A future DES-007 will cover machine-to-machine credentials (issued to ETL
services, monitoring agents, etc.). Likely a separate `:ApiKey` node with
scoped permissions and rotation. v1 ETL runs locally and bypasses HTTP
auth; revisit when ETL moves to a hosted scheduler.

## Build path

These slices land before any feature work past F3-01b:

| Slice | Scope |
|---|---|
| `EPIC001-F3-01c` | **Provider abstraction + local provider** — `IdentityProvider` trait, `ProviderRegistry`, `LocalProvider` (`:LocalCredential`, Argon2id, BMS-signed session JWT, login endpoint, password mutations, lockout). Bootstrap-admin env. Integration tests cover happy path + 5/8/8-then-success lockout. |
| `EPIC001-F3-01d` | **WorkOS provider** — `WorkOsProvider`, JWKS verification, `(providerId, subject)` join used end-to-end, per-provider auto-provisioning. Integration test uses a mock JWKS endpoint and a self-signed token to prove the issuer-dispatch and verification path. |
| (future) | One slice per added provider. |

## Related Documents

- [DES-001 — Foundational Architecture](DES-001-foundational-architecture.md)
  (§6 is now superseded — see DES-004 v6 changelog and DES-006 §Overview)
- [DES-004 — API Surface Design](DES-004-api-surface-design.md)
  (§14 authorization; this doc sources the `(providerId, subject)` pair
  that §14 joins `:User` on)
- [DES-005 — Discipline Modules](DES-005-discipline-modules.md)
  (the capabilities endpoint at `Query.capabilities` is the only
  unauthenticated GraphQL field; everything else requires a provider to
  produce a verified subject)
