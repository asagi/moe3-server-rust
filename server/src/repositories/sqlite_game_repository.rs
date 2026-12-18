// ============================================================================
// imports
// ============================================================================

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use chrono::NaiveDate;
use chrono::NaiveDateTime;
use chrono::Utc;
use rusqlite::Connection;
use rusqlite::Transaction;
use rusqlite::params;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::DurationType;
use super::FaceType;
use super::Game;
use super::GameRepository;
use super::GameStatus;
use super::GameStatusFilter;
use super::GameSummary;
use super::NewGame;
use super::Order;
use super::OrderKind;
use super::OrderStatus;
use super::Phase;
use super::PhaseKind;
use super::Player;
use super::Power;
use super::ProgressMode;
use super::Province;
use super::Regulation;
use super::RepositoryError;
use super::Territory;
use super::Unit;
use super::sqlite_connection::configure_file_connection;

// ============================================================================
// definitions
// ============================================================================

///
/// SQLite 用の卓リポジトリ構造体
///
#[derive(Clone)]
pub(crate) struct SqliteGameRepository {
    connection: Arc<Mutex<Connection>>,
}

/// SQLite 用の卓リポジトリ構造体の実装
impl SqliteGameRepository {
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
            CREATE TABLE IF NOT EXISTS games (
                uuid TEXT PRIMARY KEY,
                game_number INTEGER,
                keyword TEXT,
                comment TEXT,
                regulation_face_type INTEGER NOT NULL,
                regulation_progress_mode INTEGER NOT NULL,
                regulation_duration_type INTEGER NOT NULL,
                regulation_start_date TEXT NOT NULL,
                regulation_first_period_hour INTEGER NOT NULL,
                regulation_daily_update_minutes INTEGER,
                status TEXT NOT NULL DEFAULT 'preparing',
                is_draw INTEGER NOT NULL DEFAULT 0,
                is_solo INTEGER NOT NULL DEFAULT 0,
                next_update TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS game_players (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_uuid TEXT NOT NULL,
                user_uuid TEXT NOT NULL,
                power INTEGER,
                is_accepting_draw INTEGER NOT NULL,
                progress_consented INTEGER NOT NULL DEFAULT 0,
                is_idle INTEGER NOT NULL DEFAULT 0,
                is_owner INTEGER NOT NULL,
                requested_power INTEGER
            );

            CREATE TABLE IF NOT EXISTS game_phases (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                game_uuid TEXT NOT NULL,
                phase_index INTEGER NOT NULL,
                phase_year INTEGER NOT NULL,
                phase_kind TEXT NOT NULL,
                units TEXT NOT NULL,
                territories TEXT NOT NULL,
                standoff_codes TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(game_uuid, phase_index)
            );

            CREATE TABLE IF NOT EXISTS game_phase_orders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                phase_id INTEGER NOT NULL,
                order_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_game_players_game_uuid ON game_players(game_uuid);
            CREATE INDEX IF NOT EXISTS idx_game_players_user_uuid ON game_players(user_uuid);
            CREATE UNIQUE INDEX IF NOT EXISTS idx_game_players_game_uuid_user_uuid ON game_players(game_uuid, user_uuid);
        "#;

        self.connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?
            .execute_batch(sql)
            .map_err(|error| RepositoryError::Unavailable(format!("create game tables: {}", error)))?;

        self.add_game_players_is_idle_column()?;
        self.add_games_daily_update_minutes_column()?;
        self.add_games_comment_column()?;
        self.migrate_ready_phase_initial_territories()?;
        self.migrate_release_eliminated_power_territories()?;
        self.migrate_closed_game_results()?;

        Ok(())
    }

    ///
    /// 既存 DB の game_players に is_idle 列が無い場合は追加する
    ///
    fn add_game_players_is_idle_column(&self) -> Result<(), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let has_is_idle: bool = connection
            .query_row(
                "SELECT COUNT(*) > 0 FROM pragma_table_info('game_players') WHERE name = 'is_idle'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("inspect game_players table: {}", error)))?;
        if !has_is_idle {
            connection
                .execute("ALTER TABLE game_players ADD COLUMN is_idle INTEGER NOT NULL DEFAULT 0", [])
                .map_err(|error| RepositoryError::Unavailable(format!("add game_players.is_idle column: {}", error)))?;
        }

        Ok(())
    }

    ///
    /// 既存 DB の games に regulation_daily_update_minutes 列が無い場合は追加する
    ///
    /// 毎日の更新時刻（JST、0 時からの経過分）。NULL の卓（列を足す前に作った卓）は
    /// `regulation_first_period_hour` 時 0 分として読む。
    ///
    fn add_games_daily_update_minutes_column(&self) -> Result<(), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let has_column: bool = connection
            .query_row(
                "SELECT COUNT(*) > 0 FROM pragma_table_info('games') WHERE name = 'regulation_daily_update_minutes'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("inspect games table: {}", error)))?;
        if !has_column {
            connection
                .execute("ALTER TABLE games ADD COLUMN regulation_daily_update_minutes INTEGER", [])
                .map_err(|error| {
                    RepositoryError::Unavailable(format!("add games.regulation_daily_update_minutes column: {}", error))
                })?;
        }

        Ok(())
    }

    ///
    /// 既存 DB の games に comment 列が無い場合は追加する
    ///
    fn add_games_comment_column(&self) -> Result<(), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let has_column: bool = connection
            .query_row(
                "SELECT COUNT(*) > 0 FROM pragma_table_info('games') WHERE name = 'comment'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("inspect games table: {}", error)))?;
        if !has_column {
            connection
                .execute("ALTER TABLE games ADD COLUMN comment TEXT", [])
                .map_err(|error| RepositoryError::Unavailable(format!("add games.comment column: {}", error)))?;
        }

        Ok(())
    }

    ///
    /// 移行処理を 1 回だけ実行する
    ///
    /// 実行済みの記録を `schema_migrations` に残し、2 回目以降の起動では実行しない。
    /// `apply` には移行処理のトランザクションと実行時刻（RFC 3339）を渡す。
    ///
    fn run_migration_once<F>(&self, name: &str, apply: F) -> Result<(), RepositoryError>
    where
        F: FnOnce(&Transaction<'_>, &str) -> Result<(), RepositoryError>,
    {
        let mut connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let transaction = connection
            .transaction()
            .map_err(|error| RepositoryError::Unavailable(format!("begin migration transaction: {}", error)))?;

        transaction
            .execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS schema_migrations (
                    name TEXT PRIMARY KEY,
                    applied_at TEXT NOT NULL
                );
                "#,
            )
            .map_err(|error| RepositoryError::Unavailable(format!("create schema_migrations table: {}", error)))?;

        let applied: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name = ?1)",
                params![name],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("query schema_migrations: {}", error)))?;
        if applied {
            return Ok(());
        }

        let now = Utc::now().to_rfc3339();
        apply(&transaction, &now)?;

        transaction
            .execute(
                "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
                params![name, now],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("insert schema_migrations: {}", error)))?;

        transaction
            .commit()
            .map_err(|error| RepositoryError::Unavailable(format!("commit migration transaction: {}", error)))?;

        Ok(())
    }

    /// 開戦前夜の初期占領地に補給都市でない本国の陸地を加える移行処理の名前
    const MIGRATION_READY_INITIAL_TERRITORIES: &'static str = "20261125_04_ready_phase_initial_non_supply_territories";

    ///
    /// 最新フェイズが開戦前夜の卓に、補給都市でない本国の陸地 20 か所の占領情報を加える（1 回だけ実行する）
    ///
    /// - すでに開戦している卓（開戦前夜より後のフェイズを持つ卓）は変更しない。
    /// - 占領情報がすでにある地域（盤面の編集で別の国にしたものを含む）は上書きしない。
    /// - 実行済みの記録を `schema_migrations` に残し、2 回目以降の起動では実行しない
    ///   （移行後に盤面の編集で占領を外した地域が、再起動で戻らないようにするため）。
    ///
    fn migrate_ready_phase_initial_territories(&self) -> Result<(), RepositoryError> {
        self.run_migration_once(Self::MIGRATION_READY_INITIAL_TERRITORIES, |transaction, now| {
            // 最新フェイズ（phase_index が最大）を持つ行だけを取り出す
            let rows: Vec<(i64, String, String)> = {
                let mut statement = transaction
                    .prepare(
                        r#"
                        SELECT p.id, p.phase_kind, p.territories
                        FROM game_phases p
                        WHERE NOT EXISTS (
                            SELECT 1 FROM game_phases q
                            WHERE q.game_uuid = p.game_uuid AND q.phase_index > p.phase_index
                        )
                        "#,
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("prepare latest phases query: {}", error)))?;
                statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                    .map_err(|error| RepositoryError::Unavailable(format!("query latest phases: {}", error)))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| RepositoryError::Unavailable(format!("collect latest phases: {}", error)))?
            };

            for (phase_id, kind_text, territories_text) in rows {
                if !matches!(Self::deserialize_phase_kind(&kind_text)?, PhaseKind::Ready(_)) {
                    continue;
                }

                let mut territories = Self::deserialize_territories(&territories_text)?;
                let before = territories.len();
                for territory in Phase::initial_non_supply_territories() {
                    if territories.iter().all(|t| t.code() != territory.code()) {
                        territories.push(territory);
                    }
                }
                if territories.len() == before {
                    continue;
                }

                transaction
                    .execute(
                        "UPDATE game_phases SET territories = ?1, updated_at = ?2 WHERE id = ?3",
                        params![Self::serialize_territories(&territories), now, phase_id],
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("update ready phase territories: {}", error)))?;
            }

            Ok(())
        })
    }

    /// 滅亡した国の占領情報を外す移行処理の名前
    const MIGRATION_RELEASE_ELIMINATED_TERRITORIES: &'static str = "20261205_01_release_eliminated_power_territories";

    ///
    /// 保存済みのフェイズから、滅亡した国（ユニットも補給都市も持たない国）の占領情報を外す（1 回だけ実行する）
    ///
    /// - 滅亡したフェイズの結果から占領を外す今の進行処理に合わせ、最新フェイズだけでなく過去のフェイズも直す。
    /// - 開戦前夜はどの国も滅亡していない扱いのため変更しない。
    /// - 感想戦は直前のフェイズの盤面を引き継ぐため、ほかのフェイズと同じく直す。
    ///
    fn migrate_release_eliminated_power_territories(&self) -> Result<(), RepositoryError> {
        self.run_migration_once(Self::MIGRATION_RELEASE_ELIMINATED_TERRITORIES, |transaction, now| {
            let rows: Vec<(i64, i32, i32, String, String, String)> = {
                let mut statement = transaction
                    .prepare("SELECT id, phase_index, phase_year, phase_kind, units, territories FROM game_phases")
                    .map_err(|error| RepositoryError::Unavailable(format!("prepare phases query: {}", error)))?;
                statement
                    .query_map([], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
                    })
                    .map_err(|error| RepositoryError::Unavailable(format!("query phases: {}", error)))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| RepositoryError::Unavailable(format!("collect phases: {}", error)))?
            };

            for (phase_id, index, year, kind_text, units_text, territories_text) in rows {
                let kind = Self::deserialize_phase_kind(&kind_text)?;
                if matches!(kind, PhaseKind::Ready(_)) {
                    continue;
                }

                let mut phase = Phase {
                    game_number: None,
                    index,
                    year,
                    orders: Vec::new(),
                    units: Self::deserialize_units(&units_text)?,
                    territories: Self::deserialize_territories(&territories_text)?,
                    standoff_codes: Vec::new(),
                    kind,
                };
                if phase.release_territories_of_eliminated_powers().is_empty() {
                    continue;
                }

                transaction
                    .execute(
                        "UPDATE game_phases SET territories = ?1, updated_at = ?2 WHERE id = ?3",
                        params![Self::serialize_territories(&phase.territories), now, phase_id],
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("update phase territories: {}", error)))?;
            }

            Ok(())
        })
    }

    /// クローズ済みの卓の勝敗を埋める移行処理の名前
    const MIGRATION_CLOSED_GAME_RESULTS: &'static str = "20261215_01_closed_game_results";

    ///
    /// 勝敗のフラグが消えたクローズ済みの卓に、最終盤面から勝敗を埋める（1 回だけ実行する）
    ///
    /// - 以前の進行処理は感想戦の終了（クローズ）で `is_solo` / `is_draw` を消していたため、その卓を直す。
    /// - 最新フェイズ（感想戦。直前のフェイズの盤面を引き継ぐ）で、単独勝利に必要な補給都市数以上を
    ///   持つ国があれば単独勝利、なければ引き分けとする。
    /// - すでに勝敗のフラグがある卓は変更しない。
    ///
    fn migrate_closed_game_results(&self) -> Result<(), RepositoryError> {
        self.run_migration_once(Self::MIGRATION_CLOSED_GAME_RESULTS, |transaction, now| {
            let rows: Vec<(String, i32, i32, String, String)> = {
                let mut statement = transaction
                    .prepare(
                        r#"
                        SELECT g.uuid, p.phase_index, p.phase_year, p.phase_kind, p.territories
                        FROM games g
                        JOIN game_phases p
                            ON p.game_uuid = g.uuid
                            AND p.phase_index = (SELECT MAX(phase_index) FROM game_phases WHERE game_uuid = g.uuid)
                        WHERE g.status = 'closed' AND g.is_solo = 0 AND g.is_draw = 0
                        "#,
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("prepare closed games query: {}", error)))?;
                statement
                    .query_map([], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
                    })
                    .map_err(|error| RepositoryError::Unavailable(format!("query closed games: {}", error)))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| RepositoryError::Unavailable(format!("collect closed games: {}", error)))?
            };

            for (game_uuid, index, year, kind_text, territories_text) in rows {
                let phase = Phase {
                    game_number: None,
                    index,
                    year,
                    orders: Vec::new(),
                    units: Vec::new(),
                    territories: Self::deserialize_territories(&territories_text)?,
                    standoff_codes: Vec::new(),
                    kind: Self::deserialize_phase_kind(&kind_text)?,
                };
                let is_solo = phase.solo_power().is_some();

                transaction
                    .execute(
                        "UPDATE games SET is_solo = ?1, is_draw = ?2, updated_at = ?3 WHERE uuid = ?4",
                        params![is_solo as i32, !is_solo as i32, now, game_uuid],
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("update closed game result: {}", error)))?;
            }

            Ok(())
        })
    }

    /// ゲームステータスを文字列に変換する
    fn status_to_str(status: GameStatus) -> &'static str {
        match status {
            GameStatus::Preparing => "preparing",
            GameStatus::Ready => "ready",
            GameStatus::InProgress => "in_progress",
            GameStatus::Solo => "solo",
            GameStatus::Draw => "draw",
            GameStatus::Aborted => "aborted",
            GameStatus::Closed => "closed",
        }
    }

    /// 文字列をゲームステータスに変換する
    fn status_from_str(text: &str) -> Result<GameStatus, RepositoryError> {
        match text {
            "preparing" => Ok(GameStatus::Preparing),
            "ready" => Ok(GameStatus::Ready),
            "in_progress" => Ok(GameStatus::InProgress),
            "solo" => Ok(GameStatus::Solo),
            "draw" => Ok(GameStatus::Draw),
            "aborted" => Ok(GameStatus::Aborted),
            "closed" => Ok(GameStatus::Closed),
            _ => Err(RepositoryError::Unavailable(format!("unknown game status: {}", text))),
        }
    }

    /// Power を整数から変換する
    fn power_from_i32(value: i32) -> Result<Power, RepositoryError> {
        use strum::IntoEnumIterator;
        Power::iter()
            .find(|p| *p as i32 == value)
            .ok_or_else(|| RepositoryError::Unavailable(format!("invalid power value: {}", value)))
    }

    /// ゲームステータスを文字列に変換する
    fn serialize_status(status: GameStatus) -> String {
        Self::status_to_str(status).to_string()
    }

    /// フェイズの種類を文字列に変換する
    fn serialize_phase_kind(kind: &PhaseKind) -> Result<String, RepositoryError> {
        serde_json::to_string(kind).map_err(|error| RepositoryError::Unavailable(format!("serialize phase kind json: {}", error)))
    }

    /// 文字列をフェイズの種類に変換する
    fn deserialize_phase_kind(text: &str) -> Result<PhaseKind, RepositoryError> {
        serde_json::from_str(text)
            .map_err(|error| RepositoryError::Unavailable(format!("deserialize phase kind json: {}", error)))
    }

    /// ユニットの種類を文字列に変換する
    fn unit_kind_name(unit: &Unit) -> &'static str {
        if unit.is_fleet() { "fleet" } else { "army" }
    }

    /// ユニットを構築する
    fn build_unit(
        power: Power,
        location: Province,
        kind_name: &str,
        dislodged_from: Option<Province>,
        dislodged: bool,
    ) -> Result<Unit, RepositoryError> {
        let mut unit = match kind_name {
            "army" => Unit::new_army(power, location),
            "fleet" => Unit::new_fleet(power, location),
            _ => return Err(RepositoryError::Unavailable(format!("invalid unit kind: {}", kind_name))),
        };

        if dislodged {
            unit = unit.set_dislodged_from(dislodged_from);
        } else if dislodged_from.is_some() {
            return Err(RepositoryError::Unavailable(
                "unit has dislodged_from while dislodged=false".to_string(),
            ));
        }

        Ok(unit)
    }

    /// ユニットをペイロードに変換する
    fn unit_to_payload(unit: &Unit) -> UnitPayload {
        UnitPayload {
            power: unit.power,
            unit_kind: Self::unit_kind_name(unit).to_string(),
            location: unit.location.code_with_coast().to_string(),
            dislodged: unit.dislodged,
            dislodged_from: unit.dislodged_from.map(|province| province.code_with_coast().to_string()),
        }
    }

    /// ペイロードをユニットに変換する
    fn unit_from_payload(payload: &UnitPayload) -> Result<Unit, RepositoryError> {
        Self::build_unit(
            payload.power,
            Province::from_code(&payload.location)
                .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", payload.location)))?,
            &payload.unit_kind,
            match &payload.dislodged_from {
                Some(value) => Some(
                    Province::from_code(value)
                        .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", value)))?,
                ),
                None => None,
            },
            payload.dislodged,
        )
    }

    /// ユニットのリストを JSON 文字列に変換する
    fn serialize_units(units: &[Unit]) -> Result<String, RepositoryError> {
        let payloads = units.iter().map(Self::unit_to_payload).collect::<Vec<_>>();
        serde_json::to_string(&payloads).map_err(|error| RepositoryError::Unavailable(format!("serialize units json: {}", error)))
    }

    /// JSON 文字列をユニットのリストに変換する
    fn deserialize_units(text: &str) -> Result<Vec<Unit>, RepositoryError> {
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let payloads: Vec<UnitPayload> = serde_json::from_str(text)
            .map_err(|error| RepositoryError::Unavailable(format!("deserialize units json: {}", error)))?;

        payloads.iter().map(Self::unit_from_payload).collect::<Result<Vec<_>, _>>()
    }

    /// 命令を JSON 文字列に変換する
    fn serialize_order(order: &Order) -> Result<String, RepositoryError> {
        let kind = match order.kind {
            OrderKind::Hold(_) => OrderKindPayload::Hold,
            OrderKind::Move(move_order) => OrderKindPayload::Move {
                dest: move_order.dest.code_with_coast().to_string(),
                via_convoy: move_order.via_convoy,
            },
            OrderKind::Support(support_order) => OrderKindPayload::Support {
                target_unit: Self::unit_to_payload(&support_order.target_unit),
                target_dest: support_order
                    .target_dest
                    .map(|province| province.code_with_coast().to_string()),
            },
            OrderKind::Convoy(convoy_order) => OrderKindPayload::Convoy {
                target_unit: Self::unit_to_payload(&convoy_order.target_unit),
                target_dest: convoy_order.target_dest.code_with_coast().to_string(),
            },
            OrderKind::Retreat(retreat_order) => OrderKindPayload::Retreat {
                dest: retreat_order.dest.code_with_coast().to_string(),
            },
            OrderKind::Build(_) => OrderKindPayload::Build,
            OrderKind::Disband(_) => OrderKindPayload::Disband,
        };

        let payload = OrderPayload {
            power: order.power,
            unit: Self::unit_to_payload(&order.unit),
            dislodged_from: order.dislodged_from.map(|province| province.code_with_coast().to_string()),
            status: order.status,
            kind,
        };

        serde_json::to_string(&payload).map_err(|error| RepositoryError::Unavailable(format!("serialize order json: {}", error)))
    }

    /// JSON 文字列を命令に変換する
    fn deserialize_order(text: &str) -> Result<Order, RepositoryError> {
        let payload: OrderPayload = serde_json::from_str(text)
            .map_err(|error| RepositoryError::Unavailable(format!("deserialize order json: {}", error)))?;

        let OrderPayload {
            power,
            unit,
            dislodged_from,
            status,
            kind,
        } = payload;

        let unit = Self::unit_from_payload(&unit)?;

        let mut order = match kind {
            OrderKindPayload::Hold => Order::new_hold(power, unit),
            OrderKindPayload::Move { dest, via_convoy } => {
                let mut move_order = Order::new_move(
                    power,
                    unit,
                    Province::from_code(&dest)
                        .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", dest)))?,
                );
                if via_convoy {
                    move_order = move_order.set_via_convoy();
                }
                move_order
            }
            OrderKindPayload::Support {
                target_unit,
                target_dest,
            } => Order::new_support(
                power,
                unit,
                Self::unit_from_payload(&target_unit)?,
                match target_dest {
                    Some(value) => Some(
                        Province::from_code(&value)
                            .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", value)))?,
                    ),
                    None => None,
                },
            ),
            OrderKindPayload::Convoy {
                target_unit,
                target_dest,
            } => Order::new_convoy(
                power,
                unit,
                Self::unit_from_payload(&target_unit)?,
                Province::from_code(&target_dest)
                    .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", target_dest)))?,
            ),
            OrderKindPayload::Retreat { dest } => Order::new_retreat(
                power,
                unit,
                Province::from_code(&dest)
                    .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", dest)))?,
            ),
            OrderKindPayload::Build => Order::new_build(power, unit),
            OrderKindPayload::Disband => Order::new_disband(power, unit),
        };

        order.dislodged_from = match dislodged_from {
            Some(value) => Some(
                Province::from_code(&value)
                    .ok_or_else(|| RepositoryError::Unavailable(format!("invalid province code: {}", value)))?,
            ),
            None => None,
        };

        order.status = status;
        Ok(order)
    }

    /// 占領情報のリストを JSON 文字列に変換する
    fn serialize_territories(territories: &[Territory]) -> String {
        let payloads = territories
            .iter()
            .map(|t| TerritoryPayload {
                power: t.power,
                code: t.code_with_coast().to_string(),
            })
            .collect::<Vec<_>>();

        serde_json::to_string(&payloads)
            .map_err(|error| RepositoryError::Unavailable(format!("serialize territories json: {}", error)))
            .unwrap_or_default()
    }

    /// JSON 文字列を占領情報のリストに変換する
    fn deserialize_territories(text: &str) -> Result<Vec<Territory>, RepositoryError> {
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let payloads: Vec<TerritoryPayload> = serde_json::from_str(text)
            .map_err(|error| RepositoryError::Unavailable(format!("deserialize territories json: {}", error)))?;

        payloads
            .into_iter()
            .map(|p| {
                let power = p.power;
                Ok(Territory::new(power, &p.code))
            })
            .collect::<Result<Vec<_>, RepositoryError>>()
    }

    /// スタンドオフ発生地域のリストを JSON 文字列に変換する
    fn serialize_codes(codes: &[String]) -> String {
        serde_json::to_string(codes).unwrap_or_else(|_| codes.join(","))
    }

    /// JSON 文字列をスタンドオフ発生地域のリストに変換する
    fn deserialize_codes(text: &str) -> Vec<String> {
        if text.is_empty() {
            return Vec::new();
        }

        serde_json::from_str::<Vec<String>>(text)
            .unwrap_or_else(|_| text.split(',').map(|value| value.to_string()).collect::<Vec<_>>())
    }

    /// 次の更新予定日時を RFC3339 形式の文字列に変換する
    fn serialize_next_update(next_update: NaiveDateTime) -> String {
        chrono::DateTime::<Utc>::from_naive_utc_and_offset(next_update, Utc).to_rfc3339()
    }

    /// RFC3339 形式の文字列を次の更新予定日時に変換する
    fn parse_next_update(text: &str) -> Result<NaiveDateTime, RepositoryError> {
        chrono::DateTime::parse_from_rfc3339(text)
            .map(|dt| dt.with_timezone(&Utc).naive_utc())
            .map_err(|error| RepositoryError::Unavailable(format!("parse next_update: {}", error)))
    }

    /// クエリを実行してゲームのリストをロードする
    fn load_games_by_query<P>(connection: &Connection, sql: &str, params: P) -> Result<Vec<Game>, RepositoryError>
    where
        P: rusqlite::Params,
    {
        struct GameRow {
            uuid: String,
            game_number: Option<i32>,
            keyword: Option<String>,
            face_type: i32,
            progress_mode: i32,
            duration_type: i32,
            start_date: String,
            first_period_hour: i32,
            daily_update_minutes: Option<i32>,
            comment: Option<String>,
            status: String,
            is_draw: i32,
            is_solo: i32,
            next_update: Option<String>,
        }

        let game_rows: Vec<GameRow> = {
            let mut stmt = connection
                .prepare(sql)
                .map_err(|error| RepositoryError::Unavailable(format!("prepare load games: {}", error)))?;

            stmt.query_map(params, |row| {
                Ok(GameRow {
                    uuid: row.get(0)?,
                    game_number: row.get(1)?,
                    keyword: row.get(2)?,
                    face_type: row.get(3)?,
                    progress_mode: row.get(4)?,
                    duration_type: row.get(5)?,
                    start_date: row.get(6)?,
                    first_period_hour: row.get(7)?,
                    status: row.get(8)?,
                    is_draw: row.get(9)?,
                    is_solo: row.get(10)?,
                    next_update: row.get(11)?,
                    daily_update_minutes: row.get(12)?,
                    comment: row.get(13)?,
                })
            })
            .map_err(|error| RepositoryError::Unavailable(format!("query load games: {}", error)))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| RepositoryError::Unavailable(format!("collect load game rows: {}", error)))?
        };

        let mut games = Vec::new();

        for row in game_rows {
            let regulation = Regulation::new(
                FaceType::try_from(row.face_type).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                ProgressMode::try_from(row.progress_mode).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                DurationType::try_from(row.duration_type).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                NaiveDate::parse_from_str(&row.start_date, "%Y-%m-%d")
                    .map_err(|error| RepositoryError::Unavailable(format!("parse start_date: {}", error)))?,
                u8::try_from(row.first_period_hour)
                    .map_err(|e| RepositoryError::Unavailable(format!("first_period_hour out of range: {}", e)))?,
            )
            .map_err(|e| RepositoryError::Unavailable(e.to_string()))?;
            // 列を足す前に作った卓（NULL）は、開始時の更新時刻の 0 分のまま
            let regulation = match row.daily_update_minutes {
                Some(minutes) => regulation
                    .with_daily_update_minutes(
                        u16::try_from(minutes)
                            .map_err(|e| RepositoryError::Unavailable(format!("daily_update_minutes out of range: {}", e)))?,
                    )
                    .map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                None => regulation,
            };

            let uuid = Uuid::parse_str(&row.uuid)
                .map_err(|error| RepositoryError::Unavailable(format!("parse game uuid: {}", error)))?;

            let players: Vec<Player> = {
                let mut stmt = connection
                    .prepare(
                        r#"
                        SELECT user_uuid, power, is_accepting_draw, progress_consented, is_owner, requested_power, is_idle
                        FROM game_players
                        WHERE game_uuid = ?1
                        ORDER BY id ASC
                        "#,
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("prepare load players: {}", error)))?;

                let raw_rows = stmt
                    .query_map(params![row.uuid], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<i32>>(1)?,
                            r.get::<_, i32>(2)?,
                            r.get::<_, i32>(3)?,
                            r.get::<_, i32>(4)?,
                            r.get::<_, Option<i32>>(5)?,
                            r.get::<_, i32>(6)?,
                        ))
                    })
                    .map_err(|error| RepositoryError::Unavailable(format!("query players: {}", error)))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| RepositoryError::Unavailable(format!("collect player rows: {}", error)))?;

                raw_rows
                    .into_iter()
                    .map(
                        |(
                            user_uuid_str,
                            power_val,
                            is_accepting_draw,
                            progress_consented,
                            is_owner,
                            requested_power_val,
                            is_idle,
                        )| {
                            let user_uuid = Uuid::parse_str(&user_uuid_str)
                                .map_err(|error| RepositoryError::Unavailable(format!("parse player uuid: {}", error)))?;
                            let power = power_val.map(Self::power_from_i32).transpose()?;
                            let requested_power = requested_power_val.map(Self::power_from_i32).transpose()?;
                            Ok(Player {
                                user_uuid,
                                power,
                                is_accepting_draw: is_accepting_draw != 0,
                                progress_consented: progress_consented != 0,
                                is_idle: is_idle != 0,
                                is_owner: is_owner != 0,
                                requested_power,
                            })
                        },
                    )
                    .collect::<Result<Vec<_>, RepositoryError>>()?
            };

            struct PhaseRow {
                id: i64,
                phase_index: i32,
                phase_year: i32,
                phase_kind: String,
                units: String,
                territories: String,
                standoff_codes: String,
            }

            let phase_rows: Vec<PhaseRow> = {
                let mut stmt = connection
                    .prepare(
                        r#"
                        SELECT id, phase_index, phase_year, phase_kind, units, territories, standoff_codes
                        FROM game_phases
                        WHERE game_uuid = ?1
                        ORDER BY phase_index ASC
                        "#,
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("prepare load phases: {}", error)))?;

                stmt.query_map(params![row.uuid], |r| {
                    Ok(PhaseRow {
                        id: r.get(0)?,
                        phase_index: r.get(1)?,
                        phase_year: r.get(2)?,
                        phase_kind: r.get(3)?,
                        units: r.get(4)?,
                        territories: r.get(5)?,
                        standoff_codes: r.get(6)?,
                    })
                })
                .map_err(|error| RepositoryError::Unavailable(format!("query phases: {}", error)))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| RepositoryError::Unavailable(format!("collect phase rows: {}", error)))?
            };

            let mut phases = Vec::new();
            for phase_row in phase_rows {
                let orders: Vec<Order> = {
                    let mut stmt = connection
                        .prepare(
                            r#"
                            SELECT order_json
                            FROM game_phase_orders
                            WHERE phase_id = ?1
                            ORDER BY id
                            "#,
                        )
                        .map_err(|error| RepositoryError::Unavailable(format!("prepare load orders: {}", error)))?;

                    let order_jsons: Vec<String> = stmt
                        .query_map(params![phase_row.id], |r| r.get(0))
                        .map_err(|error| RepositoryError::Unavailable(format!("query orders: {}", error)))?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|error| RepositoryError::Unavailable(format!("collect order jsons: {}", error)))?;

                    order_jsons
                        .iter()
                        .map(|json| Self::deserialize_order(json))
                        .collect::<Result<Vec<_>, _>>()?
                };

                let phase = Phase {
                    game_number: None,
                    index: phase_row.phase_index,
                    year: phase_row.phase_year,
                    kind: Self::deserialize_phase_kind(&phase_row.phase_kind)?,
                    orders,
                    units: Self::deserialize_units(&phase_row.units)?,
                    territories: Self::deserialize_territories(&phase_row.territories)?,
                    standoff_codes: Self::deserialize_codes(&phase_row.standoff_codes),
                };
                phases.push(phase);
            }

            let next_update = row.next_update.as_deref().map(Self::parse_next_update).transpose()?;

            games.push(Game {
                uuid,
                game_number: row.game_number,
                keyword: row.keyword,
                comment: row.comment,
                regulation,
                players,
                phases,
                status: Self::status_from_str(&row.status)?,
                is_draw: row.is_draw != 0,
                is_solo: row.is_solo != 0,
                next_update_at: next_update,
            });
        }

        Ok(games)
    }

    /// 卓一覧用の軽量クエリでサマリを読み込む（N+1 回避）
    fn load_game_summaries<P>(connection: &Connection, sql: &str, params: P) -> Result<Vec<GameSummary>, RepositoryError>
    where
        P: rusqlite::Params,
    {
        struct SummaryRow {
            uuid: String,
            game_number: Option<i32>,
            face_type: i32,
            progress_mode: i32,
            duration_type: i32,
            start_date: String,
            first_period_hour: i32,
            status: String,
            next_update: Option<String>,
            player_count: i64,
            last_phase_kind: Option<String>,
            last_phase_year: Option<i32>,
            owner_user_uuid: Option<String>,
            is_private: bool,
            is_solo: bool,
            is_draw: bool,
            final_phase_kind: Option<String>,
            final_phase_year: Option<i32>,
        }

        let rows: Vec<SummaryRow> = {
            let mut stmt = connection
                .prepare(sql)
                .map_err(|error| RepositoryError::Unavailable(format!("prepare load summaries: {}", error)))?;

            stmt.query_map(params, |row| {
                Ok(SummaryRow {
                    uuid: row.get(0)?,
                    game_number: row.get(1)?,
                    face_type: row.get(2)?,
                    progress_mode: row.get(3)?,
                    duration_type: row.get(4)?,
                    start_date: row.get(5)?,
                    first_period_hour: row.get(6)?,
                    status: row.get(7)?,
                    next_update: row.get(8)?,
                    player_count: row.get(9)?,
                    last_phase_kind: row.get(10)?,
                    last_phase_year: row.get(11)?,
                    owner_user_uuid: row.get(12)?,
                    is_private: row.get(13)?,
                    is_solo: row.get(14)?,
                    is_draw: row.get(15)?,
                    final_phase_kind: row.get(16)?,
                    final_phase_year: row.get(17)?,
                })
            })
            .map_err(|error| RepositoryError::Unavailable(format!("query load summaries: {}", error)))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| RepositoryError::Unavailable(format!("collect summary rows: {}", error)))?
        };

        let mut summaries = Vec::new();
        for row in rows {
            let regulation = Regulation::new(
                FaceType::try_from(row.face_type).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                ProgressMode::try_from(row.progress_mode).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                DurationType::try_from(row.duration_type).map_err(|e| RepositoryError::Unavailable(e.to_string()))?,
                NaiveDate::parse_from_str(&row.start_date, "%Y-%m-%d")
                    .map_err(|error| RepositoryError::Unavailable(format!("parse start_date: {}", error)))?,
                u8::try_from(row.first_period_hour)
                    .map_err(|e| RepositoryError::Unavailable(format!("first_period_hour out of range: {}", e)))?,
            )
            .map_err(|e| RepositoryError::Unavailable(e.to_string()))?;

            let uuid = Uuid::parse_str(&row.uuid)
                .map_err(|error| RepositoryError::Unavailable(format!("parse game uuid: {}", error)))?;

            let next_update_at = row.next_update.as_deref().map(Self::parse_next_update).transpose()?;

            let season_label = Self::season_label_from_last_phase(row.last_phase_kind.as_deref(), row.last_phase_year)?;

            let owner_user_uuid = row
                .owner_user_uuid
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()
                .map_err(|error| RepositoryError::Unavailable(format!("parse owner user uuid: {}", error)))?;

            let status = Self::status_from_str(&row.status)?;
            let result = status.result(row.is_solo, row.is_draw);
            let final_season_label = if status.is_ended() {
                Self::season_label_from_last_phase(row.final_phase_kind.as_deref(), row.final_phase_year)?
            } else {
                None
            };

            summaries.push(GameSummary {
                uuid,
                game_number: row.game_number,
                status,
                next_update_at,
                regulation,
                player_count: row.player_count as u64,
                season_label,
                owner_user_uuid,
                is_private: row.is_private,
                result,
                final_season_label,
            });
        }

        Ok(summaries)
    }

    /// 最終フェイズの kind JSON と year からシーズン表記を生成する
    fn season_label_from_last_phase(kind_json: Option<&str>, year: Option<i32>) -> Result<Option<String>, RepositoryError> {
        let (json, year) = match (kind_json, year) {
            (Some(j), Some(y)) => (j, y),
            _ => return Ok(None),
        };
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| RepositoryError::Unavailable(format!("parse phase_kind JSON: {}", e)))?;
        let kind = value
            .get("kind")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RepositoryError::Unavailable(format!("missing 'kind' in phase_kind: {}", json)))?;
        Ok(match kind {
            "spring_main" | "spring_retreat" => Some(format!("{} 年春", year)),
            "fall_main" | "fall_retreat" | "adjustment" => Some(format!("{} 年秋", year)),
            _ => None,
        })
    }

    /// ゲームを挿入するトランザクション内でフェイズの命令を挿入する
    fn insert_phase_orders(
        transaction: &Transaction<'_>,
        phase_id: i64,
        phase: &Phase,
        now: &str,
    ) -> Result<(), RepositoryError> {
        for order in phase.orders.iter() {
            let order_json = Self::serialize_order(order)?;

            transaction
                .execute(
                    r#"
                    INSERT INTO game_phase_orders (
                        phase_id,
                        order_json,
                        created_at,
                        updated_at
                    ) VALUES (?1, ?2, ?3, ?4)
                    "#,
                    params![phase_id, order_json, now, now],
                )
                .map_err(|error| RepositoryError::Unavailable(format!("insert game phase order: {}", error)))?;
        }

        Ok(())
    }

    /// フェイズの命令をロードする（テスト用）
    #[cfg(test)]
    fn load_phase_orders_for_test(connection: &Connection, phase_id: i64) -> Result<Vec<Order>, RepositoryError> {
        let mut statement = connection
            .prepare(
                r#"
                SELECT order_json
                FROM game_phase_orders
                WHERE phase_id = ?1
                "#,
            )
            .map_err(|error| RepositoryError::Unavailable(format!("prepare select phase orders: {}", error)))?;

        let rows = statement
            .query_map(params![phase_id], |row| row.get::<_, String>(0))
            .map_err(|error| RepositoryError::Unavailable(format!("query select phase orders: {}", error)))?;

        rows.map(|row| {
            let order_json = row.map_err(|error| RepositoryError::Unavailable(format!("read phase order row: {}", error)))?;
            Self::deserialize_order(&order_json)
        })
        .collect::<Result<Vec<_>, _>>()
    }
}

/// SQLite 用の卓リポジトリ構造体の実装（GameRepository トレイト）
impl GameRepository for SqliteGameRepository {
    /// ゲームにプレイヤーを追加する
    fn add_player(&self, game_uuid: Uuid, user_uuid: Uuid, requested_power: Option<Power>) -> Result<(), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;
        let affected = connection
            .execute(
                r#"
                INSERT INTO game_players (game_uuid, user_uuid, power, is_accepting_draw, progress_consented, is_owner, requested_power)
                SELECT ?1, ?2, NULL, 0, 0, 0, ?3
                WHERE NOT EXISTS (
                    SELECT 1 FROM game_players WHERE game_uuid = ?1 AND user_uuid = ?2
                )
                AND (SELECT COUNT(*) FROM game_players WHERE game_uuid = ?1) < 7
                "#,
                params![
                    game_uuid.to_string(),
                    user_uuid.to_string(),
                    requested_power.map(|p| p as i32),
                ],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("insert game player: {}", error)))?;
        if affected == 0 {
            return Err(RepositoryError::Conflict);
        }
        Ok(())
    }

    /// ゲームを挿入する
    fn insert(&self, new_game: NewGame) -> Result<Game, RepositoryError> {
        let now = Utc::now().to_rfc3339();
        let game = new_game.game;

        let mut connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let transaction = connection
            .transaction()
            .map_err(|error| RepositoryError::Unavailable(format!("begin game insert transaction: {}", error)))?;

        transaction
            .execute(
                r#"
                INSERT INTO games (
                    uuid,
                    game_number,
                    keyword,
                    regulation_face_type,
                    regulation_progress_mode,
                    regulation_duration_type,
                    regulation_start_date,
                    regulation_first_period_hour,
                    status,
                    is_draw,
                    is_solo,
                    next_update,
                    created_at,
                    updated_at,
                    regulation_daily_update_minutes,
                    comment
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                "#,
                params![
                    game.uuid.to_string(),
                    game.game_number,
                    game.keyword,
                    game.regulation.face_type as i32,
                    game.regulation.progress_mode as i32,
                    game.regulation.duration_type as i32,
                    game.regulation.start_date.to_string(),
                    game.regulation.first_period_hour as i32,
                    Self::serialize_status(game.status),
                    game.is_draw as i32,
                    game.is_solo as i32,
                    game.next_update_at.map(Self::serialize_next_update),
                    now,
                    now,
                    i32::from(game.regulation.daily_update_minutes()),
                    game.comment,
                ],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("insert game: {}", error)))?;

        for player in &game.players {
            transaction
                .execute(
                    r#"
                    INSERT INTO game_players (
                        game_uuid,
                        user_uuid,
                        power,
                        is_accepting_draw,
                        progress_consented,
                        is_owner,
                        requested_power,
                        is_idle
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    "#,
                    params![
                        game.uuid.to_string(),
                        player.user_uuid.to_string(),
                        player.power.map(|v| v as i32),
                        player.is_accepting_draw as i32,
                        player.progress_consented as i32,
                        player.is_owner as i32,
                        player.requested_power.map(|v| v as i32),
                        player.is_idle as i32,
                    ],
                )
                .map_err(|error| RepositoryError::Unavailable(format!("insert game player: {}", error)))?;
        }

        for phase in &game.phases {
            transaction
                .execute(
                    r#"
                    INSERT INTO game_phases (
                        game_uuid,
                        phase_index,
                        phase_year,
                        phase_kind,
                        units,
                        territories,
                        standoff_codes,
                        created_at,
                        updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    "#,
                    params![
                        game.uuid.to_string(),
                        phase.index,
                        phase.year,
                        Self::serialize_phase_kind(&phase.kind)?,
                        Self::serialize_units(&phase.units)?,
                        Self::serialize_territories(&phase.territories),
                        Self::serialize_codes(&phase.standoff_codes),
                        now,
                        now,
                    ],
                )
                .map_err(|error| RepositoryError::Unavailable(format!("insert game phase: {}", error)))?;

            let phase_id = transaction.last_insert_rowid();
            Self::insert_phase_orders(&transaction, phase_id, phase, &now)?;
        }

        transaction
            .commit()
            .map_err(|error| RepositoryError::Unavailable(format!("commit game insert transaction: {}", error)))?;

        Ok(game)
    }

    /// アクティブなゲームを全て取得する
    fn find_all_active(&self) -> Result<Vec<Game>, RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        Self::load_games_by_query(
            &connection,
            r#"
            SELECT uuid, game_number, keyword, regulation_face_type, regulation_progress_mode,
                   regulation_duration_type, regulation_start_date, regulation_first_period_hour,
                   status, is_draw, is_solo, next_update, regulation_daily_update_minutes, comment
            FROM games
            WHERE status NOT IN ('closed', 'aborted')
            "#,
            [],
        )
    }

    /// 指定した UUID のゲームを取得する
    fn find_by_uuid(&self, game_uuid: Uuid) -> Result<Option<Game>, RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let mut games = Self::load_games_by_query(
            &connection,
            r#"
            SELECT uuid, game_number, keyword, regulation_face_type, regulation_progress_mode,
                   regulation_duration_type, regulation_start_date, regulation_first_period_hour,
                   status, is_draw, is_solo, next_update, regulation_daily_update_minutes, comment
            FROM games
            WHERE uuid = ?1
            "#,
            params![game_uuid.to_string()],
        )?;

        Ok(games.pop())
    }

    /// 更新予定日時が過ぎているゲームの UUID を取得する
    fn find_progress_candidates(&self, now: NaiveDateTime) -> Result<Vec<Uuid>, RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let mut stmt = connection
            .prepare(
                r#"
                SELECT uuid
                FROM games
                WHERE status NOT IN ('closed', 'aborted')
                  AND next_update IS NOT NULL
                                    AND julianday(next_update) <= julianday(?1)
                                ORDER BY julianday(next_update) ASC, uuid ASC
                "#,
            )
            .map_err(|error| RepositoryError::Unavailable(format!("prepare find_progress_candidates: {}", error)))?;

        let uuid_rows = stmt
            .query_map(params![Self::serialize_next_update(now)], |row| row.get::<_, String>(0))
            .map_err(|error| RepositoryError::Unavailable(format!("query find_progress_candidates: {}", error)))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| RepositoryError::Unavailable(format!("collect find_progress_candidates: {}", error)))?;

        uuid_rows
            .into_iter()
            .map(|value| {
                Uuid::parse_str(&value)
                    .map_err(|error| RepositoryError::Unavailable(format!("parse progress candidate uuid: {}", error)))
            })
            .collect()
    }

    /// そのユーザーが既に参加しているアクティブなゲームが存在するかを返却する
    fn exists_active_game_for_user(&self, user_uuid: Uuid) -> Result<bool, RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let count: i64 = connection
            .query_row(
                r#"
                SELECT COUNT(*)
                FROM games
                INNER JOIN game_players ON game_players.game_uuid = games.uuid
                WHERE game_players.user_uuid = ?1
                  AND games.status NOT IN ('solo', 'draw', 'closed', 'aborted')
                "#,
                params![user_uuid.to_string()],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("exists_active_game_for_user: {}", error)))?;

        Ok(count > 0)
    }

    /// ゲームを更新する
    fn update(&self, game: &Game) -> Result<(), RepositoryError> {
        let now = Utc::now().to_rfc3339();

        let mut connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let transaction = connection
            .transaction()
            .map_err(|error| RepositoryError::Unavailable(format!("begin game update transaction: {}", error)))?;

        transaction
            .execute(
                r#"
                UPDATE games
                SET game_number = ?2,
                    regulation_progress_mode = ?3,
                    status = ?4,
                    is_draw = ?5,
                    is_solo = ?6,
                    next_update = ?7,
                    updated_at = ?8,
                    regulation_start_date = ?9,
                    regulation_first_period_hour = ?10,
                    regulation_daily_update_minutes = ?11
                WHERE uuid = ?1
                "#,
                params![
                    game.uuid.to_string(),
                    game.game_number,
                    game.regulation.progress_mode as i32,
                    Self::serialize_status(game.status),
                    game.is_draw as i32,
                    game.is_solo as i32,
                    game.next_update_at.map(Self::serialize_next_update),
                    now,
                    game.regulation.start_date.to_string(),
                    game.regulation.first_period_hour as i32,
                    i32::from(game.regulation.daily_update_minutes()),
                ],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("update game: {}", error)))?;

        let existing_phase_ids: HashMap<i32, i64> = {
            let mut stmt = transaction
                .prepare("SELECT phase_index, id FROM game_phases WHERE game_uuid = ?1")
                .map_err(|error| RepositoryError::Unavailable(format!("prepare existing phases: {}", error)))?;

            let rows = stmt
                .query_map(params![game.uuid.to_string()], |row| {
                    Ok((row.get::<_, i32>(0)?, row.get::<_, i64>(1)?))
                })
                .map_err(|error| RepositoryError::Unavailable(format!("query existing phases: {}", error)))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| RepositoryError::Unavailable(format!("collect existing phase ids: {}", error)))?;

            rows.into_iter().collect()
        };

        for phase in &game.phases {
            if let Some(phase_id) = existing_phase_ids.get(&phase.index).copied() {
                transaction
                    .execute(
                        r#"
                        UPDATE game_phases
                        SET phase_year = ?1,
                            phase_kind = ?2,
                            units = ?3,
                            territories = ?4,
                            standoff_codes = ?5,
                            updated_at = ?6
                        WHERE id = ?7
                        "#,
                        params![
                            phase.year,
                            Self::serialize_phase_kind(&phase.kind)?,
                            Self::serialize_units(&phase.units)?,
                            Self::serialize_territories(&phase.territories),
                            Self::serialize_codes(&phase.standoff_codes),
                            now,
                            phase_id,
                        ],
                    )
                    .map_err(|error| RepositoryError::Unavailable(format!("update existing game phase: {}", error)))?;

                transaction
                    .execute("DELETE FROM game_phase_orders WHERE phase_id = ?1", params![phase_id])
                    .map_err(|error| RepositoryError::Unavailable(format!("delete existing phase orders: {}", error)))?;

                Self::insert_phase_orders(&transaction, phase_id, phase, &now)?;
                continue;
            }

            transaction
                .execute(
                    r#"
                    INSERT INTO game_phases (
                        game_uuid,
                        phase_index,
                        phase_year,
                        phase_kind,
                        units,
                        territories,
                        standoff_codes,
                        created_at,
                        updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    "#,
                    params![
                        game.uuid.to_string(),
                        phase.index,
                        phase.year,
                        Self::serialize_phase_kind(&phase.kind)?,
                        Self::serialize_units(&phase.units)?,
                        Self::serialize_territories(&phase.territories),
                        Self::serialize_codes(&phase.standoff_codes),
                        now,
                        now,
                    ],
                )
                .map_err(|error| RepositoryError::Unavailable(format!("insert new game phase: {}", error)))?;

            let phase_id = transaction.last_insert_rowid();
            Self::insert_phase_orders(&transaction, phase_id, phase, &now)?;
        }

        for player in &game.players {
            transaction
                .execute(
                    r#"
                    UPDATE game_players
                    SET is_accepting_draw = ?3,
                        progress_consented = ?4,
                        power = ?5,
                        is_idle = ?6
                    WHERE game_uuid = ?1 AND user_uuid = ?2
                    "#,
                    params![
                        game.uuid.to_string(),
                        player.user_uuid.to_string(),
                        player.is_accepting_draw as i32,
                        player.progress_consented as i32,
                        player.power.map(|p| p as i32),
                        player.is_idle as i32,
                    ],
                )
                .map_err(|error| RepositoryError::Unavailable(format!("update game player: {}", error)))?;
        }

        transaction
            .commit()
            .map_err(|error| RepositoryError::Unavailable(format!("commit game update transaction: {}", error)))?;

        Ok(())
    }

    /// 卓のコメントを書き換える
    fn update_comment(&self, game_uuid: Uuid, comment: Option<&str>) -> Result<(), RepositoryError> {
        let now = Utc::now().to_rfc3339();

        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let updated = connection
            .execute(
                "UPDATE games SET comment = ?2, updated_at = ?3 WHERE uuid = ?1",
                params![game_uuid.to_string(), comment, now],
            )
            .map_err(|error| RepositoryError::Unavailable(format!("update game comment: {}", error)))?;
        if updated == 0 {
            return Err(RepositoryError::NotFound);
        }

        Ok(())
    }

    /// 卓番号を採番する
    fn assign_game_number(&self, game_uuid: Uuid) -> Result<i32, RepositoryError> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        // TransactionBehavior::Exclusive でトランザクションを開始することで
        // 採番と書き込みをアトミックに行い、重複採番を防ぐ。
        // Transaction は Drop 時に自動ロールバックされるためエラー時も安全。
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)
            .map_err(|error| RepositoryError::Unavailable(format!("begin exclusive transaction: {}", error)))?;

        // 既に採番済みならそのまま返す
        let existing: Option<i32> = transaction
            .query_row(
                "SELECT game_number FROM games WHERE uuid = ?1",
                params![game_uuid.to_string()],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("query existing game number: {}", error)))?;

        if let Some(n) = existing {
            return Ok(n);
        }

        // 採番と同時に games テーブルを更新する
        let assigned: i32 = transaction
            .query_row(
                r#"
                UPDATE games
                SET game_number = (SELECT COALESCE(MAX(game_number), 0) + 1 FROM games)
                WHERE uuid = ?1 AND game_number IS NULL
                RETURNING game_number
                "#,
                params![game_uuid.to_string()],
                |row| row.get(0),
            )
            .map_err(|error| RepositoryError::Unavailable(format!("assign game number: {}", error)))?;

        transaction
            .commit()
            .map_err(|error| RepositoryError::Unavailable(format!("commit assign game number: {}", error)))?;

        Ok(assigned)
    }

    /// ステータスフィルタでページネーションして卓サマリ一覧と総件数を返す
    fn find_paginated_by_status(
        &self,
        filter: GameStatusFilter,
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<GameSummary>, u64), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let where_clause = format!("WHERE {}", status_filter_condition(filter));

        let total: u64 = {
            let sql = format!("SELECT COUNT(*) FROM games g {}", where_clause);
            let count: i64 = connection
                .query_row(&sql, [], |row| row.get(0))
                .map_err(|error| RepositoryError::Unavailable(format!("count games by status: {}", error)))?;
            count as u64
        };

        let offset = (page as i64).saturating_sub(1).saturating_mul(per_page as i64);
        let sql = format!(
            r#"
            SELECT
                g.uuid, g.game_number, g.regulation_face_type, g.regulation_progress_mode,
                g.regulation_duration_type, g.regulation_start_date, g.regulation_first_period_hour,
                g.status, g.next_update,
                (SELECT COUNT(*) FROM game_players WHERE game_uuid = g.uuid) AS player_count,
                lp.phase_kind AS last_phase_kind,
                lp.phase_year AS last_phase_year,
                (SELECT user_uuid FROM game_players WHERE game_uuid = g.uuid AND is_owner != 0 ORDER BY id ASC LIMIT 1)
                    AS owner_user_uuid,
                g.keyword IS NOT NULL AS is_private,
                g.is_solo, g.is_draw,
                fp.phase_kind AS final_phase_kind,
                fp.phase_year AS final_phase_year
            FROM games g
            LEFT JOIN game_phases AS lp
                ON lp.game_uuid = g.uuid
                AND lp.phase_index = (SELECT MAX(phase_index) FROM game_phases WHERE game_uuid = g.uuid)
            LEFT JOIN game_phases AS fp
                ON fp.game_uuid = g.uuid
                AND fp.phase_index = (
                    SELECT MAX(phase_index) FROM game_phases
                    WHERE game_uuid = g.uuid AND json_extract(phase_kind, '$.kind') <> 'debrief'
                )
            {}
            ORDER BY {}
            LIMIT ?1 OFFSET ?2
            "#,
            where_clause, GAME_SUMMARY_ORDER
        );
        let summaries = Self::load_game_summaries(&connection, &sql, rusqlite::params![per_page as i64, offset])?;

        Ok((summaries, total))
    }

    /// 指定ユーザーが参加している卓サマリ一覧と総件数をページネーションして返す
    /// `filter` が `None` の場合はステータスで絞り込まない
    fn find_paginated_by_user_uuid(
        &self,
        user_uuid: Uuid,
        filter: Option<GameStatusFilter>,
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<GameSummary>, u64), RepositoryError> {
        let connection = self
            .connection
            .lock()
            .map_err(|error| RepositoryError::Unavailable(format!("lock sqlite connection: {}", error)))?;

        let user_uuid_str = user_uuid.to_string();

        let status_clause = filter
            .map(|filter| format!("AND {}", status_filter_condition(filter)))
            .unwrap_or_default();

        let total: u64 = {
            let sql = format!(
                r#"
                SELECT COUNT(*)
                FROM games g
                WHERE EXISTS (
                    SELECT 1 FROM game_players WHERE game_uuid = g.uuid AND user_uuid = ?1
                )
                {}
                "#,
                status_clause
            );
            let count: i64 = connection
                .query_row(&sql, params![user_uuid_str], |row| row.get(0))
                .map_err(|error| RepositoryError::Unavailable(format!("count games by user: {}", error)))?;
            count as u64
        };

        let offset = (page as i64).saturating_sub(1).saturating_mul(per_page as i64);
        let sql = format!(
            r#"
            SELECT
                g.uuid, g.game_number, g.regulation_face_type, g.regulation_progress_mode,
                g.regulation_duration_type, g.regulation_start_date, g.regulation_first_period_hour,
                g.status, g.next_update,
                (SELECT COUNT(*) FROM game_players WHERE game_uuid = g.uuid) AS player_count,
                lp.phase_kind AS last_phase_kind,
                lp.phase_year AS last_phase_year,
                (SELECT user_uuid FROM game_players WHERE game_uuid = g.uuid AND is_owner != 0 ORDER BY id ASC LIMIT 1)
                    AS owner_user_uuid,
                g.keyword IS NOT NULL AS is_private,
                g.is_solo, g.is_draw,
                fp.phase_kind AS final_phase_kind,
                fp.phase_year AS final_phase_year
            FROM games g
            LEFT JOIN game_phases AS lp
                ON lp.game_uuid = g.uuid
                AND lp.phase_index = (SELECT MAX(phase_index) FROM game_phases WHERE game_uuid = g.uuid)
            LEFT JOIN game_phases AS fp
                ON fp.game_uuid = g.uuid
                AND fp.phase_index = (
                    SELECT MAX(phase_index) FROM game_phases
                    WHERE game_uuid = g.uuid AND json_extract(phase_kind, '$.kind') <> 'debrief'
                )
            WHERE EXISTS (
                SELECT 1 FROM game_players WHERE game_uuid = g.uuid AND user_uuid = ?1
            )
            {}
            ORDER BY {}
            LIMIT ?2 OFFSET ?3
            "#,
            status_clause, GAME_SUMMARY_ORDER
        );
        let summaries = Self::load_game_summaries(&connection, &sql, params![user_uuid_str, per_page as i64, offset])?;

        Ok((summaries, total))
    }
}

///
/// 卓一覧の並び順（`games` テーブルの別名 `g` 前提）
///
/// 卓番号のない卓（未成立）を作成日時の新しい順で先に並べ、
/// その後に卓番号のある卓（成立済み）を卓番号の降順で並べる。
/// 卓番号は 7 人そろった時点で振られるため、作成順と卓番号順は一致しない。
///
const GAME_SUMMARY_ORDER: &str = "g.game_number IS NOT NULL, g.game_number DESC, g.created_at DESC, g.uuid ASC";

///
/// ステータスフィルタに対応する SQL 条件式（`games` テーブルの別名 `g` 前提）を返す
///
/// 感想戦の卓（Solo・Draw）は `Closed` に含め、`Active` からは除く。
///
fn status_filter_condition(filter: GameStatusFilter) -> &'static str {
    match filter {
        GameStatusFilter::Active => "g.status NOT IN ('solo', 'draw', 'closed', 'aborted')",
        GameStatusFilter::Closed => "g.status IN ('solo', 'draw', 'closed')",
        GameStatusFilter::Aborted => "g.status = 'aborted'",
    }
}

///
/// ユニット情報のペイロード構造体
///
#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnitPayload {
    power: Power,
    unit_kind: String,
    location: String,
    dislodged: bool,
    dislodged_from: Option<String>,
}

///
/// 命令情報のペイロード構造体
///
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OrderPayload {
    power: Power,
    unit: UnitPayload,
    dislodged_from: Option<String>,
    status: OrderStatus,
    kind: OrderKindPayload,
}

///
/// 命令種別情報のペイロード構造体
///
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum OrderKindPayload {
    Hold,
    Move {
        dest: String,
        via_convoy: bool,
    },
    Support {
        target_unit: UnitPayload,
        target_dest: Option<String>,
    },
    Convoy {
        target_unit: UnitPayload,
        target_dest: String,
    },
    Retreat {
        dest: String,
    },
    Build,
    Disband,
}

///
/// 領土情報のペイロード構造体
///
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TerritoryPayload {
    power: Power,
    code: String,
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DurationType;
    use crate::domain::FaceType;
    use crate::domain::Player;
    use crate::domain::ProgressMode;
    use crate::domain::Regulation;

    #[test]
    fn insert_persists_game_with_owner_and_ready_phase() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let owner_uuid = uuid::Uuid::now_v7();
        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: owner_uuid,
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let created = repository
            .insert(NewGame { game: game.clone() })
            .expect("insert should succeed");

        assert_eq!(created.uuid, game.uuid);
        assert_eq!(created.players.len(), 1);
        assert_eq!(created.players[0].user_uuid, owner_uuid);
        assert!(created.players[0].is_owner);
        assert_eq!(created.players[0].requested_power, Some(Power::France));
        assert_eq!(created.phases.len(), 1);
    }

    #[test]
    fn phase_persistence_can_reconstruct_domain_fields() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let mut phase = Phase::new_ready();
        phase.standoff_codes = vec!["bur".to_string(), "mun".to_string()];

        let mut move_order = Order::new_move(
            Power::France,
            Unit::new_army(Power::France, Province::from_code("par").expect("valid province")),
            Province::from_code("bur").expect("valid province"),
        );
        let move_order = move_order.set_success();

        phase.orders = vec![move_order];

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases: vec![phase.clone()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        repository.insert(NewGame { game }).expect("insert should succeed");

        let connection = repository.connection.lock().expect("sqlite connection lock should succeed");

        let (phase_id, phase_index, phase_year, phase_kind, units_text, territories_text, standoff_text, created_at, updated_at): (
            i64,
            i32,
            i32,
            String,
            String,
            String,
            String,
            String,
            String,
        ) = connection
            .query_row(
                r#"
                SELECT
                    id,
                    phase_index,
                    phase_year,
                    phase_kind,
                    units,
                    territories,
                    standoff_codes,
                    created_at,
                    updated_at
                FROM game_phases
                ORDER BY id
                LIMIT 1
                "#,
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                    ))
                },
            )
            .expect("phase row should exist");

        let restored_phase = Phase {
            game_number: None,
            index: phase_index,
            year: phase_year,
            kind: SqliteGameRepository::deserialize_phase_kind(&phase_kind).expect("phase kind parse"),
            units: SqliteGameRepository::deserialize_units(&units_text).expect("units parse"),
            territories: SqliteGameRepository::deserialize_territories(&territories_text).expect("territories parse"),
            standoff_codes: SqliteGameRepository::deserialize_codes(&standoff_text),
            orders: SqliteGameRepository::load_phase_orders_for_test(&connection, phase_id).expect("orders parse"),
        };

        assert_eq!(restored_phase.index, phase.index);
        assert_eq!(restored_phase.year, phase.year);
        assert_eq!(restored_phase.kind, phase.kind);
        assert_eq!(restored_phase.units, phase.units);
        assert_eq!(restored_phase.territories, phase.territories);
        assert_eq!(restored_phase.standoff_codes, phase.standoff_codes);
        {
            let mut restored_jsons = restored_phase
                .orders
                .iter()
                .map(|o| SqliteGameRepository::serialize_order(o).expect("serialize"))
                .collect::<Vec<_>>();
            let mut orig_jsons = phase
                .orders
                .iter()
                .map(|o| SqliteGameRepository::serialize_order(o).expect("serialize"))
                .collect::<Vec<_>>();
            restored_jsons.sort();
            orig_jsons.sort();
            assert_eq!(restored_jsons, orig_jsons);
        }
        assert!(!created_at.is_empty());
        assert!(!updated_at.is_empty());
    }

    #[test]
    fn find_all_active_reconstructs_status_flags_and_next_update() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let next_update = chrono::NaiveDate::from_ymd_opt(2026, 4, 20)
            .expect("valid date")
            .and_hms_opt(9, 0, 0)
            .expect("valid datetime");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::InProgress,
            is_draw: true,
            is_solo: false,
            next_update_at: Some(next_update),
        };

        repository.insert(NewGame { game }).expect("insert should succeed");

        let active_games = repository.find_all_active().expect("find_all_active should succeed");
        assert_eq!(active_games.len(), 1);
        let restored = &active_games[0];
        assert_eq!(restored.status, GameStatus::InProgress);
        assert!(restored.is_draw);
        assert!(!restored.is_solo);
        assert_eq!(restored.next_update_at, Some(next_update));
    }

    #[test]
    fn update_replaces_existing_phase_snapshot_and_orders() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let mut initial_phase = Phase::new_ready();
        initial_phase.standoff_codes = vec!["old".to_string()];

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![initial_phase],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let mut created = repository.insert(NewGame { game }).expect("insert should succeed");
        let mut updated_phase = created.phases[0].clone();
        updated_phase.year = 1901;
        updated_phase.standoff_codes = vec!["new".to_string()];

        let move_order = Order::new_move(
            Power::France,
            Unit::new_army(Power::France, Province::from_code("par").expect("valid province")),
            Province::from_code("bur").expect("valid province"),
        )
        .set_success();
        updated_phase.orders = vec![move_order];

        created.status = GameStatus::InProgress;
        created.phases = vec![updated_phase];

        repository.update(&created).expect("update should succeed");

        let active_games = repository.find_all_active().expect("find_all_active should succeed");
        assert_eq!(active_games.len(), 1);

        let restored_phase = active_games[0]
            .phases
            .iter()
            .find(|phase| phase.index == 0)
            .expect("phase index 0 should exist");
        assert_eq!(restored_phase.year, 1901);
        assert_eq!(restored_phase.standoff_codes, vec!["new".to_string()]);
        assert_eq!(restored_phase.orders.len(), 1);
        assert!(matches!(restored_phase.orders[0].kind, OrderKind::Move(_)));
        assert!(restored_phase.orders[0].is_success());
    }

    #[test]
    fn update_persists_player_is_accepting_draw() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::InProgress,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let mut created = repository.insert(NewGame { game }).expect("insert should succeed");
        assert!(!created.players[0].is_accepting_draw);

        created.players[0].is_accepting_draw = true;
        repository.update(&created).expect("update should succeed");

        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find should succeed")
            .expect("game should exist");
        assert!(restored.players[0].is_accepting_draw);
    }

    #[test]
    fn update_persists_regulation_start_date_and_first_period_hour() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            0,
        )
        .expect("valid regulation");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let mut created = repository.insert(NewGame { game }).expect("insert should succeed");

        created.regulation.start_date = chrono::NaiveDate::from_ymd_opt(2026, 4, 21).expect("valid date");
        created.regulation.first_period_hour = 21;
        repository.update(&created).expect("update should succeed");

        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find should succeed")
            .expect("game should exist");
        assert_eq!(
            restored.regulation.start_date,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 21).expect("valid date")
        );
        assert_eq!(restored.regulation.first_period_hour, 21);
    }

    #[test]
    fn insert_and_update_persist_daily_update_time_separately_from_first_period_hour() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Normal,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            0,
        )
        .expect("valid regulation");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::InProgress,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let mut created = repository.insert(NewGame { game }).expect("insert should succeed");
        let inserted = repository
            .find_by_uuid(created.uuid)
            .expect("find should succeed")
            .expect("game should exist");
        assert_eq!(
            inserted.regulation.daily_update_time,
            chrono::NaiveTime::from_hms_opt(0, 0, 0).expect("valid time")
        );

        created.regulation.daily_update_time = chrono::NaiveTime::from_hms_opt(21, 30, 0).expect("valid time");
        repository.update(&created).expect("update should succeed");

        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find should succeed")
            .expect("game should exist");
        assert_eq!(restored.regulation.first_period_hour, 0);
        assert_eq!(
            restored.regulation.daily_update_time,
            chrono::NaiveTime::from_hms_opt(21, 30, 0).expect("valid time")
        );
    }

    #[test]
    fn init_schema_adds_daily_update_minutes_column_and_reads_legacy_games_on_the_hour() {
        let connection = Connection::open_in_memory().expect("open in-memory db");
        connection
            .execute_batch(
                r#"
                CREATE TABLE games (
                    uuid TEXT PRIMARY KEY,
                    game_number INTEGER,
                    keyword TEXT,
                    regulation_face_type INTEGER NOT NULL,
                    regulation_progress_mode INTEGER NOT NULL,
                    regulation_duration_type INTEGER NOT NULL,
                    regulation_start_date TEXT NOT NULL,
                    regulation_first_period_hour INTEGER NOT NULL,
                    status TEXT NOT NULL DEFAULT 'preparing',
                    is_draw INTEGER NOT NULL DEFAULT 0,
                    is_solo INTEGER NOT NULL DEFAULT 0,
                    next_update TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                INSERT INTO games (
                    uuid, regulation_face_type, regulation_progress_mode, regulation_duration_type,
                    regulation_start_date, regulation_first_period_hour, status, created_at, updated_at
                ) VALUES (
                    '0193a000-0000-7000-8000-000000000001', 1, 1, 2,
                    '2026-04-19', 21, 'in_progress', '2026-04-19T00:00:00Z', '2026-04-19T00:00:00Z'
                );
                "#,
            )
            .expect("create legacy table");
        let repository = SqliteGameRepository {
            connection: Arc::new(Mutex::new(connection)),
        };

        repository.init_schema().expect("init schema should succeed");

        let restored = repository
            .find_by_uuid(uuid::Uuid::parse_str("0193a000-0000-7000-8000-000000000001").expect("valid uuid"))
            .expect("find should succeed")
            .expect("game should exist");
        assert_eq!(restored.regulation.first_period_hour, 21);
        assert_eq!(
            restored.regulation.daily_update_time,
            chrono::NaiveTime::from_hms_opt(21, 0, 0).expect("valid time")
        );
        // comment 列も足され、既存の卓は未記入として読める
        assert_eq!(restored.comment, None);
    }

    #[test]
    fn insert_and_update_comment_persist_comment_and_update_keeps_it() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 12, 20).expect("valid date"),
            21,
        )
        .expect("valid regulation");
        let mut game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };
        game.comment = Some("初心者歓迎です。\nのんびり😀".to_string());
        let created = repository.insert(NewGame { game }).expect("insert should succeed");

        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find")
            .expect("game should exist");
        assert_eq!(restored.comment.as_deref(), Some("初心者歓迎です。\nのんびり😀"));

        repository
            .update_comment(created.uuid, Some("あと 2 人募集中！"))
            .expect("update_comment should succeed");
        let mut restored = repository
            .find_by_uuid(created.uuid)
            .expect("find")
            .expect("game should exist");
        assert_eq!(restored.comment.as_deref(), Some("あと 2 人募集中！"));

        // update は comment を保存しない（古い値で上書きしない）
        restored.comment = Some("古いコメント".to_string());
        repository.update(&restored).expect("update should succeed");
        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find")
            .expect("game should exist");
        assert_eq!(restored.comment.as_deref(), Some("あと 2 人募集中！"));

        repository.update_comment(created.uuid, None).expect("clear should succeed");
        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find")
            .expect("game should exist");
        assert_eq!(restored.comment, None);

        assert_eq!(
            repository.update_comment(uuid::Uuid::now_v7(), Some("x")),
            Err(RepositoryError::NotFound)
        );
    }

    #[test]
    fn update_persists_player_is_idle() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::InProgress,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let mut created = repository.insert(NewGame { game }).expect("insert should succeed");
        assert!(!created.players[0].is_idle);

        created.players[0].is_idle = true;
        repository.update(&created).expect("update should succeed");

        let restored = repository
            .find_by_uuid(created.uuid)
            .expect("find should succeed")
            .expect("game should exist");
        assert!(restored.players[0].is_idle);
    }

    #[test]
    fn init_schema_adds_is_idle_column_to_existing_game_players_table() {
        let connection = Connection::open_in_memory().expect("open in-memory db");
        connection
            .execute_batch(
                r#"
                CREATE TABLE game_players (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    game_uuid TEXT NOT NULL,
                    user_uuid TEXT NOT NULL,
                    power INTEGER,
                    is_accepting_draw INTEGER NOT NULL,
                    progress_consented INTEGER NOT NULL DEFAULT 0,
                    is_owner INTEGER NOT NULL,
                    requested_power INTEGER
                );
                "#,
            )
            .expect("create legacy table");
        let repository = SqliteGameRepository {
            connection: Arc::new(Mutex::new(connection)),
        };

        repository.init_schema().expect("init schema should succeed");

        let has_is_idle: bool = repository
            .connection
            .lock()
            .expect("lock connection")
            .query_row(
                "SELECT COUNT(*) > 0 FROM pragma_table_info('game_players') WHERE name = 'is_idle'",
                [],
                |row| row.get(0),
            )
            .expect("inspect table");
        assert!(has_is_idle);
    }
}

#[cfg(test)]
mod transaction_tests {
    use super::*;
    use crate::domain::DurationType;
    use crate::domain::FaceType;
    use crate::domain::Player;
    use crate::domain::ProgressMode;
    use crate::domain::Regulation;

    #[test]
    fn insert_rolls_back_when_player_insert_fails() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        {
            let connection = repository.connection.lock().expect("sqlite connection lock should succeed");
            connection
                .execute_batch(
                    r#"
                    CREATE TRIGGER fail_game_players_insert
                    BEFORE INSERT ON game_players
                    BEGIN
                        SELECT RAISE(ABORT, 'forced player insert failure');
                    END;
                    "#,
                )
                .expect("trigger creation should succeed");
        }

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let game_uuid = uuid::Uuid::now_v7();
        let game = Game {
            uuid: game_uuid,
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        let error = repository
            .insert(NewGame { game })
            .expect_err("insert should fail because trigger aborts player insert");
        assert!(error.to_string().contains("insert game player"));

        let game_count: i64 = repository
            .connection
            .lock()
            .expect("sqlite connection lock should succeed")
            .query_row("SELECT COUNT(*) FROM games WHERE uuid = ?1", [game_uuid.to_string()], |row| {
                row.get(0)
            })
            .expect("count query should succeed");

        assert_eq!(game_count, 0, "game row should be rolled back on failure");
    }

    #[test]
    fn find_all_active_excludes_aborted_games() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Aborted,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };

        repository.insert(NewGame { game }).expect("insert should succeed");

        let active_games = repository.find_all_active().expect("find_all_active should succeed");
        assert!(active_games.is_empty(), "aborted game should not appear in find_all_active");
    }

    fn sample_game(uuid: uuid::Uuid, owner_uuid: uuid::Uuid, status: GameStatus) -> Game {
        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");
        Game {
            uuid,
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: owner_uuid,
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases: vec![Phase::new_ready()],
            status,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        }
    }

    #[test]
    fn find_paginated_by_status_returns_active_games() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let active = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Preparing);
        let closed = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Closed);
        repository.insert(NewGame { game: active.clone() }).expect("insert active");
        repository.insert(NewGame { game: closed }).expect("insert closed");

        let (summaries, total) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 20)
            .expect("should succeed");

        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, active.uuid);
        assert!(matches!(summaries[0].status, GameStatus::Preparing));
        assert_eq!(summaries[0].player_count, 1);
        assert_eq!(summaries[0].owner_user_uuid, Some(owner));
    }

    #[test]
    fn find_paginated_returns_is_private_by_keyword() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let mut private = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Preparing);
        private.keyword = Some("secret".to_string());
        let public = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Preparing);
        repository.insert(NewGame { game: private.clone() }).expect("insert private");
        repository.insert(NewGame { game: public.clone() }).expect("insert public");

        let (by_status, _) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 20)
            .expect("should succeed");
        let (by_user, _) = repository
            .find_paginated_by_user_uuid(owner, None, 1, 20)
            .expect("should succeed");

        for summaries in [by_status, by_user] {
            let is_private_of = |uuid| summaries.iter().find(|s| s.uuid == uuid).expect("summary").is_private;
            assert!(is_private_of(private.uuid));
            assert!(!is_private_of(public.uuid));
        }
    }

    #[test]
    fn find_paginated_by_status_returns_closed_games() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let active = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::InProgress);
        let closed = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Closed);
        repository.insert(NewGame { game: active }).expect("insert active");
        repository.insert(NewGame { game: closed.clone() }).expect("insert closed");

        let (summaries, total) = repository
            .find_paginated_by_status(GameStatusFilter::Closed, 1, 20)
            .expect("should succeed");

        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, closed.uuid);
    }

    #[test]
    fn find_paginated_by_status_treats_finished_games_as_closed() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let in_progress = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::InProgress);
        let solo = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Solo);
        let draw = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Draw);
        let closed = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Closed);
        let aborted = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Aborted);
        for game in [&in_progress, &solo, &draw, &closed, &aborted] {
            repository.insert(NewGame { game: game.clone() }).expect("insert");
        }
        let uuids_of =
            |summaries: &[GameSummary]| -> std::collections::HashSet<uuid::Uuid> { summaries.iter().map(|s| s.uuid).collect() };

        let (summaries, total) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 20)
            .expect("active");
        assert_eq!(total, 1);
        assert_eq!(uuids_of(&summaries), [in_progress.uuid].into_iter().collect());

        let (summaries, total) = repository
            .find_paginated_by_status(GameStatusFilter::Closed, 1, 20)
            .expect("closed");
        assert_eq!(total, 3);
        assert_eq!(
            uuids_of(&summaries),
            [solo.uuid, draw.uuid, closed.uuid].into_iter().collect()
        );

        let (summaries, total) = repository
            .find_paginated_by_status(GameStatusFilter::Aborted, 1, 20)
            .expect("aborted");
        assert_eq!(total, 1);
        assert_eq!(uuids_of(&summaries), [aborted.uuid].into_iter().collect());
    }

    #[test]
    fn find_paginated_by_status_counts_finished_games_as_closed_across_pages() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        for status in [
            GameStatus::Solo,
            GameStatus::Draw,
            GameStatus::Closed,
            GameStatus::Closed,
            GameStatus::InProgress,
        ] {
            let game = sample_game(uuid::Uuid::now_v7(), owner, status);
            repository.insert(NewGame { game }).expect("insert");
        }

        let (page1, total) = repository
            .find_paginated_by_status(GameStatusFilter::Closed, 1, 3)
            .expect("page 1");
        let (page2, total2) = repository
            .find_paginated_by_status(GameStatusFilter::Closed, 2, 3)
            .expect("page 2");
        assert_eq!(total, 4);
        assert_eq!(total2, 4);
        assert_eq!(page1.len(), 3);
        assert_eq!(page2.len(), 1);
    }

    #[test]
    fn find_paginated_by_user_uuid_treats_finished_games_as_closed() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let user_a = uuid::Uuid::now_v7();
        let user_b = uuid::Uuid::now_v7();
        let in_progress = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::InProgress);
        let solo = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::Solo);
        let draw = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::Draw);
        let closed = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::Closed);
        let other_solo = sample_game(uuid::Uuid::now_v7(), user_b, GameStatus::Solo);
        for game in [&in_progress, &solo, &draw, &closed, &other_solo] {
            repository.insert(NewGame { game: game.clone() }).expect("insert");
        }
        let uuids_of =
            |summaries: &[GameSummary]| -> std::collections::HashSet<uuid::Uuid> { summaries.iter().map(|s| s.uuid).collect() };

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Active), 1, 20)
            .expect("active");
        assert_eq!(total, 1);
        assert_eq!(uuids_of(&summaries), [in_progress.uuid].into_iter().collect());

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Closed), 1, 20)
            .expect("closed");
        assert_eq!(total, 3);
        assert_eq!(
            uuids_of(&summaries),
            [solo.uuid, draw.uuid, closed.uuid].into_iter().collect()
        );

        let (_, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Closed), 2, 2)
            .expect("closed page 2");
        assert_eq!(total, 3);
    }

    /// 指定したフェイズを最後に持つ卓を作る
    fn sample_game_with_phases(owner_uuid: uuid::Uuid, status: GameStatus, phases: Vec<Phase>) -> Game {
        let mut game = sample_game(uuid::Uuid::now_v7(), owner_uuid, status);
        game.phases = phases;
        game
    }

    #[test]
    fn find_paginated_returns_result_and_final_season_for_ended_games() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();

        let in_progress = sample_game_with_phases(
            owner,
            GameStatus::InProgress,
            vec![Phase::new_ready(), Phase::new_spring_main(1900, 0)],
        );
        // 春の撤退で終わった感想戦中の卓（単独勝利）
        let solo = sample_game_with_phases(
            owner,
            GameStatus::Solo,
            vec![Phase::new_spring_retreat(1903, 6), Phase::new_debrief(1903, 7)],
        );
        // 秋のメインで終わった感想戦中の卓（引き分け）
        let draw = sample_game_with_phases(
            owner,
            GameStatus::Draw,
            vec![Phase::new_fall_main(1904, 8), Phase::new_debrief(1904, 9)],
        );
        // 秋の撤退で単独勝利してクローズした卓
        let mut closed_solo = sample_game_with_phases(
            owner,
            GameStatus::Closed,
            vec![Phase::new_fall_retreat(1905, 10), Phase::new_debrief(1905, 11)],
        );
        closed_solo.is_solo = true;
        // 調整で引き分けてクローズした卓
        let mut closed_draw = sample_game_with_phases(
            owner,
            GameStatus::Closed,
            vec![Phase::new_adjustment(1906, 12), Phase::new_debrief(1906, 13)],
        );
        closed_draw.is_draw = true;
        let mut aborted = sample_game_with_phases(owner, GameStatus::Aborted, vec![Phase::new_ready()]);
        aborted.is_draw = true;

        for game in [&in_progress, &solo, &draw, &closed_solo, &closed_draw, &aborted] {
            repository.insert(NewGame { game: game.clone() }).expect("insert");
        }

        let (active, _) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 20)
            .expect("active");
        let (closed, _) = repository
            .find_paginated_by_status(GameStatusFilter::Closed, 1, 20)
            .expect("closed");
        let (aborted_list, _) = repository
            .find_paginated_by_status(GameStatusFilter::Aborted, 1, 20)
            .expect("aborted");
        let (by_user, _) = repository.find_paginated_by_user_uuid(owner, None, 1, 20).expect("by user");

        let by_status: Vec<GameSummary> = active.into_iter().chain(closed).chain(aborted_list).collect();
        for summaries in [by_status, by_user] {
            assert_eq!(summaries.len(), 6);
            let of = |uuid| {
                let summary = summaries.iter().find(|s| s.uuid == uuid).expect("summary");
                (
                    summary.result,
                    summary.final_season_label.clone(),
                    summary.season_label.clone(),
                )
            };
            assert_eq!(of(in_progress.uuid), (None, None, Some("1901 年春".to_string())));
            assert_eq!(of(solo.uuid), (Some(GameStatus::Solo), Some("1903 年春".to_string()), None));
            assert_eq!(of(draw.uuid), (Some(GameStatus::Draw), Some("1904 年秋".to_string()), None));
            assert_eq!(
                of(closed_solo.uuid),
                (Some(GameStatus::Solo), Some("1905 年秋".to_string()), None)
            );
            assert_eq!(
                of(closed_draw.uuid),
                (Some(GameStatus::Draw), Some("1906 年秋".to_string()), None)
            );
            assert_eq!(of(aborted.uuid), (None, None, None));
        }
    }

    #[test]
    fn find_paginated_by_status_paginates_correctly() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        for _ in 0..5 {
            let g = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Preparing);
            repository.insert(NewGame { game: g }).expect("insert");
        }

        let (page1, total) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 3)
            .expect("page 1");
        assert_eq!(total, 5);
        assert_eq!(page1.len(), 3);

        let (page2, _) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 2, 3)
            .expect("page 2");
        assert_eq!(page2.len(), 2);

        let uuids1: std::collections::HashSet<_> = page1.iter().map(|s| s.uuid).collect();
        let uuids2: std::collections::HashSet<_> = page2.iter().map(|s| s.uuid).collect();
        assert!(uuids1.is_disjoint(&uuids2), "pages must not overlap");
    }

    #[test]
    fn find_paginated_by_user_uuid_returns_games_for_user() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let user_a = uuid::Uuid::now_v7();
        let user_b = uuid::Uuid::now_v7();
        let game_a = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::InProgress);
        let game_b = sample_game(uuid::Uuid::now_v7(), user_b, GameStatus::InProgress);
        repository.insert(NewGame { game: game_a.clone() }).expect("insert a");
        repository.insert(NewGame { game: game_b }).expect("insert b");

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, None, 1, 20)
            .expect("should succeed");

        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, game_a.uuid);
        assert_eq!(summaries[0].owner_user_uuid, Some(user_a));
    }

    #[test]
    fn find_paginated_by_user_uuid_filters_by_status() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let user_a = uuid::Uuid::now_v7();
        let user_b = uuid::Uuid::now_v7();
        let active = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::InProgress);
        let closed = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::Closed);
        let aborted = sample_game(uuid::Uuid::now_v7(), user_a, GameStatus::Aborted);
        let other_closed = sample_game(uuid::Uuid::now_v7(), user_b, GameStatus::Closed);
        repository.insert(NewGame { game: active.clone() }).expect("insert active");
        repository.insert(NewGame { game: closed.clone() }).expect("insert closed");
        repository.insert(NewGame { game: aborted.clone() }).expect("insert aborted");
        repository.insert(NewGame { game: other_closed }).expect("insert other");

        let (all, total_all) = repository.find_paginated_by_user_uuid(user_a, None, 1, 20).expect("all");
        assert_eq!(total_all, 3);
        assert_eq!(all.len(), 3);

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Active), 1, 20)
            .expect("active");
        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, active.uuid);

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Closed), 1, 20)
            .expect("closed");
        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, closed.uuid);

        let (summaries, total) = repository
            .find_paginated_by_user_uuid(user_a, Some(GameStatusFilter::Aborted), 1, 20)
            .expect("aborted");
        assert_eq!(total, 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].uuid, aborted.uuid);
    }

    /// 卓番号と作成日時を指定して卓を登録する（並び順テスト用）
    fn insert_game_for_order(
        repository: &SqliteGameRepository,
        owner: uuid::Uuid,
        status: GameStatus,
        game_number: Option<i32>,
        created_at: &str,
    ) -> uuid::Uuid {
        let mut game = sample_game(uuid::Uuid::now_v7(), owner, status);
        game.game_number = game_number;
        let game_uuid = game.uuid;
        repository.insert(NewGame { game }).expect("insert");
        repository
            .connection
            .lock()
            .expect("lock")
            .execute(
                "UPDATE games SET created_at = ?1 WHERE uuid = ?2",
                params![created_at, game_uuid.to_string()],
            )
            .expect("update created_at");
        game_uuid
    }

    /// 作成順 1 → 3 → 2 の成立卓と、未成立卓 2 つを登録し、期待する並び順の UUID を返す
    fn insert_games_for_order(repository: &SqliteGameRepository, owner: uuid::Uuid, status: GameStatus) -> Vec<uuid::Uuid> {
        let number1 = insert_game_for_order(repository, owner, status, Some(1), "2026-12-01T00:00:00+00:00");
        let number3 = insert_game_for_order(repository, owner, status, Some(3), "2026-12-02T00:00:00+00:00");
        let number2 = insert_game_for_order(repository, owner, status, Some(2), "2026-12-03T00:00:00+00:00");
        let unnumbered_old = insert_game_for_order(repository, owner, status, None, "2026-11-30T00:00:00+00:00");
        let unnumbered_new = insert_game_for_order(repository, owner, status, None, "2026-12-04T00:00:00+00:00");
        vec![unnumbered_new, unnumbered_old, number3, number2, number1]
    }

    #[test]
    fn find_paginated_by_status_orders_unnumbered_first_then_by_game_number_desc() {
        for (status, filter) in [
            (GameStatus::InProgress, GameStatusFilter::Active),
            (GameStatus::Closed, GameStatusFilter::Closed),
            (GameStatus::Aborted, GameStatusFilter::Aborted),
        ] {
            let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
            let owner = uuid::Uuid::now_v7();
            let expected = insert_games_for_order(&repository, owner, status);

            let (summaries, _) = repository.find_paginated_by_status(filter, 1, 20).expect("should succeed");
            let actual: Vec<_> = summaries.iter().map(|s| s.uuid).collect();
            assert_eq!(actual, expected, "{:?}", filter);
        }
    }

    #[test]
    fn find_paginated_by_status_keeps_order_across_pages() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let expected = insert_games_for_order(&repository, owner, GameStatus::InProgress);

        let (page1, _) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 1, 3)
            .expect("page 1");
        let (page2, _) = repository
            .find_paginated_by_status(GameStatusFilter::Active, 2, 3)
            .expect("page 2");
        let actual: Vec<_> = page1.iter().chain(page2.iter()).map(|s| s.uuid).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn find_paginated_by_user_uuid_orders_unnumbered_first_then_by_game_number_desc() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let expected = insert_games_for_order(&repository, owner, GameStatus::InProgress);
        insert_game_for_order(
            &repository,
            uuid::Uuid::now_v7(),
            GameStatus::InProgress,
            Some(4),
            "2026-12-05T00:00:00+00:00",
        );

        let (all, _) = repository.find_paginated_by_user_uuid(owner, None, 1, 20).expect("all");
        assert_eq!(all.iter().map(|s| s.uuid).collect::<Vec<_>>(), expected);

        let (active, _) = repository
            .find_paginated_by_user_uuid(owner, Some(GameStatusFilter::Active), 1, 20)
            .expect("active");
        assert_eq!(active.iter().map(|s| s.uuid).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn game_players_rejects_duplicate_user_in_same_game() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");
        let owner = uuid::Uuid::now_v7();
        let game = sample_game(uuid::Uuid::now_v7(), owner, GameStatus::Preparing);
        repository.insert(NewGame { game: game.clone() }).expect("insert");

        // 同一 (game_uuid, user_uuid) の重複挿入は UNIQUE 制約で弾かれる
        let conn = repository.connection.lock().expect("lock");
        let result = conn.execute(
            "INSERT INTO game_players (game_uuid, user_uuid, power, is_accepting_draw, progress_consented, is_owner, requested_power) VALUES (?1, ?2, NULL, 0, 0, 0, NULL)",
            rusqlite::params![game.uuid.to_string(), owner.to_string()],
        );
        assert!(
            result.is_err(),
            "duplicate (game_uuid, user_uuid) must be rejected by UNIQUE constraint"
        );
    }

    #[test]
    fn find_progress_candidates_excludes_aborted_games() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let regulation = Regulation::new(
            FaceType::Girls,
            ProgressMode::Scheduled,
            DurationType::Short,
            chrono::NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
            12,
        )
        .expect("valid regulation");

        let past = chrono::NaiveDate::from_ymd_opt(2026, 4, 18)
            .expect("valid date")
            .and_hms_opt(9, 0, 0)
            .expect("valid datetime");
        let now = chrono::NaiveDate::from_ymd_opt(2026, 4, 19)
            .expect("valid date")
            .and_hms_opt(9, 0, 0)
            .expect("valid datetime");

        let game = Game {
            uuid: uuid::Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation,
            players: vec![Player {
                user_uuid: uuid::Uuid::now_v7(),
                power: Some(Power::France),
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: Some(Power::France),
            }],
            phases: vec![Phase::new_ready()],
            status: GameStatus::Aborted,
            is_draw: false,
            is_solo: false,
            next_update_at: Some(past),
        };

        repository.insert(NewGame { game }).expect("insert should succeed");

        let candidates = repository
            .find_progress_candidates(now)
            .expect("find_progress_candidates should succeed");
        assert!(
            candidates.is_empty(),
            "aborted game should not appear in find_progress_candidates"
        );
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use crate::domain::DurationType;
    use crate::domain::FaceType;
    use crate::domain::Player;
    use crate::domain::ProgressMode;
    use crate::domain::Regulation;

    /// 変更前の開戦前夜の初期領土（補給都市 22 か所のみ）
    fn legacy_ready_phase() -> Phase {
        let mut phase = Phase::new_ready();
        let non_supply = Phase::initial_non_supply_territories();
        phase.territories.retain(|t| !non_supply.contains(t));
        assert_eq!(phase.territories.len(), 22);
        phase
    }

    fn sample_game(phases: Vec<Phase>) -> Game {
        Game {
            uuid: Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation: Regulation::new(
                FaceType::Girls,
                ProgressMode::Scheduled,
                DurationType::Short,
                NaiveDate::from_ymd_opt(2026, 4, 19).expect("valid date"),
                12,
            )
            .expect("valid regulation"),
            players: vec![Player {
                user_uuid: Uuid::now_v7(),
                power: None,
                is_accepting_draw: false,
                progress_consented: false,
                is_idle: false,
                is_owner: true,
                requested_power: None,
            }],
            phases,
            status: GameStatus::Preparing,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        }
    }

    /// 移行処理を未実行の状態に戻してから再実行する
    fn rerun_migration(repository: &SqliteGameRepository) {
        repository
            .connection
            .lock()
            .expect("lock")
            .execute("DELETE FROM schema_migrations", [])
            .expect("reset schema_migrations");
        repository
            .migrate_ready_phase_initial_territories()
            .expect("migration should succeed");
    }

    fn find(repository: &SqliteGameRepository, uuid: Uuid) -> Game {
        repository
            .find_by_uuid(uuid)
            .expect("find should succeed")
            .expect("game should exist")
    }

    #[test]
    fn migration_adds_non_supply_territories_to_ready_games_only() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let ready_game = sample_game(vec![legacy_ready_phase()]);
        let ready_uuid = ready_game.uuid;
        repository.insert(NewGame { game: ready_game }).expect("insert");

        let legacy_ready = legacy_ready_phase();
        let mut spring = Phase::new_spring_main(legacy_ready.year, legacy_ready.index);
        spring.territories = legacy_ready.territories.clone();
        let started_game = sample_game(vec![legacy_ready, spring]);
        let started_uuid = started_game.uuid;
        repository.insert(NewGame { game: started_game }).expect("insert");

        rerun_migration(&repository);

        // 開戦前夜の卓は 42 か所になる
        let ready = find(&repository, ready_uuid);
        assert_eq!(ready.phases.len(), 1);
        assert_eq!(ready.phases[0].territories.len(), 42);
        for t in Phase::initial_non_supply_territories() {
            assert!(ready.phases[0].territories.contains(&t), "{} should be added", t.code());
        }

        // 開戦済みの卓は開戦前夜のフェイズも含めて変更しない
        let started = find(&repository, started_uuid);
        assert!(started.phases.iter().all(|p| p.territories.len() == 22));
    }

    #[test]
    fn migration_does_not_overwrite_existing_territories() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let mut phase = legacy_ready_phase();
        // 盤面の編集で bur をドイツ領にしていた
        phase.territories.push(Territory::new(Power::Germany, "bur"));
        let game = sample_game(vec![phase]);
        let uuid = game.uuid;
        repository.insert(NewGame { game }).expect("insert");

        rerun_migration(&repository);

        let restored = find(&repository, uuid);
        let territories = &restored.phases[0].territories;
        assert_eq!(territories.len(), 42);
        assert_eq!(territories.iter().filter(|t| t.code() == "bur").count(), 1);
        assert!(territories.contains(&Territory::new(Power::Germany, "bur")));
    }

    #[test]
    fn migration_runs_only_once() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let game = sample_game(vec![legacy_ready_phase()]);
        let uuid = game.uuid;
        repository.insert(NewGame { game }).expect("insert");

        rerun_migration(&repository);

        // 移行後に盤面の編集で gas の占領を外す
        let mut edited = find(&repository, uuid);
        edited.phases[0].territories.retain(|t| t.code() != "gas");
        repository.update(&edited).expect("update");

        // 再起動相当（実行済みの記録が残っている状態）で再実行しても戻らない
        repository
            .migrate_ready_phase_initial_territories()
            .expect("migration should succeed");

        let restored = find(&repository, uuid);
        assert_eq!(restored.phases[0].territories.len(), 41);
        assert!(restored.phases[0].territories.iter().all(|t| t.code() != "gas"));
    }

    /// 滅亡国の占領解除の移行処理を未実行の状態に戻してから再実行する
    fn rerun_release_migration(repository: &SqliteGameRepository) {
        repository
            .connection
            .lock()
            .expect("lock")
            .execute(
                "DELETE FROM schema_migrations WHERE name = ?1",
                params![SqliteGameRepository::MIGRATION_RELEASE_ELIMINATED_TERRITORIES],
            )
            .expect("reset schema_migrations");
        repository
            .migrate_release_eliminated_power_territories()
            .expect("migration should succeed");
    }

    fn army(power: Power, code: &str) -> Unit {
        Unit::new_army(power, Province::from_code(code).expect("valid province"))
    }

    fn phase_with(mut phase: Phase, units: Vec<Unit>, territories: Vec<Territory>) -> Phase {
        phase.units = units;
        phase.territories = territories;
        phase
    }

    #[test]
    fn release_migration_removes_eliminated_power_territories_from_all_phases_except_ready() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let austria_boh = Territory::new(Power::Austria, "boh");
        let germany_mun = Territory::new(Power::Germany, "mun");
        let phases = vec![
            // 開戦前夜：盤面の編集でオーストリアのユニットと補給都市を外していても変更しない
            phase_with(
                Phase::new_ready(),
                vec![army(Power::Germany, "mun")],
                vec![austria_boh.clone(), germany_mun.clone()],
            ),
            // 春：オーストリアは補給都市がないがユニットが残っているので変更しない
            phase_with(
                Phase::new_spring_main(1902, 5),
                vec![army(Power::Austria, "boh"), army(Power::Germany, "mun")],
                vec![austria_boh.clone(), germany_mun.clone()],
            ),
            // 調整：ユニットが解体されて滅亡したので外す
            phase_with(
                Phase::new_adjustment(1902, 8),
                vec![army(Power::Germany, "mun")],
                vec![austria_boh.clone(), germany_mun.clone()],
            ),
            // 感想戦：直前の盤面を引き継いでいるので外す
            phase_with(
                Phase::new_debrief(1902, 9),
                vec![army(Power::Germany, "mun")],
                vec![austria_boh.clone(), germany_mun.clone()],
            ),
        ];
        let game = sample_game(phases);
        let uuid = game.uuid;
        repository.insert(NewGame { game }).expect("insert");

        rerun_release_migration(&repository);

        let restored = find(&repository, uuid);
        assert_eq!(restored.phases[0].territories, vec![austria_boh.clone(), germany_mun.clone()]);
        assert_eq!(restored.phases[1].territories, vec![austria_boh, germany_mun.clone()]);
        assert_eq!(restored.phases[2].territories, vec![germany_mun.clone()]);
        assert_eq!(restored.phases[3].territories, vec![germany_mun]);
    }

    #[test]
    fn release_migration_runs_only_once() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let game = sample_game(vec![phase_with(
            Phase::new_spring_main(1903, 10),
            Vec::new(),
            vec![Territory::new(Power::Austria, "boh")],
        )]);
        let uuid = game.uuid;
        repository.insert(NewGame { game }).expect("insert");

        // 起動時に実行済みの記録があるため、再実行しても変更しない
        repository
            .migrate_release_eliminated_power_territories()
            .expect("migration should succeed");
        assert_eq!(find(&repository, uuid).phases[0].territories.len(), 1);

        rerun_release_migration(&repository);
        assert!(find(&repository, uuid).phases[0].territories.is_empty());
    }

    /// クローズ済みの卓の勝敗を埋める移行処理を未実行の状態に戻してから再実行する
    fn rerun_closed_game_results_migration(repository: &SqliteGameRepository) {
        repository
            .connection
            .lock()
            .expect("lock")
            .execute(
                "DELETE FROM schema_migrations WHERE name = ?1",
                params![SqliteGameRepository::MIGRATION_CLOSED_GAME_RESULTS],
            )
            .expect("reset schema_migrations");
        repository.migrate_closed_game_results().expect("migration should succeed");
    }

    /// フランスが補給都市 18 か所を持つ盤面の占領情報
    fn solo_territories() -> Vec<Territory> {
        [
            "par", "mar", "bre", "bel", "hol", "den", "nwy", "swe", "spa", "por", "tun", "ser", "rum", "bul", "gre", "ber",
            "mun", "kie",
        ]
        .into_iter()
        .map(|code| Territory::new(Power::France, code))
        .collect()
    }

    #[test]
    fn closed_game_results_migration_fills_result_from_final_board() {
        let repository = SqliteGameRepository::new_in_memory().expect("repository should initialize");

        let final_phases = |territories: Vec<Territory>| {
            vec![
                phase_with(Phase::new_fall_retreat(1905, 9), Vec::new(), territories.clone()),
                phase_with(Phase::new_debrief(1905, 10), Vec::new(), territories),
            ]
        };

        // 単独勝利で終わってクローズした卓（勝敗のフラグが消えている）
        let mut solo = sample_game(final_phases(solo_territories()));
        solo.status = GameStatus::Closed;
        // 引き分けで終わってクローズした卓（勝敗のフラグが消えている）
        let mut draw = sample_game(final_phases(vec![Territory::new(Power::France, "par")]));
        draw.status = GameStatus::Closed;
        // すでに勝敗のフラグがある卓は変更しない
        let mut flagged = sample_game(final_phases(solo_territories()));
        flagged.status = GameStatus::Closed;
        flagged.is_draw = true;
        // 感想戦中の卓は変更しない
        let mut debrief = sample_game(final_phases(solo_territories()));
        debrief.status = GameStatus::Draw;
        // 中止の卓は変更しない
        let mut aborted = sample_game(vec![Phase::new_ready()]);
        aborted.status = GameStatus::Aborted;

        for game in [&solo, &draw, &flagged, &debrief, &aborted] {
            repository.insert(NewGame { game: game.clone() }).expect("insert");
        }

        rerun_closed_game_results_migration(&repository);

        let flags = |uuid| {
            let game = find(&repository, uuid);
            (game.is_solo, game.is_draw)
        };
        assert_eq!(flags(solo.uuid), (true, false));
        assert_eq!(flags(draw.uuid), (false, true));
        assert_eq!(flags(flagged.uuid), (false, true));
        assert_eq!(flags(debrief.uuid), (false, false));
        assert_eq!(flags(aborted.uuid), (false, false));
    }
}
