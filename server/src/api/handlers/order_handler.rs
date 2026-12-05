// ============================================================================
// imports
// ============================================================================

use std::collections::HashMap;

use axum::extract::Extension;
use axum::extract::Json;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::ApiErrorResponse;
use super::AppState;
use super::DiscordIdentityProvider;
use super::GameRepository;
use super::GameService;
use super::GetGameError;
use super::RepositoryError;
use super::RequesterAccessToken;
use super::SqliteOrderSubmissionRepository;
use super::UserRepository;
use super::game_handler::optional_bearer_token;
use crate::Order;
use crate::OrderKind;
use crate::Province;
use crate::Unit;
use crate::UserRecord;
use crate::repositories::NewOrderSubmission;
use crate::repositories::OrderSubmissionRecord;
use crate::services::GetOrdersCommand;
use crate::services::OrderSpec;
use crate::services::OrdersError;
use crate::services::OrdersView;
use crate::services::SubmitOrdersCommand;

// ============================================================================
// definitions
// ============================================================================

///
/// 命令確定リクエストボディの構造体
///
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PutOrdersRequestBody {
    pub season: String,
    pub phase_kind: String,
    #[serde(default)]
    pub orders: Vec<OrderBody>,
}

///
/// 命令確定リクエストの命令の構造体
///
/// 命令の確定の履歴にも、この形の JSON で残す（値の無いフィールドは出さない）。
///
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub(crate) struct OrderBody {
    pub unit_power: String,
    pub unit_kind: String,
    pub location: String,
    pub order_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_dest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_convoy: Option<bool>,
}

/// 命令確定リクエストの命令の構造体への変換の実装（From トレイト）
impl From<&OrderSpec> for OrderBody {
    fn from(spec: &OrderSpec) -> Self {
        Self {
            unit_power: spec.unit_power.clone(),
            unit_kind: spec.unit_kind.clone(),
            location: spec.location.clone(),
            order_kind: spec.order_kind.clone(),
            dest: spec.dest.clone(),
            target_location: spec.target_location.clone(),
            target_dest: spec.target_dest.clone(),
            via_convoy: spec.via_convoy,
        }
    }
}

///
/// 命令の確定の履歴取得のクエリパラメータの構造体
///
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GetOrderSubmissionsQueryParams {
    pub season: Option<String>,
}

///
/// 命令の確定の履歴取得レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrderSubmissionsResponse {
    pub submissions: Vec<OrderSubmissionResponse>,
}

///
/// 命令の確定の履歴 1 件分の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrderSubmissionResponse {
    pub id: i64,
    /// 受けた時刻（JST、`YYYY-MM-DD HH:mm:ss`）
    pub created_at: String,
    pub user: OrderSubmissionUserResponse,
    /// 視点変更で実際に操作した管理者（視点変更していなければ `None`）
    pub actor: Option<OrderSubmissionUserResponse>,
    pub power: Option<String>,
    pub season: String,
    pub phase_kind: String,
    pub status: u16,
    pub error_code: Option<String>,
    /// 送られた命令（読めなかったときは `None`）
    pub orders: Option<Vec<OrderBody>>,
}

///
/// 命令の確定の履歴のユーザーの構造体
///
/// Discord の数値 ID は画面に出さない方針のため含めない。
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrderSubmissionUserResponse {
    pub username: String,
    pub global_name: Option<String>,
    pub avatar_url: Option<String>,
}

///
/// 命令の確定の履歴取得エラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OrderSubmissionsError {
    Unauthorized,
    Forbidden,
    NotFound,
    Repository(RepositoryError),
}

///
/// 命令取得・確定レスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrdersResponse {
    pub season: String,
    pub phase_kind: String,
    pub power: String,
    pub needs_action: bool,
    pub orders: Vec<OrderEntryResponse>,
    pub options: Vec<UnitOptionsResponse>,
    pub adjustment: Option<AdjustmentResponse>,
}

///
/// 命令の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrderEntryResponse {
    pub unit_power: String,
    pub unit_kind: String,
    pub location: String,
    pub order_kind: String,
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
/// ユニットごとの命令候補の構造体
///
/// メインフェイズでは `move_dests`・`convoy_dests`・`support_targets`・`convoy_targets` を、
/// 撤退フェイズでは `retreat_dests` を返す（フェイズに関係しないフィールドは省略する）。
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct UnitOptionsResponse {
    pub unit_power: String,
    pub unit_kind: String,
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub move_dests: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub convoy_dests: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub support_targets: Option<Vec<SupportTargetResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub convoy_targets: Option<Vec<ConvoyTargetResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retreat_dests: Option<Vec<String>>,
}

///
/// 支援候補の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct SupportTargetResponse {
    pub target_location: String,
    /// 支援先（`null` は維持の支援）
    pub target_dests: Vec<Option<String>>,
}

///
/// 輸送候補の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct ConvoyTargetResponse {
    pub target_location: String,
    pub target_dests: Vec<String>,
}

///
/// 調整フェイズの候補の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct AdjustmentResponse {
    pub build_count: usize,
    pub disband_count: usize,
    pub buildable: Vec<BuildableResponse>,
}

///
/// 増設できる地域の構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct BuildableResponse {
    pub location: String,
    pub unit_kinds: Vec<String>,
}

///
/// 命令 API のエラーレスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OrdersErrorResponse {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

// ============================================================================
// functions
// ============================================================================

///
/// 命令取得リクエスト Axum ハンドラ関数
///
pub(crate) async fn get_games_orders<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    headers: HeaderMap,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(&game_uuid_str) else {
        return invalid_game_uuid_response();
    };
    let access_token = extract_access_token(&headers);

    let game_service = std::sync::Arc::clone(&state.game_service);
    let result =
        tokio::task::spawn_blocking(move || handle_get_orders(&game_service, GetOrdersCommand { access_token, game_uuid })).await;

    into_response(result)
}

///
/// 命令確定リクエスト Axum ハンドラ関数
///
pub(crate) async fn put_games_orders<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    headers: HeaderMap,
    requester: Option<Extension<RequesterAccessToken>>,
    Json(body): Json<PutOrdersRequestBody>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(&game_uuid_str) else {
        return invalid_game_uuid_response();
    };
    let command = SubmitOrdersCommand {
        access_token: extract_access_token(&headers),
        game_uuid,
        season: body.season,
        phase_kind: body.phase_kind,
        orders: body
            .orders
            .into_iter()
            .map(|o| OrderSpec {
                unit_power: o.unit_power,
                unit_kind: o.unit_kind,
                location: o.location,
                order_kind: o.order_kind,
                dest: o.dest,
                target_location: o.target_location,
                target_dest: o.target_dest,
                via_convoy: o.via_convoy,
            })
            .collect(),
    };

    // 定時進行とぶつからないよう、卓更新ロックを取ってから確定する
    let _game_update_guard = state.game_update_lock.lock().await;
    let game_service = std::sync::Arc::clone(&state.game_service);
    let order_submissions = std::sync::Arc::clone(&state.order_submission_repository);
    let requester_access_token = requester.map(|Extension(RequesterAccessToken(token))| token);
    let result = tokio::task::spawn_blocking(move || {
        handle_put_orders(&game_service, &order_submissions, command, requester_access_token.as_deref())
    })
    .await;
    drop(_game_update_guard);

    into_response(result)
}

/// 命令取得の純粋関数（テスト可能）
pub(crate) fn handle_get_orders<U, G>(
    service: &GameService<U, G>,
    command: GetOrdersCommand,
) -> Result<OrdersResponse, OrdersError>
where
    U: UserRepository,
    G: GameRepository,
{
    service.get_orders(command).map(to_orders_response)
}

///
/// 命令確定の純粋関数（テスト可能）
///
/// 確定のたびに（成功・失敗とも）命令の確定の履歴を 1 行足し、標準出力にも 1 行出す。
/// 認証に失敗したリクエストは残さない。履歴の書き込みに失敗しても、確定の結果は変えない。
///
/// `requester_access_token` は成り代わりで差し替える前の本人のトークン（成り代わりした管理者を残すため）。
///
pub(crate) fn handle_put_orders<U, G>(
    service: &GameService<U, G>,
    order_submissions: &SqliteOrderSubmissionRepository,
    command: SubmitOrdersCommand,
    requester_access_token: Option<&str>,
) -> Result<OrdersResponse, OrdersError>
where
    U: UserRepository,
    G: GameRepository,
{
    let game_uuid = command.game_uuid;
    let access_token = command.access_token.clone();
    let season = command.season.clone();
    let phase_kind = command.phase_kind.clone();
    let order_count = command.orders.len();
    let orders_json = serde_json::to_string(&command.orders.iter().map(OrderBody::from).collect::<Vec<_>>())
        .unwrap_or_else(|_| "null".to_string());

    let outcome = service.submit_orders(command);

    if let Some(submitter) = outcome.submitter {
        let actor_user_uuid = resolve_actor_user_uuid(service, &access_token, requester_access_token, submitter.user_uuid);
        let (status, error_code) = match &outcome.result {
            Ok(_) => (StatusCode::OK, None),
            Err(error) => {
                let (status, code) = status_and_code(error);
                (status, Some(code))
            }
        };
        let submission = NewOrderSubmission {
            game_uuid,
            user_uuid: submitter.user_uuid,
            actor_user_uuid,
            power: submitter.power.map(|p| p.symbol().to_string()),
            season,
            phase_kind,
            orders_json,
            status: status.as_u16(),
            error_code: error_code.map(str::to_string),
            created_at: chrono::Utc::now(),
        };
        println!("{}", order_submission_log_line(&submission, order_count));
        if let Err(error) = order_submissions.insert(&submission) {
            eprintln!("failed to record order submission: {}", error);
        }
    }

    outcome.result.map(to_orders_response)
}

///
/// 成り代わりで実際に操作したユーザーの UUID を返す
///
/// 本人のトークンが無い・差し替えていない・本人と確定したユーザーが同じ場合は `None` を返す。
///
fn resolve_actor_user_uuid<U, G>(
    service: &GameService<U, G>,
    access_token: &str,
    requester_access_token: Option<&str>,
    user_uuid: Uuid,
) -> Option<Uuid>
where
    U: UserRepository,
    G: GameRepository,
{
    let requester_access_token = requester_access_token.map(str::trim).filter(|t| !t.is_empty())?;
    if requester_access_token == access_token.trim() {
        return None;
    }
    match service.find_viewer_user(requester_access_token) {
        Ok(user) => user.map(|u| u.uuid).filter(|uuid| *uuid != user_uuid),
        Err(error) => {
            eprintln!("failed to resolve the requester of order submission: {}", error);
            None
        }
    }
}

/// 命令の確定を標準出力に出す 1 行を組み立てる（命令の中身は出さない）
fn order_submission_log_line(submission: &NewOrderSubmission, order_count: usize) -> String {
    let mut line = format!("[orders] game={} user={}", submission.game_uuid, submission.user_uuid);
    if let Some(actor) = submission.actor_user_uuid {
        line.push_str(&format!(" actor={}", actor));
    }
    line.push_str(&format!(
        " power={} season={} phase={} status={}",
        submission.power.as_deref().unwrap_or("-"),
        submission.season,
        submission.phase_kind,
        submission.status
    ));
    if let Some(code) = &submission.error_code {
        line.push_str(&format!(" error={}", code));
    }
    line.push_str(&format!(" count={}", order_count));
    line
}

///
/// 命令の確定の履歴取得リクエスト Axum ハンドラ関数
///
/// 成り代わり（`X-Impersonate-User-Name`）付きでも、切り替え先ではなくトークンの本人で判定する。
///
pub(crate) async fn get_games_order_submissions<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    Query(params): Query<GetOrderSubmissionsQueryParams>,
    headers: HeaderMap,
    requester: Option<Extension<RequesterAccessToken>>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(&game_uuid_str) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiErrorResponse {
                code: "invalid_request",
                message: "game_uuid is invalid".to_string(),
            }),
        )
            .into_response();
    };
    let access_token = requester_access_token(&headers, requester.map(|Extension(requester)| requester));

    let game_service = std::sync::Arc::clone(&state.game_service);
    let order_submissions = std::sync::Arc::clone(&state.order_submission_repository);
    let result = tokio::task::spawn_blocking(move || {
        handle_get_order_submissions(
            &game_service,
            &order_submissions,
            &access_token,
            game_uuid,
            params.season.as_deref(),
        )
    })
    .await;

    match result {
        Ok(Ok(response)) => (StatusCode::OK, Json(response)).into_response(),
        Ok(Err(error)) => {
            let (status, code, message) = match error {
                OrderSubmissionsError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized", "unauthorized".to_string()),
                OrderSubmissionsError::Forbidden => (
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "only administrators can view order submissions".to_string(),
                ),
                OrderSubmissionsError::NotFound => (StatusCode::NOT_FOUND, "not_found", "game not found".to_string()),
                OrderSubmissionsError::Repository(error) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "repository_error",
                    format!("repository error: {}", error),
                ),
            };
            (status, Json(ApiErrorResponse { code, message })).into_response()
        }
        Err(join_err) => {
            eprintln!("order submissions task failed: {}", join_err);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiErrorResponse {
                    code: "internal_error",
                    message: "internal server error".to_string(),
                }),
            )
                .into_response()
        }
    }
}

///
/// 命令の確定の履歴取得の純粋関数（テスト可能）
///
/// `access_token` はトークンの本人（成り代わりの切り替え先ではない）のもの。
/// 卓の状態（感想戦・クローズ・中止）にかかわらず返す。
///
pub(crate) fn handle_get_order_submissions<U, G>(
    service: &GameService<U, G>,
    order_submissions: &SqliteOrderSubmissionRepository,
    access_token: &str,
    game_uuid: Uuid,
    season: Option<&str>,
) -> Result<OrderSubmissionsResponse, OrderSubmissionsError>
where
    U: UserRepository,
    G: GameRepository,
{
    let requester = service
        .find_viewer_user(access_token)
        .map_err(OrderSubmissionsError::Repository)?
        .ok_or(OrderSubmissionsError::Unauthorized)?;
    if !requester.is_admin {
        return Err(OrderSubmissionsError::Forbidden);
    }

    service.get_game(game_uuid).map_err(|error| match error {
        GetGameError::NotFound => OrderSubmissionsError::NotFound,
        GetGameError::Repository(error) => OrderSubmissionsError::Repository(error),
    })?;

    let season = season.map(str::trim).filter(|s| !s.is_empty());
    let records = order_submissions
        .find_by_game(game_uuid, season)
        .map_err(OrderSubmissionsError::Repository)?;

    let mut users: HashMap<Uuid, Option<UserRecord>> = HashMap::new();
    let mut find_user = |user_uuid: Uuid| -> Result<OrderSubmissionUserResponse, OrderSubmissionsError> {
        let user = match users.entry(user_uuid) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                service
                    .find_user_by_uuid(user_uuid)
                    .map_err(OrderSubmissionsError::Repository)?,
            ),
        };
        Ok(to_submission_user(user.as_ref()))
    };

    let submissions = records
        .into_iter()
        .map(|record| {
            let user = find_user(record.user_uuid)?;
            let actor = record.actor_user_uuid.map(&mut find_user).transpose()?;
            Ok(to_submission_response(record, user, actor))
        })
        .collect::<Result<Vec<_>, OrderSubmissionsError>>()?;

    Ok(OrderSubmissionsResponse { submissions })
}

/// ユーザーを履歴のユーザーの形に変換する（ユーザーが見つからないときは `username` を空にする）
fn to_submission_user(user: Option<&UserRecord>) -> OrderSubmissionUserResponse {
    match user {
        Some(user) => OrderSubmissionUserResponse {
            username: user.username.clone(),
            global_name: user.global_name.clone(),
            avatar_url: user.avatar_url.clone(),
        },
        None => OrderSubmissionUserResponse {
            username: String::new(),
            global_name: None,
            avatar_url: None,
        },
    }
}

/// 命令の確定の履歴をレスポンスの形に変換する
fn to_submission_response(
    record: OrderSubmissionRecord,
    user: OrderSubmissionUserResponse,
    actor: Option<OrderSubmissionUserResponse>,
) -> OrderSubmissionResponse {
    let jst = chrono::FixedOffset::east_opt(9 * 60 * 60).expect("JST offset should be valid");
    OrderSubmissionResponse {
        id: record.id,
        created_at: record.created_at.with_timezone(&jst).format("%Y-%m-%d %H:%M:%S").to_string(),
        user,
        actor,
        power: record.power,
        season: record.season,
        phase_kind: record.phase_kind,
        status: record.status,
        error_code: record.error_code,
        orders: serde_json::from_str(&record.orders_json).ok(),
    }
}

///
/// リクエストした本人のアクセストークンを返す
///
/// ミドルウェアが残した本人のトークンを使う（成り代わりで差し替えた Authorization ヘッダのトークンは使わない）。
/// 残っていない場合は Authorization ヘッダから取り出す（無い場合は空文字）。
///
pub(crate) fn requester_access_token(headers: &HeaderMap, requester: Option<RequesterAccessToken>) -> String {
    match requester {
        Some(RequesterAccessToken(token)) => token,
        None => extract_access_token(headers),
    }
}

/// Authorization ヘッダからアクセストークンを取り出す（無い場合は空文字）
fn extract_access_token(headers: &HeaderMap) -> String {
    optional_bearer_token(headers.get("authorization").and_then(|v| v.to_str().ok())).to_string()
}

/// game_uuid 不正時のレスポンスを生成する
fn invalid_game_uuid_response() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(OrdersErrorResponse {
            code: "invalid_request",
            message: "game_uuid is invalid".to_string(),
            location: None,
        }),
    )
        .into_response()
}

/// 処理結果を HTTP レスポンスに変換する
fn into_response(result: Result<Result<OrdersResponse, OrdersError>, tokio::task::JoinError>) -> Response {
    match result {
        Ok(Ok(response)) => (StatusCode::OK, Json(response)).into_response(),
        Ok(Err(error)) => {
            let (status, body) = to_error_response(error);
            (status, Json(body)).into_response()
        }
        Err(join_err) => {
            eprintln!("orders task failed: {}", join_err);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(OrdersErrorResponse {
                    code: "internal_error",
                    message: "internal server error".to_string(),
                    location: None,
                }),
            )
                .into_response()
        }
    }
}

/// サービスのエラーの HTTP ステータスとエラーコードを返す
fn status_and_code(error: &OrdersError) -> (StatusCode, &'static str) {
    match error {
        OrdersError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
        OrdersError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
        OrdersError::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
        OrdersError::PhaseConflict => (StatusCode::CONFLICT, "phase_conflict"),
        OrdersError::InvalidOrder { .. } => (StatusCode::BAD_REQUEST, "invalid_order"),
        OrdersError::Repository(_) => (StatusCode::INTERNAL_SERVER_ERROR, "repository_error"),
    }
}

/// サービスのエラーを HTTP ステータスとエラーレスポンスに変換する
fn to_error_response(error: OrdersError) -> (StatusCode, OrdersErrorResponse) {
    let (status, code) = status_and_code(&error);
    let message = match &error {
        OrdersError::Forbidden(message) => message.clone(),
        OrdersError::InvalidOrder { message, .. } => message.clone(),
        other => other.to_string(),
    };
    let location = match error {
        OrdersError::InvalidOrder { location, .. } => location,
        _ => None,
    };
    (status, OrdersErrorResponse { code, message, location })
}

/// 地域コード（盤面と同じ形）を返す
fn code(province: Province) -> String {
    province.code_with_coast().to_string()
}

/// ユニット種別の記号（小文字）を返す
fn unit_kind(unit: &Unit) -> String {
    unit.kind_code().to_string()
}

/// 命令をレスポンス形式に変換する
fn to_order_entry(order: &Order) -> OrderEntryResponse {
    let (order_kind, dest, target_location, target_dest, via_convoy) = match &order.kind {
        OrderKind::Hold(_) => ("hold", None, None, None, None),
        OrderKind::Move(m) => ("move", Some(code(m.dest)), None, None, Some(m.via_convoy)),
        OrderKind::Support(s) => (
            "support",
            None,
            Some(code(s.target_unit.location)),
            s.target_dest.map(code),
            None,
        ),
        OrderKind::Convoy(c) => (
            "convoy",
            None,
            Some(code(c.target_unit.location)),
            Some(code(c.target_dest)),
            None,
        ),
        OrderKind::Retreat(r) => ("retreat", Some(code(r.dest)), None, None, None),
        OrderKind::Build(_) => ("build", None, None, None, None),
        OrderKind::Disband(_) => ("disband", None, None, None, None),
    };
    OrderEntryResponse {
        unit_power: order.unit.power.symbol().to_string(),
        unit_kind: unit_kind(&order.unit),
        location: code(order.unit.location),
        order_kind: order_kind.to_string(),
        dest,
        target_location,
        target_dest,
        via_convoy,
    }
}

/// 命令と候補をレスポンス形式に変換する
fn to_orders_response(view: OrdersView) -> OrdersResponse {
    let mut options: Vec<UnitOptionsResponse> = view
        .main_options
        .iter()
        .map(|o| UnitOptionsResponse {
            unit_power: o.unit.power.symbol().to_string(),
            unit_kind: unit_kind(&o.unit),
            location: code(o.unit.location),
            move_dests: Some(o.move_dests.iter().copied().map(code).collect()),
            convoy_dests: Some(o.convoy_dests.iter().copied().map(code).collect()),
            support_targets: Some(
                o.support_targets
                    .iter()
                    .map(|s| SupportTargetResponse {
                        target_location: code(s.target.location),
                        target_dests: s.dests.iter().map(|d| d.map(code)).collect(),
                    })
                    .collect(),
            ),
            convoy_targets: Some(
                o.convoy_targets
                    .iter()
                    .map(|c| ConvoyTargetResponse {
                        target_location: code(c.target.location),
                        target_dests: c.dests.iter().copied().map(code).collect(),
                    })
                    .collect(),
            ),
            retreat_dests: None,
        })
        .collect();
    options.extend(view.retreat_options.iter().map(|(unit, dests)| UnitOptionsResponse {
        unit_power: unit.power.symbol().to_string(),
        unit_kind: unit_kind(unit),
        location: code(unit.location),
        move_dests: None,
        convoy_dests: None,
        support_targets: None,
        convoy_targets: None,
        retreat_dests: Some(dests.iter().copied().map(code).collect()),
    }));

    OrdersResponse {
        season: view.season,
        phase_kind: view.phase_kind.to_string(),
        power: view.power.symbol().to_string(),
        needs_action: view.needs_action,
        orders: view.orders.iter().map(to_order_entry).collect(),
        options,
        adjustment: view.adjustment.map(|a| AdjustmentResponse {
            build_count: a.build_count,
            disband_count: a.disband_count,
            buildable: a
                .buildable
                .iter()
                .map(|s| {
                    let mut unit_kinds = Vec::new();
                    if s.army {
                        unit_kinds.push("a".to_string());
                    }
                    if s.fleet {
                        unit_kinds.push("f".to_string());
                    }
                    BuildableResponse {
                        location: code(s.location),
                        unit_kinds,
                    }
                })
                .collect(),
        }),
    }
}
