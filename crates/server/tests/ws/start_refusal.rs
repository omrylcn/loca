//! What the binary refuses to start as: with REQUIRE_ADMIN_TOKEN (the
//! container image sets it) a server without a root key ends at once and
//! says why, before it opens a database or a port.
use super::*;

#[tokio::test]
async fn an_image_without_a_root_key_does_not_start_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("never.db");
    for missing in [None, Some("")] {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_room-server"));
        command
            .env("PORT", "0")
            .env("DB_PATH", &db)
            .env("REQUIRE_ADMIN_TOKEN", "1")
            .env_remove("ADMIN_TOKEN")
            .kill_on_drop(true);
        if let Some(empty) = missing {
            command.env("ADMIN_TOKEN", empty);
        }
        let ended = tokio::time::timeout(ASYNC_STATE_HANG_GUARD, command.output())
            .await
            .expect("the server kept running without a root key")
            .unwrap();
        assert_eq!(ended.status.code(), Some(2));
        let said = [ended.stdout, ended.stderr].concat();
        assert!(String::from_utf8_lossy(&said).contains("ADMIN_TOKEN is not set"));
        assert!(!db.exists(), "it opened the database first");
    }
}
