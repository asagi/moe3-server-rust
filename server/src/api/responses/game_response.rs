// ============================================================================
// imports
// ============================================================================

use serde::Serialize;
use uuid::Uuid;

// ============================================================================
// definitions
// ============================================================================

///
/// 卓情報取得レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GetGameResponse {
    pub game: GetGameResponseGame,
}

///
/// 卓情報取得レスポンスのゲーム詳細構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GetGameResponseGame {
    pub game_uuid: Uuid,
    pub game_number: Option<i32>,
    pub status: String,
    pub seasons: Vec<String>,
    pub phase_kind: String,
    pub next_update_at: Option<String>,
    pub draw_proposal: bool,
    pub is_private: bool,
    pub is_owner: bool,
    pub regulation: GameListItemRegulation,
    pub start_at: String,
    pub players: Vec<GetGameResponsePlayer>,
    pub is_joined: bool,
    /// 卓主が書く募集情報のコメント。未記入は `None`
    pub comment: Option<String>,
}

///
/// 卓情報取得レスポンスのプレイヤー構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GetGameResponsePlayer {
    pub user: GetGameResponseUser,
    pub is_owner: bool,
    pub requested_power: Option<String>,
    pub power: Option<String>,
    pub is_eliminated: bool,
}

///
/// 卓情報取得レスポンスのユーザー構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GetGameResponseUser {
    pub discord_user_id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_url: Option<String>,
}

///
/// 卓作成レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct CreateGameResponse {
    pub game_uuid: Uuid,
    pub owner_user_uuid: Uuid,
    pub requested_power: Option<String>,
}

///
/// 卓参加レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct JoinGameResponse {
    pub game_uuid: Uuid,
    pub user_uuid: Uuid,
    pub requested_power: Option<String>,
}

///
/// 卓のコメント設定レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetCommentResponse {
    pub game_uuid: Uuid,
    pub comment: Option<String>,
}

///
/// 和平終了フラグ設定レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetDrawProposalResponse {
    pub game_uuid: Uuid,
    pub draw_proposal: bool,
}

///
/// ユニット配置制御レスポンスのユニットボディ構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct UnitResponseBody {
    pub power: String,
    pub kind: String,
}

///
/// ユニット配置制御レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetUnitResponse {
    pub game_uuid: Uuid,
    pub location: String,
    pub unit: Option<UnitResponseBody>,
}

///
/// 占領情報編集レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetTerritoryResponse {
    pub game_uuid: Uuid,
    pub code: String,
    pub power: Option<String>,
}

///
/// 進行モード変更レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetProgressModeResponse {
    pub game_uuid: Uuid,
    pub progress_mode: String,
}

///
/// 即時進行合意設定レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetProgressConsensusResponse {
    pub game_uuid: Uuid,
    pub agreed: bool,
}

///
/// 次回更新時刻変更レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetNextUpdateAtResponse {
    pub game_uuid: Uuid,
    pub next_update_at: String,
    pub following_update_at: Option<String>,
}

///
/// 開始日・更新時刻変更レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SetStartResponse {
    pub game_uuid: Uuid,
    pub start_at: String,
    pub next_update_at: String,
    pub following_update_at: Option<String>,
}

///
/// 卓一覧レスポンスのレギュレーション構造体
///
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GameListItemRegulation {
    pub face_type: String,
    pub progress_mode: String,
    pub duration_type: String,
}

///
/// 卓一覧レスポンスの卓概要構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameListItem {
    pub game_uuid: Uuid,
    pub game_number: Option<i32>,
    pub status: String,
    pub season: Option<String>,
    pub next_update_at: Option<String>,
    pub regulation: GameListItemRegulation,
    pub player_count: u64,
    pub is_owner: bool,
    /// 鍵卓かどうか（鍵のキーワードそのものは返さない）
    pub is_private: bool,
    /// 卓主のプロフィール（卓主が見つからない場合は `None`）
    pub owner: Option<GameListItemOwner>,
    /// 勝敗（`"solo"` か `"draw"`）。感想戦中・クローズ済み以外の卓は `None`
    pub result: Option<String>,
    /// 最後に遊んだシーズン（例: `"1905 年秋"`）。感想戦中・クローズ済み以外の卓は `None`
    pub final_season: Option<String>,
}

///
/// 卓一覧レスポンスの卓主構造体
///
/// Discord の数値 ID は画面に出さない方針のため含めない。アバターは一覧では使わないため含めない。
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameListItemOwner {
    pub username: String,
    pub global_name: Option<String>,
}

///
/// 卓一覧レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GetGamesResponse {
    pub games: Vec<GameListItem>,
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
}

///
/// 外交履歴取得レスポンスのメッセージ構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameLogMessage {
    pub message_uuid: Uuid,
    pub sender: Option<String>,
    /// 送信者種別（"power" / "user" / "admin" / "system"）
    pub sender_kind: String,
    /// 送信者種別が "user" のときの送信ユーザー
    pub sender_user: Option<GameLogSenderUser>,
    /// 送信ユーザーの UUID（sender_user 解決用の内部値で、レスポンスには含めない）
    #[serde(skip)]
    pub sender_user_uuid: Option<Uuid>,
    pub turn: String,
    pub context: Option<String>,
    pub kind: String,
    pub recipients: Option<Vec<String>>,
    pub created_at: String,
    /// システムメッセージの種類と値（システムメッセージ以外、または種類が不明な場合は null）
    pub notice: Option<GameLogNotice>,
}

///
/// 外交履歴取得レスポンスのシステムメッセージの種類と値の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameLogNotice {
    /// 種類（例: "unit_placed"）
    #[serde(rename = "type")]
    pub notice_type: String,
    /// 本文の組み立てに使った値（国・地域・ユニット種別はコードで表す）
    pub params: serde_json::Value,
}

///
/// 外交履歴取得レスポンスの送信ユーザー構造体
///
/// Discord の数値 ID は画面に出さない方針のため含めない。
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameLogSenderUser {
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_url: Option<String>,
}

///
/// 外交履歴取得レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GetGameLogsResponse {
    pub messages: Vec<GameLogMessage>,
}

///
/// 命令解決履歴取得レスポンスのユニット構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameResultUnitResponse {
    pub power: String,
    pub kind: String,
    pub location: String,
}

///
/// 命令解決履歴取得レスポンスの命令構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameResultOrderResponse {
    pub power: String,
    pub unit_kind: String,
    pub location: String,
    pub order_kind: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_dest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via_convoy: Option<bool>,
}

///
/// 命令解決履歴取得レスポンスのフェイズ構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameResultPhaseResponse {
    pub status: String,
    pub orders: Vec<GameResultOrderResponse>,
}

///
/// 命令解決履歴取得レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GetGameResultResponse {
    pub units: Vec<GameResultUnitResponse>,
    pub main_phase: GameResultPhaseResponse,
    pub retreat_phase: Option<GameResultPhaseResponse>,
    pub adjustment_phase: Option<GameResultPhaseResponse>,
}

///
/// 盤面取得レスポンスのユニット構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameBoardUnitResponse {
    pub power: String,
    pub kind: String,
    pub location: String,
    /// 撃退されたユニットか
    pub dislodged: bool,
    /// 攻撃元の地域（撃退されていない場合と、海路で攻められた場合は `null`）
    pub dislodged_from: Option<String>,
}

///
/// 盤面取得レスポンスの占領情報構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameBoardTerritoryResponse {
    pub power: String,
    pub code: String,
}

///
/// 盤面取得レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GetGameBoardResponse {
    pub season: String,
    pub phase_kind: String,
    pub units: Vec<GameBoardUnitResponse>,
    pub territories: Vec<GameBoardTerritoryResponse>,
    pub powers: Vec<GameBoardPowerResponse>,
}

///
/// 盤面取得レスポンスの国ごとの状況構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct GameBoardPowerResponse {
    pub power: String,
    pub supply_centers: usize,
    pub armies: usize,
    pub fleets: usize,
    pub needs_action: bool,
    /// 即時進行に合意しているか（過去のシーズンでは `null`）
    pub progress_consented: Option<bool>,
    /// 無政府状態か（過去のシーズンでは `null`）
    pub is_idle: Option<bool>,
    /// 担当者の最終アクセスからの経過分数（過去のシーズン・担当者がいない国では `null`）
    pub absent_minutes: Option<i64>,
    pub is_eliminated: bool,
}
