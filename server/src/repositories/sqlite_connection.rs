// ============================================================================
// imports
// ============================================================================

use std::time::Duration;

use rusqlite::Connection;

use super::RepositoryError;

// ============================================================================
// definitions
// ============================================================================

/// ロック待ちの上限時間
///
/// WAL モードでも書き込み同士は待ち合わせるため、rusqlite のデフォルト（5 秒）より長めに取る。
pub(super) const BUSY_TIMEOUT: Duration = Duration::from_secs(15);

///
/// ファイルの DB 接続を設定する
///
/// - `journal_mode = WAL`: 読み込みが書き込みに止められないようにする（DB ファイル単位で永続化される）
/// - `synchronous = NORMAL`: WAL ではこれで十分安全で、書き込みが速くなる（接続単位の設定）
/// - `busy_timeout`: ロック待ちの上限時間（接続単位の設定）
///
/// インメモリ DB は WAL にできないため、この関数は使わないこと。
///
pub(super) fn configure_file_connection(connection: &Connection) -> Result<(), RepositoryError> {
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(|error| RepositoryError::Unavailable(format!("set busy_timeout: {}", error)))?;

    let journal_mode: String = connection
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(|error| RepositoryError::Unavailable(format!("set journal_mode: {}", error)))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        return Err(RepositoryError::Unavailable(format!(
            "set journal_mode: expected wal but got {}",
            journal_mode
        )));
    }

    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(|error| RepositoryError::Unavailable(format!("set synchronous: {}", error)))?;

    Ok(())
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;
    use crate::repositories::GameRepository;
    use crate::repositories::NewUser;
    use crate::repositories::SqliteGameRepository;
    use crate::repositories::SqliteMessageRepository;
    use crate::repositories::SqliteUserRepository;
    use crate::repositories::UserRepository;

    /// テスト用の一時 DB ファイル（破棄時に -wal / -shm ごと削除する）
    struct TempDb {
        path: PathBuf,
    }

    impl TempDb {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("moe3_server_test_{}.sqlite3", uuid::Uuid::new_v4()));
            Self { path }
        }

        fn path_str(&self) -> &str {
            self.path.to_str().expect("temp path should be valid unicode")
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{}", self.path_str(), suffix));
            }
        }
    }

    fn journal_mode(path: &str) -> String {
        let connection = Connection::open(path).expect("open should succeed");
        connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal_mode should be readable")
    }

    #[test]
    fn game_repository_new_enables_wal() {
        let db = TempDb::new();
        SqliteGameRepository::new(db.path_str()).expect("repository should initialize");
        assert_eq!(journal_mode(db.path_str()), "wal");
    }

    #[test]
    fn user_repository_new_enables_wal() {
        let db = TempDb::new();
        SqliteUserRepository::new(db.path_str()).expect("repository should initialize");
        assert_eq!(journal_mode(db.path_str()), "wal");
    }

    #[test]
    fn message_repository_enables_wal() {
        let db = TempDb::new();
        let repository = SqliteMessageRepository::new(db.path_str());
        repository
            .find_read_state(uuid::Uuid::now_v7(), uuid::Uuid::now_v7())
            .expect("find should succeed");
        assert_eq!(journal_mode(db.path_str()), "wal");
    }

    #[test]
    fn configure_file_connection_sets_synchronous_and_busy_timeout() {
        let db = TempDb::new();
        let connection = Connection::open(db.path_str()).expect("open should succeed");
        configure_file_connection(&connection).expect("configure should succeed");

        // synchronous: NORMAL = 1
        let synchronous: i64 = connection
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .expect("synchronous should be readable");
        assert_eq!(synchronous, 1);

        let busy_timeout: i64 = connection
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .expect("busy_timeout should be readable");
        assert_eq!(busy_timeout, BUSY_TIMEOUT.as_millis() as i64);
    }

    /// 外部の接続が読み込みトランザクションを開いたままでも、
    /// ユーザー用の接続の書き込みと卓用の接続の読み込みが待たずに成功する（`database is locked` の再現テスト）
    #[test]
    fn write_and_read_do_not_wait_for_external_reader() {
        let db = TempDb::new();
        let user_repository = SqliteUserRepository::new(db.path_str()).expect("user repository should initialize");
        let game_repository = SqliteGameRepository::new(db.path_str()).expect("game repository should initialize");
        user_repository
            .insert(NewUser {
                uuid: uuid::Uuid::now_v7(),
                discord_user_id: "1001".to_string(),
                username: "nemu".to_string(),
                global_name: None,
                avatar_hash: None,
                avatar_url: None,
                access_token: "token-1".to_string(),
            })
            .expect("insert should succeed");

        // 外部ツールが読み込みトランザクションを開いたままにしている状況
        let external = Connection::open(db.path_str()).expect("open should succeed");
        external.execute_batch("BEGIN").expect("begin should succeed");
        let _: i64 = external
            .query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
            .expect("external read should succeed");

        let started = Instant::now();
        let updated = user_repository
            .update_last_access_at_by_access_token("token-1", chrono::Utc::now())
            .expect("write should succeed while external reader is open");
        assert!(updated);
        game_repository
            .find_all_active()
            .expect("read should succeed while external reader is open");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "write and read should not wait for locks: {:?}",
            started.elapsed()
        );

        external.execute_batch("COMMIT").expect("commit should succeed");
    }
}
