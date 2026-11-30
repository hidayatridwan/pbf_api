//! Architecture contract test (Section 6.4 A): inner layers of the
//! reference `system` module must not depend on transport or infrastructure
//! technology. This keeps the Hexagonal/Clean dependency direction honest
//! as new modules copy the same layout.

use std::path::PathBuf;

fn read_module_file(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

#[test]
fn test_domain_and_application_layers_do_not_depend_on_axum_or_sqlx() {
    for relative in [
        "src/modules/system/domain.rs",
        "src/modules/system/application.rs",
        "src/modules/iam/domain.rs",
        "src/modules/iam/application.rs",
    ] {
        let source = read_module_file(relative).to_lowercase();
        for forbidden in ["use axum", "use sqlx", "axum::", "sqlx::", "pgpool"] {
            assert!(
                !source.contains(forbidden),
                "{relative} must not reference '{forbidden}' (Section 6.4 A)"
            );
        }
    }
}

#[test]
fn test_handler_layer_contains_no_sql() {
    for relative in [
        "src/modules/system/handler.rs",
        "src/modules/iam/handler.rs",
    ] {
        let source = read_module_file(relative).to_lowercase();
        for forbidden in ["sqlx::query", "select ", "insert into", "update "] {
            assert!(
                !source.contains(forbidden),
                "{relative} must not contain SQL ('{forbidden}')"
            );
        }
    }
}

#[test]
fn test_infrastructure_adapter_implements_application_port() {
    let source = read_module_file("src/modules/system/infrastructure.rs");
    assert!(source.contains("DatabaseHealthPort"));
    assert!(source.contains("SqlxDatabaseHealthAdapter"));
}
