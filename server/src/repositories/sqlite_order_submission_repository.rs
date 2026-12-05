// ============================================================================
// imports
// ============================================================================

use std::sync::Arc;
use std::sync::Mutex;

use chrono::DateTime;
use chrono::Utc;
use rusqlite::Connection;
use rusqlite::params;
use uuid::Uuid;

use super::RepositoryError;
use super::sqlite_connection::configure_file_connection;

// ============================================================================
// definitions
// ============================================================================

///
/// 命令の確定の履歴（追記用）の構造体
///
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NewOrderSubmission {
    pub game_uuid: Uuid,
    /// 命令を確定したユーザー（視点変更中は切り替え先のユーザー）
    pub user_uuid: Uuid,
    /// 視点変更で実際に操作したユーザー（視点変更していなければ `None`）
    pub actor_user_uuid: Option<Uuid>,
    /// 担当国の記号（分からないとき・担当国がないときは `None`）
    pub power: Option<String>,
    pub season: String,
    pub phase_kind: String,
    /// リクエストボディの `orders`（JSON）
    pub orders_json: String,
    /// 返した HTTP ステータス
    pub status: u16,
    /// 失敗したときのエラーコード（成功なら `None`）
    pub error_code: Option<String>,
    pub created_at: DateTime<Utc>,
}

///
/// 命令の確定の履歴の構造体
///
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrderSubmissionRecord {
    pub id: i64,
    pub game_uuid: Uuid,
    pub user_uuid: Uuid,
    pub actor_user_uuid: Option<Uuid>,
    pub power: Option<String>,
    pub season: String,
    pub phase_kind: String,
    pub orders_json: String,
    pub status: u16,
    pub error_code: Option<String>,
    pub created_at: DateTime<Utc>,
}

///
/// SQLite 用の命令の確定の履歴リポジトリ構造体（メイン DB に置く）
///
#[derive(Clone)]
pub(crate) struct SqliteOrderSubmissionRepository {
    connection: Arc<Mutex<Connection>>,
}

/// SQLite 用の命令の確定の履歴リポジトリ構造体の実装
impl SqliteOrderSubmissionRepository {
    ///
    /// new 関数
    ///
    pub(crate) fn new(database_path: &str) -> Result<Self, RepositoryError> {
        let connection =
            Connection::open(database_path).map_err(|error| RepositoryError::Unavailable(format!("open sqlite: {}", error)))?;
        configure_file_connection(&connection)?;

        let repository = Self {
            connection: Arc::new(Mutex::new(connection)),
        };
        repository.init_schema()?;
        Ok(repository)
    }

    ///
    /// テスト用のインメモリリポジトリを生成する
    ///
    #[cfg(test)]
    pub(crate) fn new_in_memory() -> Result<Self, RepositoryError> {
        let connection = Connection::open_in_memory()
            .map_err(|error| RepositoryError::Unavailable(format!("open sqlite in memory: {}", error)))?;

        let repository = Self {
            connection: Arc::new(Mutex::new(connection)),
        };
        repository.init_schema()?;
        Ok(repository)
    }

    /// スキーマを初期化する
    fn init_schema(&self) -> Result<(), RepositoryError> {
        let sql = r#"
            CREATE TABLE IF NOT EXISTS order_submissions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_uuid TEXT NOT NULL,
                user_uuid TEXT NOT NULL,
                actor_user_uuid TEXT,
                power TEXT,
                season TEXT NOT NULL,
                phase_kind TEXT NOT NULL,
                orders_json TEXT NOT NULL,
                status INTEGER NOT NULL,
                error_code TEXT,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_order_submissions_game_uuid ON order_submissions(game_uuid, id);
        "#;

        self.lock()?
            .execute_batch(sql)
            .map_err(|error| RepositoryError::Unavailable(format!("create order_submissions table: {}", error)))
    }

    /// 接続のロックを取る
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, RepositoryError> {
        self.connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))
    }

    ///
    /// 命令の確定の履歴を 1 行足し、その連番を返す
    ///
    pub(crate) fn insert(&self, submission: &NewOrderSubmission) -> Result<i64, RepositoryError> {
        let connection = self.lock()?;
        connection
            .execute(
                r#"
                INSERT INTO order_submissions (
                    game_uuid,
                    user_uuid,
                    actor_user_uuid,
                    power,
                    season,
                    phase_kind,
                    orders_json,
                    status,
                    error_code,
                    created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                "#,
                params![
                    submission.game_uuid.to_string(),
                    submission.user_uuid.to_string(),
                    submission.actor_user_uuid.map(|uuid| uuid.to_string()),
                    submission.power,
                    submission.season,
                    submission.phase_kind,
                    submission.orders_json,
                    i64::from(submission.status),
                    submission.error_code,
                    submission.created_at.to_rfc3339(),
                ],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("insert order submission: {}", error)))?;
        Ok(connection.last_insert_rowid())
    }

    ///
    /// 卓の命令の確定の履歴を新しい順（連番の降順）で返す
    ///
    /// `season` を指定した場合はそのシーズンの履歴だけ返す（大文字・小文字は区別しない）。
    ///
    pub(crate) fn find_by_game(
        &self,
        game_uuid: Uuid,
        season: Option<&str>,
    ) -> Result<Vec<OrderSubmissionRecord>, RepositoryError> {
        let connection = self.lock()?;
        let mut stmt = connection
            .prepare(
                r#"
                SELECT id, game_uuid, user_uuid, actor_user_uuid, power, season, phase_kind,
                       orders_json, status, error_code, created_at
                FROM order_submissions
                WHERE game_uuid = ?1
                  AND (?2 IS NULL OR LOWER(season) = LOWER(?2))
                ORDER BY id DESC
                "#,
            )
            .map_err(|error| RepositoryError::Unavailable(format!("prepare order submissions: {}", error)))?;

        let rows = stmt
            .query_map(params![game_uuid.to_string(), season.map(str::trim)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(|error| RepositoryError::Unavailable(format!("query order submissions: {}", error)))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| RepositoryError::Unavailable(format!("collect order submissions: {}", error)))?;

        rows.into_iter()
            .map(
                |(
                    id,
                    game_uuid,
                    user_uuid,
                    actor_user_uuid,
                    power,
                    season,
                    phase_kind,
                    orders_json,
                    status,
                    error_code,
                    created_at,
                )| {
                    Ok(OrderSubmissionRecord {
                        id,
                        game_uuid: parse_uuid(&game_uuid)?,
                        user_uuid: parse_uuid(&user_uuid)?,
                        actor_user_uuid: actor_user_uuid.as_deref().map(parse_uuid).transpose()?,
                        power,
                        season,
                        phase_kind,
                        orders_json,
                        status: u16::try_from(status)
                            .map_err(|_| RepositoryError::Unavailable(format!("invalid status: {}", status)))?,
                        error_code,
                        created_at: DateTime::parse_from_rfc3339(&created_at)
                            .map_err(|error| RepositoryError::Unavailable(format!("invalid created_at: {}", error)))?
                            .with_timezone(&Utc),
                    })
                },
            )
            .collect()
    }
}

/// UUID の文字列を解釈する
fn parse_uuid(text: &str) -> Result<Uuid, RepositoryError> {
    Uuid::parse_str(text).map_err(|error| RepositoryError::Unavailable(format!("invalid uuid '{}': {}", text, error)))
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn submission(game_uuid: Uuid, season: &str, status: u16) -> NewOrderSubmission {
        NewOrderSubmission {
            game_uuid,
            user_uuid: Uuid::now_v7(),
            actor_user_uuid: None,
            power: Some("f".to_string()),
            season: season.to_string(),
            phase_kind: "main".to_string(),
            orders_json: "[]".to_string(),
            status,
            error_code: None,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn insert_and_find_by_game_returns_newest_first() {
        let repository = SqliteOrderSubmissionRepository::new_in_memory().expect("repository");
        let game_uuid = Uuid::now_v7();
        let mut first = submission(game_uuid, "1901s", 200);
        first.actor_user_uuid = Some(Uuid::now_v7());
        let mut second = submission(game_uuid, "1901s", 400);
        second.error_code = Some("invalid_order".to_string());
        second.power = None;
        let first_id = repository.insert(&first).expect("insert");
        let second_id = repository.insert(&second).expect("insert");
        repository
            .insert(&submission(Uuid::now_v7(), "1901s", 200))
            .expect("insert other game");

        let records = repository.find_by_game(game_uuid, None).expect("find");

        assert_eq!(records.iter().map(|r| r.id).collect::<Vec<_>>(), vec![second_id, first_id]);
        assert_eq!(records[0].status, 400);
        assert_eq!(records[0].error_code.as_deref(), Some("invalid_order"));
        assert_eq!(records[0].power, None);
        assert_eq!(records[1].user_uuid, first.user_uuid);
        assert_eq!(records[1].actor_user_uuid, first.actor_user_uuid);
        assert_eq!(records[1].created_at.timestamp(), first.created_at.timestamp());
    }

    #[test]
    fn find_by_game_filters_by_season() {
        let repository = SqliteOrderSubmissionRepository::new_in_memory().expect("repository");
        let game_uuid = Uuid::now_v7();
        repository.insert(&submission(game_uuid, "1901s", 200)).expect("insert");
        repository.insert(&submission(game_uuid, "1901f", 200)).expect("insert");

        let records = repository.find_by_game(game_uuid, Some("1901F")).expect("find");

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].season, "1901f");
    }
}
