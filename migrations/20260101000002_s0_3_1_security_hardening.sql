-- S0.3.1 Security hardening (review findings 1-15).
-- Adds session versioning, atomic refresh-token metadata, one-time MFA
-- challenges, idempotency leases, audit branch context, case-insensitive
-- identity uniqueness, and database runtime-role privileges.

-- ---------------------------------------------------------------------------
-- Session versioning: bumping this value invalidates every access token
-- issued before the change (role/scope/password/deactivation).
-- ---------------------------------------------------------------------------
ALTER TABLE users
    ADD COLUMN session_version BIGINT NOT NULL DEFAULT 0;

-- Persist whether the refresh-token family completed MFA. A refresh must
-- carry this forward, never recompute it from the user's current settings.
ALTER TABLE refresh_tokens
    ADD COLUMN mfa_verified BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE user_mfa
    ADD COLUMN last_totp_step BIGINT NOT NULL DEFAULT 0;

-- ---------------------------------------------------------------------------
-- One-time MFA challenge tokens (jti is consumed exactly once).
-- ---------------------------------------------------------------------------
CREATE TABLE mfa_challenges (
    jti UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_mfa_challenges_user ON mfa_challenges (user_id, created_at);

-- ---------------------------------------------------------------------------
-- Idempotency lease: an in-progress row older than the lease may be retried
-- instead of remaining stuck forever after a crash.
-- ---------------------------------------------------------------------------
ALTER TABLE idempotency_records
    ADD COLUMN locked_until TIMESTAMPTZ NOT NULL DEFAULT (NOW() + INTERVAL '2 minutes');

-- ---------------------------------------------------------------------------
-- Audit branch context for scoped audit-log reads.
-- ---------------------------------------------------------------------------
ALTER TABLE audit_logs
    ADD COLUMN branch_id UUID;
CREATE INDEX idx_audit_logs_branch ON audit_logs (branch_id, created_at);

-- Checkpoints are signed with a key held outside PostgreSQL, so a DBA cannot
-- forge a replacement checkpoint after altering audit rows.
ALTER TABLE audit_checkpoints
    ADD COLUMN signature TEXT;

-- ---------------------------------------------------------------------------
-- Case-insensitive identity uniqueness must match the login lookup.
-- ---------------------------------------------------------------------------
DROP INDEX IF EXISTS idx_users_username_lower;
DROP INDEX IF EXISTS idx_users_email_lower;
CREATE UNIQUE INDEX uq_users_username_lower ON users (LOWER(username));
CREATE UNIQUE INDEX uq_users_email_lower ON users (LOWER(email));

-- ---------------------------------------------------------------------------
-- Runtime database role: application reads/writes data but cannot mutate or
-- delete the append-only audit tables. The role is created NOLOGIN here so a
-- migration role without CREATEROLE can still apply this migration when the
-- deployment pre-creates it; deployment grants LOGIN separately.
-- ---------------------------------------------------------------------------
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'pbf_runtime') THEN
        BEGIN
            CREATE ROLE pbf_runtime NOLOGIN;
        EXCEPTION WHEN insufficient_privilege THEN
            RAISE NOTICE 'pbf_runtime not created: migration role lacks CREATEROLE';
        END;
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'pbf_runtime') THEN
        EXECUTE 'GRANT USAGE ON SCHEMA public TO pbf_runtime';
        EXECUTE 'GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO pbf_runtime';
        EXECUTE 'GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO pbf_runtime';
        EXECUTE 'REVOKE UPDATE, DELETE, TRUNCATE ON audit_logs FROM pbf_runtime';
        EXECUTE 'REVOKE UPDATE, DELETE, TRUNCATE ON audit_checkpoints FROM pbf_runtime';
        EXECUTE 'GRANT SELECT, INSERT ON audit_logs, audit_checkpoints TO pbf_runtime';
        IF to_regclass('public._sqlx_migrations') IS NOT NULL THEN
            EXECUTE 'REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON _sqlx_migrations FROM pbf_runtime';
            EXECUTE 'GRANT SELECT ON _sqlx_migrations TO pbf_runtime';
        END IF;
        EXECUTE 'ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO pbf_runtime';
        EXECUTE 'ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT USAGE, SELECT ON SEQUENCES TO pbf_runtime';
    END IF;
END
$$;
