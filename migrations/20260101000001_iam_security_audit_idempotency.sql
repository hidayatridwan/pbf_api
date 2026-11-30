-- S0.3 IAM, Security, Audit Hash-Chain & Idempotency (PLAN Sections 6.4 C-D, 7.1, 8.2, 9.1-9.2, 10)
-- All identifiers in English (Section 6.5). Business timestamps are UTC.

CREATE EXTENSION IF NOT EXISTS pgcrypto;

-- ---------------------------------------------------------------------------
-- Roles & permissions
-- ---------------------------------------------------------------------------
CREATE TABLE roles (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    is_system BOOLEAN NOT NULL DEFAULT FALSE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    deleted_at TIMESTAMPTZ
);

CREATE TABLE permissions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT,
    resource TEXT NOT NULL,
    action TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE role_permissions (
    role_id UUID NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission_id UUID NOT NULL REFERENCES permissions(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (role_id, permission_id)
);

-- ---------------------------------------------------------------------------
-- Users, role assignments, branch/warehouse scopes, MFA
-- branch_id / warehouse_id have no FK yet: branches/warehouses land in S0.4.
-- ---------------------------------------------------------------------------
CREATE TABLE users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username TEXT NOT NULL UNIQUE,
    email TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    full_name TEXT NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    last_login_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    deleted_at TIMESTAMPTZ
);
CREATE INDEX idx_users_username_lower ON users (LOWER(username));
CREATE INDEX idx_users_email_lower ON users (LOWER(email));

CREATE TABLE user_roles (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id UUID NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    PRIMARY KEY (user_id, role_id)
);

CREATE TABLE user_scopes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    branch_id UUID,
    warehouse_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    CONSTRAINT chk_user_scopes_target CHECK (branch_id IS NOT NULL OR warehouse_id IS NOT NULL)
);
CREATE UNIQUE INDEX uq_user_scopes_target
    ON user_scopes (user_id, COALESCE(branch_id, '00000000-0000-0000-0000-000000000000'::uuid), COALESCE(warehouse_id, '00000000-0000-0000-0000-000000000000'::uuid));
CREATE INDEX idx_user_scopes_user ON user_scopes (user_id);
CREATE INDEX idx_user_scopes_branch ON user_scopes (branch_id);

CREATE TABLE user_mfa (
    user_id UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    secret TEXT NOT NULL,
    is_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    confirmed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ---------------------------------------------------------------------------
-- Refresh tokens: stored only as SHA-256 hash, rotated on every use.
-- Reuse of a revoked/replaced token revokes the whole family (reuse detection).
-- ---------------------------------------------------------------------------
CREATE TABLE refresh_tokens (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    family_id UUID NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    replaced_by_id UUID REFERENCES refresh_tokens(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_refresh_tokens_family ON refresh_tokens (family_id);
CREATE INDEX idx_refresh_tokens_user ON refresh_tokens (user_id);

-- ---------------------------------------------------------------------------
-- Maker-checker / segregation-of-duties matrix (Q1)
-- ---------------------------------------------------------------------------
CREATE TABLE approval_matrices (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    document_type TEXT NOT NULL UNIQUE,
    maker_role_codes TEXT[] NOT NULL DEFAULT '{}',
    checker_role_codes TEXT[] NOT NULL DEFAULT '{}',
    requires_apj BOOLEAN NOT NULL DEFAULT FALSE,
    requires_mfa BOOLEAN NOT NULL DEFAULT FALSE,
    description TEXT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    deleted_at TIMESTAMPTZ
);

-- ---------------------------------------------------------------------------
-- Audit trail with cryptographic hash chain (Section 6.4 D, 8.3 invariant 6)
-- entry_hash = SHA256(prev_hash || canonical_payload). Genesis prev_hash is
-- 64 zero characters. sequence_no is the chain order.
-- ---------------------------------------------------------------------------
CREATE TABLE audit_logs (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sequence_no BIGINT NOT NULL UNIQUE,
    request_id TEXT,
    actor_user_id UUID,
    actor_username TEXT,
    actor_roles TEXT[] NOT NULL DEFAULT '{}',
    action TEXT NOT NULL,
    entity_type TEXT,
    entity_id TEXT,
    before_value JSONB,
    after_value JSONB,
    reason TEXT,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_audit_logs_actor ON audit_logs (actor_user_id, created_at);
CREATE INDEX idx_audit_logs_entity ON audit_logs (entity_type, entity_id);
CREATE INDEX idx_audit_logs_created ON audit_logs (created_at);

CREATE TABLE audit_checkpoints (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    from_sequence BIGINT NOT NULL,
    to_sequence BIGINT NOT NULL,
    checkpoint_hash TEXT NOT NULL,
    entry_count BIGINT NOT NULL,
    archive_reference TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID,
    CONSTRAINT chk_audit_checkpoints_range CHECK (from_sequence <= to_sequence)
);

-- ---------------------------------------------------------------------------
-- Idempotency records (D19, Section 9.1): same key + same payload returns the
-- first result; same key + different payload is rejected with 409.
-- ---------------------------------------------------------------------------
CREATE TABLE idempotency_records (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    idempotency_key TEXT NOT NULL,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    operation TEXT NOT NULL,
    payload_hash TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'in_progress' CHECK (status IN ('in_progress', 'completed', 'failed')),
    response_status INTEGER,
    response_body JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (user_id, operation, idempotency_key)
);
CREATE INDEX idx_idempotency_records_lookup ON idempotency_records (operation, idempotency_key);

-- ---------------------------------------------------------------------------
-- Seed: application roles (Section 11.1) and permissions
-- ---------------------------------------------------------------------------
INSERT INTO roles (code, name, description, is_system) VALUES
    ('super_admin', 'Super Admin', 'Full system administrator', TRUE),
    ('admin_cabang', 'Branch Admin', 'Branch administrator', TRUE),
    ('apj', 'Responsible Pharmacist (APJ)', 'Apoteker Penanggung Jawab', TRUE),
    ('purchasing', 'Purchasing', 'Procurement staff', TRUE),
    ('kepala_gudang', 'Warehouse Head', 'Head of warehouse', TRUE),
    ('petugas_gudang', 'Warehouse Staff', 'Warehouse operator', TRUE),
    ('sales', 'Sales', 'Sales staff', TRUE),
    ('sales_supervisor', 'Sales Supervisor', 'Sales supervisor', TRUE),
    ('finance', 'Finance', 'Finance staff', TRUE),
    ('accounting', 'Accounting', 'Accounting staff', TRUE),
    ('hr', 'Human Resources', 'HR staff', TRUE),
    ('pimpinan', 'Executive', 'Read-only executive reporting', TRUE)
ON CONFLICT (code) DO NOTHING;

INSERT INTO permissions (code, name, description, resource, action) VALUES
    ('users.create', 'Create users', 'Create user accounts', 'users', 'create'),
    ('users.read', 'Read users', 'List and view users', 'users', 'read'),
    ('users.update', 'Update users', 'Update user accounts', 'users', 'update'),
    ('users.delete', 'Delete users', 'Deactivate user accounts', 'users', 'delete'),
    ('roles.create', 'Create roles', 'Create roles', 'roles', 'create'),
    ('roles.read', 'Read roles', 'List and view roles', 'roles', 'read'),
    ('roles.update', 'Update roles', 'Update roles', 'roles', 'update'),
    ('roles.delete', 'Delete roles', 'Deactivate roles', 'roles', 'delete'),
    ('permissions.read', 'Read permissions', 'List permissions', 'permissions', 'read'),
    ('approval_matrices.create', 'Create approval matrices', 'Create approval matrices', 'approval_matrices', 'create'),
    ('approval_matrices.read', 'Read approval matrices', 'List approval matrices', 'approval_matrices', 'read'),
    ('approval_matrices.update', 'Update approval matrices', 'Update approval matrices', 'approval_matrices', 'update'),
    ('approval_matrices.delete', 'Delete approval matrices', 'Deactivate approval matrices', 'approval_matrices', 'delete'),
    ('audit_logs.read', 'Read audit logs', 'List audit logs', 'audit_logs', 'read'),
    ('audit_logs.verify', 'Verify audit chain', 'Verify audit hash chain integrity', 'audit_logs', 'verify'),
    ('approval.approve', 'Approve documents', 'Approve documents under maker-checker rules', 'approval', 'approve')
ON CONFLICT (code) DO NOTHING;

-- super_admin receives every permission.
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r CROSS JOIN permissions p WHERE r.code = 'super_admin'
ON CONFLICT DO NOTHING;

-- admin_cabang manages users/roles/matrices within its branch scope.
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r JOIN permissions p ON p.code IN (
    'users.create','users.read','users.update','users.delete',
    'roles.read','permissions.read',
    'approval_matrices.read','audit_logs.read'
) WHERE r.code = 'admin_cabang'
ON CONFLICT DO NOTHING;

-- apj and finance are high-risk roles (MFA required for approval/posting).
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r JOIN permissions p ON p.code IN ('approval.approve','audit_logs.read')
WHERE r.code IN ('apj','finance')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r JOIN permissions p ON p.code IN ('audit_logs.read')
WHERE r.code = 'pimpinan'
ON CONFLICT DO NOTHING;

-- Default maker-checker matrices (Q1). Maker must never equal checker.
INSERT INTO approval_matrices (document_type, maker_role_codes, checker_role_codes, requires_apj, requires_mfa, description) VALUES
    ('purchase_order', ARRAY['purchasing'], ARRAY['apj','admin_cabang'], TRUE, TRUE, 'Purchase order approval'),
    ('opening_inventory', ARRAY['petugas_gudang','kepala_gudang'], ARRAY['apj'], TRUE, TRUE, 'Opening inventory approval'),
    ('sales_order_special', ARRAY['sales'], ARRAY['apj','sales_supervisor'], TRUE, TRUE, 'Controlled product sales order approval'),
    ('stock_adjustment', ARRAY['petugas_gudang','kepala_gudang'], ARRAY['apj','kepala_gudang'], TRUE, TRUE, 'Stock adjustment approval'),
    ('quality_disposition', ARRAY['kepala_gudang'], ARRAY['apj'], TRUE, TRUE, 'Quality disposition by APJ'),
    ('destruction', ARRAY['kepala_gudang'], ARRAY['apj'], TRUE, TRUE, 'Destruction approval'),
    ('journal_entry', ARRAY['accounting'], ARRAY['finance'], FALSE, TRUE, 'Journal entry approval'),
    ('payroll', ARRAY['hr'], ARRAY['finance'], FALSE, TRUE, 'Payroll approval')
ON CONFLICT (document_type) DO NOTHING;

-- ---------------------------------------------------------------------------
-- Tamper evidence at the database-privilege level (Section 6.4 D):
-- the runtime application role must only SELECT/INSERT on audit_logs and
-- stock_ledger. Deployment creates that restricted role and grants:
--   GRANT SELECT, INSERT ON audit_logs TO <app_runtime_role>;
--   REVOKE UPDATE, DELETE, TRUNCATE ON audit_logs FROM <app_runtime_role>;
-- The statements below remove those privileges from PUBLIC as a baseline.
-- Hash-chain verification (POST /audit-logs/verify-chain) detects any direct
-- modification even by a database administrator.
-- ---------------------------------------------------------------------------
REVOKE UPDATE, DELETE, TRUNCATE ON audit_logs FROM PUBLIC;
REVOKE UPDATE, DELETE, TRUNCATE ON audit_checkpoints FROM PUBLIC;
