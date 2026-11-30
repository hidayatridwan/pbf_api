-- Development-only runtime role. Production must create this role through
-- its secret manager / provisioning process, not with a checked-in password.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'pbf_runtime') THEN
        CREATE ROLE pbf_runtime
            LOGIN
            PASSWORD 'pbf_runtime_dev_password'
            NOSUPERUSER NOCREATEDB NOCREATEROLE;
    END IF;
END
$$;
