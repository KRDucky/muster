# Interconnect 1.1: Instance Signing Key Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give an instance an Ed25519 signing key that proves its `instanceId`, publish it in a separate opt-in document, and rotate it with a signed continuity statement.

**Architecture:** A new `interconnect` module owns an `instance_keys` table and an `interconnect_policy` column on `instance_settings`. The key is created when an administrator turns Interconnect on, never otherwise. Public keys are published at `/.well-known/muster-interconnect`, which is separate from the directory manifest `/.well-known/muster`, so being peerable never lists an instance (decision D4).

**Tech Stack:** Rust, axum, sqlx/PostgreSQL, `ed25519-dalek` 3 (in tree, `zeroize`), `getrandom` (in tree), `base64` URL_SAFE_NO_PAD (in tree). No new dependencies.

**Spec:** `docs/backend/INTERCONNECT.md` §5 "Instance identity"; Weft card "Interconnect 1.1".

## Global Constraints

- No new crates; no custom cryptography (keys from 32 `getrandom` bytes via `SigningKey::from_bytes`; verification with `verify_strict`).
- Licence policy unchanged (`cargo deny check licenses`).
- Migration `0039_interconnect_keys.sql` (0037 and 0038 were taken by #62 and #65).
- Default policy `disabled`. With `disabled`, no key is created and `/.well-known/muster-interconnect` answers `404`.
- Policies accepted in this card: `disabled`, `approved` (approved peers only, D10). Card 1.3 adds `restricted` and `public`.
- Enabling requires `MUSTER_PUBLIC_URL`; otherwise `409 public_url_required` and nothing changes.
- Private keys never appear in any response or log.
- Retiring overlap after a scheduled rotation: 7 days.
- Continuity statement, signed by the previous key, exact bytes (UTF-8, `\n`, no trailing newline):
  `muster-interconnect-key-rotation-v1\n<instanceId>\n<previousKeyId>\n<newKeyId>\n<newPublicKey base64url>`
- Every admin change is audited in the same transaction: `interconnect.policy.update`, `interconnect.key.rotate`.
- CI gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test -- --ignored`.

## Review Focus

1. Enabling without `MUSTER_PUBLIC_URL` → `409`, no key row, policy still `disabled`.
2. Disable then enable again → the same active key comes back; identity never silently changes.
3. Two enable requests at once → exactly one active key (partial unique index + row lock).
4. Rotating while `disabled` → `409 interconnect_disabled`.
5. No response body ever contains a private key (assert on the raw JSON of every endpoint).

---

### Task 1: Key storage and continuity statements

**Files:**
- Create: `server/migrations/0039_interconnect_keys.sql`
- Create: `server/src/interconnect/mod.rs` (module doc, `router()`, re-exports)
- Create: `server/src/interconnect/keys.rs`
- Modify: `server/src/lib.rs` (declare `pub mod interconnect;`)

**Interfaces:**
- Produces:
  - `pub(crate) fn generate() -> anyhow::Result<SigningKey>`
  - `pub fn continuity_message(instance_id: Uuid, previous: Uuid, new: Uuid, new_public: &[u8; 32]) -> Vec<u8>`
  - `pub fn verify_continuity(instance_id: Uuid, previous_public: &[u8; 32], previous: Uuid, new: Uuid, new_public: &[u8; 32], signature: &[u8; 64]) -> bool`
  - `pub(crate) async fn active(db: &PgPool) -> sqlx::Result<Option<(Uuid, SigningKey)>>`
  - `pub(crate) async fn ensure_active(tx: &mut Transaction<'_, Postgres>) -> anyhow::Result<Uuid>` (returns the existing active key id or creates one)
  - `pub(crate) async fn rotate(tx: &mut Transaction<'_, Postgres>, instance_id: Uuid, compromised: bool) -> anyhow::Result<Uuid>`
  - `pub(crate) async fn published(db: &PgPool) -> sqlx::Result<Vec<PublishedKey>>`, where `PublishedKey { id, algorithm: "ed25519", public_key (base64url), status: "active"|"retiring", created_at, retires_at: Option, continuity: Option<{ previous_key_id, signature (base64url) }> }`, camelCase, RFC 3339.

Schema:

```sql
ALTER TABLE instance_settings
    ADD COLUMN interconnect_policy text NOT NULL DEFAULT 'disabled'
        CHECK (interconnect_policy IN ('disabled', 'approved'));

CREATE TABLE instance_keys (
    id uuid PRIMARY KEY,
    public_key bytea NOT NULL UNIQUE CHECK (octet_length(public_key) = 32),
    private_key bytea NOT NULL CHECK (octet_length(private_key) = 32),
    status text NOT NULL CHECK (status IN ('active', 'retiring', 'revoked')),
    created_at timestamptz NOT NULL DEFAULT now(),
    retires_at timestamptz,
    revoked_at timestamptz,
    previous_key_id uuid REFERENCES instance_keys (id),
    continuity_signature bytea CHECK (octet_length(continuity_signature) = 64),
    CHECK ((previous_key_id IS NULL) = (continuity_signature IS NULL))
);
CREATE UNIQUE INDEX instance_keys_one_active ON instance_keys ((true)) WHERE status = 'active';
```

- [ ] **Step 1: Write failing unit tests in `keys.rs`**
  - `continuity_message_is_exact`: for fixed UUIDs and key bytes, equals the constraint's format byte for byte.
  - `continuity_round_trip`: sign with key A over B's data → `verify_continuity` is `true`; flip one bit of the signature, the instance id, or the new key → `false`.
  - `generated_keys_differ`: two `generate()` calls give different public keys.
- [ ] **Step 2: Run** `cargo test interconnect::keys` → FAIL (module missing).
- [ ] **Step 3: Implement** the migration and the pure functions above. `rotate`: lock the active row `FOR UPDATE`; insert the new key as `active` with `previous_key_id` and the signature unless `compromised`; set the old row `retiring` with `retires_at = now() + interval '7 days'`, or `revoked` with `revoked_at = now()` when compromised (and then store no continuity). `published` returns `active` keys and `retiring` keys whose `retires_at > now()`, newest first. `ensure_active` takes `SELECT … FOR UPDATE` on `instance_settings` first so concurrent enables serialise.
- [ ] **Step 4: Run** `cargo test interconnect::keys` → PASS; `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** `Add instance signing keys and continuity statements (Interconnect 1.1)`.

### Task 2: Admin API for the policy and rotation

**Files:**
- Create: `server/src/interconnect/admin.rs`
- Modify: `server/src/interconnect/mod.rs` (routes), `server/src/lib.rs` (merge `interconnect::router()`), `server/tests/http.rs`

**Interfaces:**
- Consumes: Task 1 `ensure_active`, `rotate`, `published`; `auth::InstanceAdmin`; `audit::record`.
- Produces routes:
  - `GET /api/v1/admin/interconnect` → `{ policy, publicUrl: string|null, keys: PublishedKey[] }`
  - `PUT /api/v1/admin/interconnect` body `{ policy }` → same shape. `policy` outside the two values → `422` with `fields.policy`. Non-`disabled` without public origin → `409 public_url_required`. Enabling calls `ensure_active`.
  - `POST /api/v1/admin/interconnect/keys/rotate` body `{ compromised: bool }` → same shape. `409 interconnect_disabled` when the policy is `disabled`.

- [ ] **Step 1: Write failing `#[ignore]` integration tests in `tests/http.rs`** (each cleans up its rows and resets the policy to `disabled`):
  - `interconnect_enable_needs_public_url`: harness without public URL; `PUT {policy:"approved"}` → `409`, `code == "public_url_required"`; `SELECT count(*) FROM instance_keys` unchanged.
  - `interconnect_enable_creates_one_key_and_reuses_it`: with public URL; enable → one `active` key; disable; enable → same key id.
  - `interconnect_concurrent_enable_one_key`: two enables via `tokio::join!` → exactly one `active` row.
  - `interconnect_rotate_scheduled_and_compromised`: rotate `{compromised:false}` → two keys, old `retiring`, new carries `continuity` that `verify_continuity` accepts; rotate `{compromised:true}` → previous active is `revoked` and absent from `keys`, new key has no `continuity`.
  - `interconnect_rotate_while_disabled`: `409`, `code == "interconnect_disabled"`.
  - `interconnect_admin_only`: non-admin → `403`; anonymous → `401`.
  - `interconnect_never_returns_private_key`: raw body of every response contains no base64url encoding of any `private_key` in the table.
  - `interconnect_actions_audited`: `admin_audit` rows with the two action names.
- [ ] **Step 2: Run** `DATABASE_URL=… cargo test --test http interconnect -- --ignored` → FAIL (404s).
- [ ] **Step 3: Implement** the handlers in `admin.rs`, following `instance.rs` (`ApiError` helpers, one transaction per change, audit target = `state.instance_id`).
- [ ] **Step 4: Run** the same command → PASS, then the full `cargo test -- --ignored`.
- [ ] **Step 5: Commit** `Let administrators turn Interconnect on and rotate its key`.

### Task 3: Publication, capability and docs

**Files:**
- Create: `server/src/interconnect/publish.rs`
- Modify: `server/src/capabilities.rs` (`"interconnect.identity"` in `FEATURES`), `server/tests/http.rs`, `docs/backend/API.md`, `docs/backend/INTERCONNECT.md`, `docs/backend/DEPLOYMENT.md`

**Interfaces:**
- Consumes: Task 1 `published`; `AppState` public origin and `instance_id`.
- Produces: `GET /.well-known/muster-interconnect` → `404` when `disabled`; otherwise `{ software: "muster", interconnect: { versions: ["1"] }, instanceId, origin, policy, keys: PublishedKey[] }` with `Cache-Control: public, max-age=300`.

- [ ] **Step 1: Write failing `#[ignore]` tests:**
  - `interconnect_document_hidden_when_disabled`: `404`.
  - `interconnect_document_lists_keys`: enabled → `200`, `instanceId` equals the harness id, `origin` equals the public URL, one key with a 32-byte base64url `publicKey`, cache header present.
  - `interconnect_document_drops_expired_retiring_key`: set an old key's `retires_at` to the past in SQL → not listed.
  - `interconnect_document_does_not_list_instance`: with `publicListing` false and Interconnect on, `/.well-known/muster` stays `404`.
  - capabilities test: `features` contains `interconnect.identity`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** `publish.rs`; add the feature name.
- [ ] **Step 4: Docs.** API.md: the three admin routes and the public document with exact shapes and error codes. INTERCONNECT.md: mark the instance key, publication path and D4/D10 as implemented in §2/§5/§10 ("Exists today" only for what this PR ships). DEPLOYMENT.md Backups: the dump now also holds the instance private key, so a leaked dump means rotating with `compromised: true`.
- [ ] **Step 5: Run** the full CI gate list from Global Constraints → all pass.
- [ ] **Step 6: Commit** `Publish the instance key at /.well-known/muster-interconnect`.
