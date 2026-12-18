// ============================================================================
// imports
// ============================================================================

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Json;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::Event;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use futures_util::stream;
use serde::Deserialize;
use serde::Serialize;
use strum::IntoEnumIterator;
use tokio::sync::broadcast;
use uuid::Uuid;

use super::ApiErrorResponse;
use super::AppState;
use super::DiscordIdentityProvider;
use super::GameLogMessage;
use super::GameRepository;
use super::GameService;
use super::GameStatus;
use super::GetGameMessagesStreamQueryParams;
use super::PostGameMessageHandlerError;
use super::PostGameMessageRequestBody;
use super::Power;
use super::RepositoryError;
use super::SqliteMessageRepository;
use super::UserRepository;
use super::game_handler::LogViewer;
use super::game_handler::apply_log_access_control;
use super::game_handler::attach_sender_users;
use super::game_handler::is_admin_view_all_requested;
use super::game_handler::is_impersonating;
use super::game_handler::is_power_eliminated;
use super::game_handler::log_viewer_of;
use super::game_handler::optional_bearer_token;
use super::game_handler::phase_kind_str;
use super::game_handler::to_game_log_message_full;
use crate::repositories::ReadStateKey;
use crate::repositories::ReadStateRecord;

// ============================================================================
// definitions
// ============================================================================

/// 発言本文の最大文字数
const MAX_CONTEXT_CHARS: usize = 2000;

/// SSE の接続維持用コメントの送信間隔
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// SSE の再接続時に最後に受け取ったイベント ID を指定するヘッダ名
const LAST_EVENT_ID_HEADER: &str = "last-event-id";

///
/// 発言投稿リクエストの構造体
///
#[derive(Debug, Clone)]
pub(crate) struct PostGameMessageRequest {
    pub authorization: Option<String>,
    /// 管理者による成り代わり（X-Impersonate-User-Name）付きのリクエストかどうか
    pub is_impersonating: bool,
    pub game_uuid: Uuid,
    pub body: PostGameMessageRequestBody,
}

///
/// 発言種別（投稿用）の列挙体
///
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PostKind {
    Public,
    Confidential,
    Personal,
}

///
/// SSE の season イベントのデータ構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
struct SeasonEventData {
    season: String,
}

///
/// SSE の phase イベントのデータ構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
struct PhaseEventData {
    season: String,
    phase_kind: &'static str,
}

///
/// SSE の board イベントのデータ構造体（中身は空）
///
#[derive(Debug, Clone, Serialize, PartialEq)]
struct BoardEventData {}

///
/// SSE の read_state イベントのデータ構造体（中身は空）
///
#[derive(Debug, Clone, Serialize, PartialEq)]
struct ReadStateEventData {}

///
/// SSE 配信で受信者に通知済みのシーズン・フェイズ種別の構造体
///
#[derive(Debug, Clone, Copy)]
struct KnownPhase<'a> {
    season: &'a str,
    phase_kind: &'a str,
    /// 通知済みの国ごとの状況の指紋（未取得なら `None`。この場合は board イベントを送らない）
    board: Option<&'a str>,
}

///
/// SSE 配信の差分取得結果の構造体
///
#[derive(Debug, Clone, PartialEq)]
struct StreamUpdate {
    /// 次回の差分取得の起点となるメッセージ UUID（非公開のメッセージも含めて進める）
    cursor: Option<Uuid>,
    /// シーズンが切り替わった場合の新しいシーズン
    new_season: Option<String>,
    /// フェイズ種別が切り替わった場合の新しいフェイズ種別
    new_phase_kind: Option<&'static str>,
    /// 現在の国ごとの状況の指紋
    board: String,
    /// 国ごとの状況が変わったか（board イベントを送るか）
    board_changed: bool,
    /// 受信者に配信するメッセージ
    messages: Vec<GameLogMessage>,
}

///
/// SSE 配信の受信者の列挙体
///
/// 担当国は卓の状況に応じて変わるため、ユーザー UUID で持ち、取得のたびに解決する。
///
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamViewer {
    /// ユーザー（未認証は `None`）
    User(Option<Uuid>),
    /// 管理者による全件閲覧
    AdminAll,
}

///
/// SSE 配信の状態の構造体
///
struct StreamState<U, G>
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
{
    game_service: Arc<GameService<U, G>>,
    user_repository: Arc<U>,
    message_repository: Arc<SqliteMessageRepository>,
    receiver: broadcast::Receiver<Uuid>,
    /// 既読の位置の更新通知（受信者本人のものだけを read_state イベントとして送る）
    read_state_receiver: broadcast::Receiver<ReadStateKey>,
    game_uuid: Uuid,
    viewer_user_uuid: Option<Uuid>,
    /// 管理者による全件閲覧（接続時に X-Admin-View: all を指定した管理者）かどうか
    admin_view_all: bool,
    cursor: Option<Uuid>,
    season: String,
    phase_kind: &'static str,
    board: Option<String>,
    pending: VecDeque<Event>,
    needs_fetch: bool,
}

///
/// 既読の位置の更新リクエストボディの構造体
///
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PutReadStateRequestBody {
    /// 発言の UUID（初めて開いた時点の記録では、卓に発言がない場合に `null`）
    #[serde(default)]
    pub message_uuid: Option<String>,
}

///
/// 既読の位置のレスポンスの構造体
///
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct ReadStateResponse {
    /// 初めて卓を開いた時点の最新の発言の UUID（未記録は `null`、発言がない時点で記録した場合は `""`）
    pub since: Option<String>,
    /// チャンネル ID ごとの最後に読んだ発言の UUID
    pub channels: BTreeMap<String, String>,
}

///
/// 既読の位置の API のリクエストの構造体
///
#[derive(Debug, Clone)]
pub(crate) struct ReadStateRequest {
    pub authorization: Option<String>,
    /// 管理者による成り代わり（X-Impersonate-User-Name）付きのリクエストかどうか
    pub is_impersonating: bool,
    pub game_uuid: Uuid,
}

///
/// 既読の位置の更新対象の列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadStateTarget {
    /// 初めて卓を開いた時点
    Since(Option<String>),
    /// チャンネル（チャンネル ID と発言の UUID）
    Channel(String, Option<String>),
}

///
/// 既読の位置の API のエラーの列挙体
///
#[derive(Debug)]
pub(crate) enum ReadStateHandlerError {
    InvalidRequest(String),
    Unauthorized,
    NotFound,
    Repository(RepositoryError),
}

/// 既読の位置の API のエラーの列挙体の実装
impl ReadStateHandlerError {
    fn status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Repository(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn to_api_error_response(&self) -> ApiErrorResponse {
        let (code, message) = match self {
            Self::InvalidRequest(message) => ("invalid_request", message.clone()),
            Self::Unauthorized => ("unauthorized", "unauthorized".to_string()),
            Self::NotFound => ("not_found", "game not found".to_string()),
            Self::Repository(error) => ("repository_error", error.to_string()),
        };
        ApiErrorResponse { code, message }
    }
}

// ============================================================================
// functions
// ============================================================================

///
/// 発言投稿リクエスト Axum ハンドラ関数
///
pub(crate) async fn post_games_messages<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    headers: HeaderMap,
    Json(body): Json<PostGameMessageRequestBody>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(&game_uuid_str) else {
        let error = PostGameMessageHandlerError::InvalidGameUuid;
        return (error.status(), Json(error.to_api_error_response())).into_response();
    };

    let request = PostGameMessageRequest {
        authorization: headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string()),
        is_impersonating: is_impersonating(&headers),
        game_uuid,
        body,
    };

    let state_clone = state.clone();

    // 投稿先シーズンの判定と保存の間にフェイズが進まないよう、卓の更新ロックを取得する
    let _game_update_guard = state.game_update_lock.lock().await;
    let result = tokio::task::spawn_blocking(move || {
        handle_post_games_messages(
            &state_clone.game_service,
            state_clone.user_repository.as_ref(),
            state_clone.message_repository.as_ref(),
            request,
        )
    })
    .await;
    drop(_game_update_guard);

    match result {
        Ok(Ok(message)) => (StatusCode::CREATED, Json(message)).into_response(),
        Ok(Err(error)) => (error.status(), Json(error.to_api_error_response())).into_response(),
        Err(join_err) => {
            eprintln!("post_games_messages task failed: {}", join_err);
            internal_error_response()
        }
    }
}

///
/// 発言投稿の純粋関数（テスト可能）
///
/// - 通常の発言は、卓が進行中なら担当国の発言、開戦前夜・感想戦ならユーザーの発言として記録する。
/// - 管理人発言（`as_admin: true`）は、成り代わりなしの管理者本人だけが公式声明として投稿できる。
///
pub(crate) fn handle_post_games_messages<U, G>(
    service: &GameService<U, G>,
    user_repository: &U,
    message_repository: &SqliteMessageRepository,
    request: PostGameMessageRequest,
) -> Result<GameLogMessage, PostGameMessageHandlerError>
where
    U: UserRepository,
    G: GameRepository,
{
    // 認証
    let access_token = optional_bearer_token(request.authorization.as_deref());
    if access_token.is_empty() {
        return Err(PostGameMessageHandlerError::Unauthorized);
    }
    let user = user_repository
        .find_by_access_token(access_token)
        .map_err(PostGameMessageHandlerError::Repository)?
        .ok_or(PostGameMessageHandlerError::Unauthorized)?;

    // リクエストボディの形式チェック
    let body = request.body;
    let kind = parse_post_kind(&body.kind)?;
    validate_context(&body.context)?;
    let recipients = match (kind, body.recipients.as_deref()) {
        (PostKind::Confidential, Some(symbols)) => parse_recipients(symbols)?,
        (PostKind::Confidential, None) => {
            return Err(PostGameMessageHandlerError::InvalidRecipients(
                "recipients is required for confidential".to_string(),
            ));
        }
        (_, Some(_)) => {
            return Err(PostGameMessageHandlerError::InvalidRecipients(
                "recipients is allowed only for confidential".to_string(),
            ));
        }
        (_, None) => Vec::new(),
    };

    // 卓の状態チェック
    let game = service.get_game(request.game_uuid).map_err(|error| match error {
        crate::GetGameError::NotFound => PostGameMessageHandlerError::NotFound,
        crate::GetGameError::Repository(error) => PostGameMessageHandlerError::Repository(error),
    })?;
    if matches!(game.status, GameStatus::Closed | GameStatus::Aborted) {
        return Err(PostGameMessageHandlerError::GameNotAcceptingMessages);
    }
    // 撤退フェイズ・調整フェイズは管理人発言を含めてすべての発言を受け付けない
    if is_phase_closed_for_messages(&game) {
        return Err(PostGameMessageHandlerError::PhaseNotAcceptingMessages);
    }
    let turn = game.current_turn();

    let new_message = if body.as_admin {
        // 管理人発言
        if request.is_impersonating {
            return Err(PostGameMessageHandlerError::AdminPostNotAllowed(
                "admin post is not allowed while impersonating".to_string(),
            ));
        }
        if !user.is_admin {
            return Err(PostGameMessageHandlerError::AdminPostNotAllowed(
                "only administrators can post as admin".to_string(),
            ));
        }
        if kind != PostKind::Public {
            return Err(PostGameMessageHandlerError::InvalidKind(
                "admin post must be public".to_string(),
            ));
        }
        crate::NewChatMessage {
            sender_kind: crate::MessageSenderKind::Admin,
            sender_power: None,
            sender_user_uuid: user.uuid,
            turn,
            context: body.context,
            kind: crate::MessageKind::public(),
        }
    } else {
        // 通常の発言
        let player = game
            .players
            .iter()
            .find(|player| player.user_uuid == user.uuid)
            .ok_or(PostGameMessageHandlerError::NotAPlayer)?;

        if game.status == GameStatus::InProgress {
            // 進行中は担当国の発言
            let power = player.power.ok_or(PostGameMessageHandlerError::NotAPlayer)?;
            // 滅亡した国は、公式声明を亡国会話として保存し、機密書簡は書けない
            let is_eliminated = is_power_eliminated(power, &game);
            if is_eliminated && kind == PostKind::Confidential {
                return Err(PostGameMessageHandlerError::PowerEliminated);
            }
            if recipients.contains(&power) {
                return Err(PostGameMessageHandlerError::InvalidRecipients(
                    "recipients must not include sender's own power".to_string(),
                ));
            }
            let message_kind = match kind {
                PostKind::Public if is_eliminated => crate::MessageKind::ghost(),
                PostKind::Public => crate::MessageKind::public(),
                PostKind::Confidential => crate::MessageKind::confidential(recipients),
                PostKind::Personal => crate::MessageKind::personal(),
            };
            crate::NewChatMessage {
                sender_kind: crate::MessageSenderKind::Power,
                sender_power: Some(power),
                sender_user_uuid: user.uuid,
                turn,
                context: body.context,
                kind: message_kind,
            }
        } else {
            // 開戦前夜・感想戦はユーザーの発言で、公式声明のみ投稿できる
            if kind != PostKind::Public {
                return Err(PostGameMessageHandlerError::InvalidKind(
                    "only public messages are allowed before the game starts or during debrief".to_string(),
                ));
            }
            crate::NewChatMessage {
                sender_kind: crate::MessageSenderKind::User,
                sender_power: None,
                sender_user_uuid: user.uuid,
                turn,
                context: body.context,
                kind: crate::MessageKind::public(),
            }
        }
    };

    let record = message_repository
        .append_chat_message(game.uuid, new_message)
        .map_err(PostGameMessageHandlerError::Repository)?;

    let mut messages = vec![to_game_log_message_full(record)];
    attach_sender_users(&mut messages, user_repository).map_err(PostGameMessageHandlerError::Repository)?;
    Ok(messages.remove(0))
}

/// 最新フェイズが発言を受け付けないフェイズ（撤退フェイズ・調整フェイズ）かどうかを返す
fn is_phase_closed_for_messages(game: &crate::Game) -> bool {
    matches!(
        game.phases.last().map(|phase| &phase.kind),
        Some(crate::PhaseKind::SpringRetreat(_)) | Some(crate::PhaseKind::FallRetreat(_)) | Some(crate::PhaseKind::Adjustment(_))
    )
}

/// 投稿用の発言種別を解析する
fn parse_post_kind(kind: &str) -> Result<PostKind, PostGameMessageHandlerError> {
    match kind {
        "public" => Ok(PostKind::Public),
        "confidential" => Ok(PostKind::Confidential),
        "personal" => Ok(PostKind::Personal),
        _ => Err(PostGameMessageHandlerError::InvalidKind(
            "kind must be one of public, confidential, personal".to_string(),
        )),
    }
}

/// 本文を検証する
fn validate_context(context: &str) -> Result<(), PostGameMessageHandlerError> {
    if context.trim().is_empty() {
        return Err(PostGameMessageHandlerError::EmptyContext);
    }
    if context.chars().count() > MAX_CONTEXT_CHARS {
        return Err(PostGameMessageHandlerError::ContextTooLong(MAX_CONTEXT_CHARS));
    }
    Ok(())
}

/// 宛先の国コード一覧を解析し、国の並び順に並べ替えて返す
fn parse_recipients(symbols: &[String]) -> Result<Vec<Power>, PostGameMessageHandlerError> {
    if symbols.is_empty() {
        return Err(PostGameMessageHandlerError::InvalidRecipients(
            "recipients must not be empty".to_string(),
        ));
    }

    let mut recipients = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let power = Power::from_symbol(symbol.trim())
            .ok_or_else(|| PostGameMessageHandlerError::InvalidRecipients(format!("unknown power in recipients: {}", symbol)))?;
        if recipients.contains(&power) {
            return Err(PostGameMessageHandlerError::InvalidRecipients(
                "recipients must not contain duplicates".to_string(),
            ));
        }
        recipients.push(power);
    }

    Ok(Power::iter().filter(|power| recipients.contains(power)).collect())
}

///
/// 発言のリアルタイム配信（SSE）リクエスト Axum ハンドラ関数
///
pub(crate) async fn get_games_messages_stream<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    headers: HeaderMap,
    Path(game_uuid_str): Path<String>,
    Query(query): Query<GetGameMessagesStreamQueryParams>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(&game_uuid_str) else {
        return bad_request_response("game_uuid is invalid");
    };

    // 再接続時は Last-Event-ID ヘッダを優先し、無ければ after クエリを使う
    let last_event_id = headers
        .get(LAST_EVENT_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let after = match last_event_id.or(query.after).as_deref().map(Uuid::parse_str) {
        Some(Ok(uuid)) => Some(uuid),
        Some(Err(_)) => return bad_request_response("after (or Last-Event-ID) is invalid"),
        None => None,
    };

    let authorization = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let admin_view_requested = is_admin_view_all_requested(&headers);

    // 取りこぼしを防ぐため、起点を決める前に保存通知を購読しておく
    let receiver = state.message_repository.subscribe();
    let read_state_receiver = state.message_repository.subscribe_read_state();

    let game_service = Arc::clone(&state.game_service);
    let message_repository = Arc::clone(&state.message_repository);
    let init_result = tokio::task::spawn_blocking(move || {
        let game = game_service.get_game(game_uuid)?;
        let viewer_user = game_service
            .find_viewer_user(optional_bearer_token(authorization.as_deref()))
            .map_err(crate::GetGameError::Repository)?;
        let viewer_user_uuid = viewer_user.as_ref().map(|user| user.uuid);
        let admin_view_all = log_viewer_of(&game, viewer_user.as_ref(), admin_view_requested) == LogViewer::AdminAll;
        // 起点の指定が無い場合は、接続時点より後のメッセージだけを配信する
        let cursor = match after {
            Some(after) => Some(after),
            None => message_repository
                .find_latest_message_uuid(game_uuid)
                .map_err(crate::GetGameError::Repository)?,
        };
        Ok::<_, crate::GetGameError>((
            game.current_turn(),
            phase_kind_str(&game),
            board_fingerprint(&game),
            viewer_user_uuid,
            admin_view_all,
            cursor,
        ))
    })
    .await;

    let (season, phase_kind, board, viewer_user_uuid, admin_view_all, cursor) = match init_result {
        Ok(Ok(initial)) => initial,
        Ok(Err(crate::GetGameError::NotFound)) => {
            return (
                StatusCode::NOT_FOUND,
                Json(ApiErrorResponse {
                    code: "not_found",
                    message: "game not found".to_string(),
                }),
            )
                .into_response();
        }
        Ok(Err(crate::GetGameError::Repository(error))) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ApiErrorResponse {
                    code: "repository_error",
                    message: error.to_string(),
                }),
            )
                .into_response();
        }
        Err(join_err) => {
            eprintln!("get_games_messages_stream task failed: {}", join_err);
            return internal_error_response();
        }
    };

    let stream_state = StreamState {
        game_service: Arc::clone(&state.game_service),
        user_repository: Arc::clone(&state.user_repository),
        message_repository: Arc::clone(&state.message_repository),
        receiver,
        read_state_receiver,
        game_uuid,
        viewer_user_uuid,
        admin_view_all,
        cursor,
        season,
        phase_kind,
        board: Some(board),
        pending: VecDeque::new(),
        // 起点が指定された再接続では、取りこぼした分をすぐに送り直す
        needs_fetch: after.is_some(),
    };

    let event_stream = stream::unfold(stream_state, next_stream_event);

    Sse::new(event_stream)
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL).text("ping"))
        .into_response()
}

///
/// SSE で次に送るイベントを返す
///
/// 保存通知（フェイズ進行時の卓更新通知を含む）を待ち、対象卓の通知を受けたら差分を取得してイベントにする。
/// 通知チャネルが閉じられた場合や差分取得に失敗した場合はストリームを終了する
/// （クライアントは Last-Event-ID 付きで再接続することで続きを受け取れる）。
///
async fn next_stream_event<U, G>(mut state: StreamState<U, G>) -> Option<(Result<Event, Infallible>, StreamState<U, G>)>
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
{
    loop {
        if let Some(event) = state.pending.pop_front() {
            return Some((Ok(event), state));
        }

        if !state.needs_fetch {
            let notified = tokio::select! {
                received = state.receiver.recv() => StreamNotification::Game(received),
                received = state.read_state_receiver.recv() => StreamNotification::ReadState(received),
            };
            match notified {
                StreamNotification::Game(Ok(game_uuid)) if game_uuid == state.game_uuid => {}
                StreamNotification::Game(Ok(_)) => continue,
                // 通知を取りこぼした可能性があるので差分を取得する
                StreamNotification::Game(Err(broadcast::error::RecvError::Lagged(_))) => {}
                StreamNotification::ReadState(Ok(key)) => {
                    if is_own_read_state(key, state.game_uuid, state.viewer_user_uuid) {
                        push_read_state_event(&mut state.pending);
                    }
                    continue;
                }
                // 取りこぼした通知が本人のものだった可能性があるので送っておく（フロントは取得 API を呼び直すだけ）
                StreamNotification::ReadState(Err(broadcast::error::RecvError::Lagged(_))) => {
                    if state.viewer_user_uuid.is_some() {
                        push_read_state_event(&mut state.pending);
                    }
                    continue;
                }
                StreamNotification::Game(Err(broadcast::error::RecvError::Closed))
                | StreamNotification::ReadState(Err(broadcast::error::RecvError::Closed)) => return None,
            }
        }
        state.needs_fetch = false;

        let game_service = Arc::clone(&state.game_service);
        let user_repository = Arc::clone(&state.user_repository);
        let message_repository = Arc::clone(&state.message_repository);
        let game_uuid = state.game_uuid;
        let viewer = if state.admin_view_all {
            StreamViewer::AdminAll
        } else {
            StreamViewer::User(state.viewer_user_uuid)
        };
        let cursor = state.cursor;
        let season = state.season.clone();
        let phase_kind = state.phase_kind;
        let board = state.board.clone();
        let update = tokio::task::spawn_blocking(move || {
            collect_stream_update(
                &game_service,
                user_repository.as_ref(),
                message_repository.as_ref(),
                game_uuid,
                viewer,
                cursor,
                KnownPhase {
                    season: &season,
                    phase_kind,
                    board: board.as_deref(),
                },
            )
        })
        .await;

        let update = match update {
            Ok(Ok(update)) => update,
            Ok(Err(error)) => {
                eprintln!(
                    "failed to collect message stream update (game_uuid={}): {}",
                    state.game_uuid, error
                );
                return None;
            }
            Err(join_err) => {
                eprintln!("message stream task failed (game_uuid={}): {}", state.game_uuid, join_err);
                return None;
            }
        };

        state.cursor = update.cursor;
        if let Some(new_season) = update.new_season {
            match Event::default().event("season").json_data(SeasonEventData {
                season: new_season.clone(),
            }) {
                Ok(event) => state.pending.push_back(event),
                Err(error) => eprintln!("failed to serialize season event: {}", error),
            }
            state.season = new_season;
        }
        if let Some(new_phase_kind) = update.new_phase_kind {
            match Event::default().event("phase").json_data(PhaseEventData {
                season: state.season.clone(),
                phase_kind: new_phase_kind,
            }) {
                Ok(event) => state.pending.push_back(event),
                Err(error) => eprintln!("failed to serialize phase event: {}", error),
            }
            state.phase_kind = new_phase_kind;
        }
        if update.board_changed {
            // 中身は空。フロントは盤面取得 API を読み直す
            match Event::default().event("board").json_data(BoardEventData {}) {
                Ok(event) => state.pending.push_back(event),
                Err(error) => eprintln!("failed to serialize board event: {}", error),
            }
        }
        state.board = Some(update.board);
        for message in update.messages {
            match Event::default()
                .id(message.message_uuid.to_string())
                .event("message")
                .json_data(&message)
            {
                Ok(event) => state.pending.push_back(event),
                Err(error) => eprintln!("failed to serialize message event: {}", error),
            }
        }
    }
}

///
/// SSE 配信で待ち受ける通知の列挙体
///
enum StreamNotification {
    /// 卓の更新（メッセージの保存・フェイズ進行など）
    Game(Result<Uuid, broadcast::error::RecvError>),
    /// 既読の位置の更新
    ReadState(Result<ReadStateKey, broadcast::error::RecvError>),
}

/// 既読の位置の更新通知が、この SSE の受信者本人のものかを返す
fn is_own_read_state(key: ReadStateKey, game_uuid: Uuid, viewer_user_uuid: Option<Uuid>) -> bool {
    key.game_uuid == game_uuid && Some(key.user_uuid) == viewer_user_uuid
}

/// read_state イベントを送信待ちに積む（中身は空。フロントは既読の位置の取得 API を呼び直す）
fn push_read_state_event(pending: &mut VecDeque<Event>) {
    match Event::default().event("read_state").json_data(ReadStateEventData {}) {
        Ok(event) => pending.push_back(event),
        Err(error) => eprintln!("failed to serialize read_state event: {}", error),
    }
}

///
/// SSE 配信の差分を取得する純粋関数（テスト可能）
///
/// 公開範囲は外交履歴取得 API と同じ。卓のステータスや担当国は取得のたびに読み直す。
///
fn collect_stream_update<U, G>(
    service: &GameService<U, G>,
    user_repository: &U,
    message_repository: &SqliteMessageRepository,
    game_uuid: Uuid,
    viewer: StreamViewer,
    cursor: Option<Uuid>,
    known: KnownPhase<'_>,
) -> Result<StreamUpdate, StreamUpdateError>
where
    U: UserRepository,
    G: GameRepository,
{
    let game = service.get_game(game_uuid).map_err(StreamUpdateError::Game)?;
    let records = message_repository
        .find_by_game_after(game_uuid, cursor)
        .map_err(StreamUpdateError::Repository)?;

    let next_cursor = records.last().map(|record| record.message_uuid).or(cursor);

    let current_season = game.current_turn();
    let new_season = (current_season != known.season).then_some(current_season);
    let current_phase_kind = phase_kind_str(&game);
    let new_phase_kind = (current_phase_kind != known.phase_kind).then_some(current_phase_kind);
    let board = board_fingerprint(&game);
    let board_changed = known.board.is_some_and(|known_board| known_board != board);

    let viewer = match viewer {
        StreamViewer::AdminAll => LogViewer::AdminAll,
        StreamViewer::User(viewer_user_uuid) => LogViewer::Power(viewer_user_uuid.and_then(|viewer| {
            game.players
                .iter()
                .find(|player| player.user_uuid == viewer)
                .and_then(|player| player.power)
        })),
    };
    let mut messages = apply_log_access_control(records, &game, viewer);
    attach_sender_users(&mut messages, user_repository).map_err(StreamUpdateError::Repository)?;

    Ok(StreamUpdate {
        cursor: next_cursor,
        new_season,
        new_phase_kind,
        board,
        board_changed,
        messages,
    })
}

///
/// 国ごとの状況（補給都市・ユニット数・即時進行合意・無政府状態）の指紋を返す
///
/// 状況が変わったかを判定するためだけに使う。命令の確定は他国に知らせないため含めない。
///
fn board_fingerprint(game: &crate::Game) -> String {
    let Some(phase) = game.phases.last() else {
        return String::new();
    };
    Power::iter()
        .map(|power| {
            let fleets = phase.units.iter().filter(|u| u.power == power && u.is_fleet()).count();
            let units = phase.count_units(&power);
            let player = game.players.iter().find(|p| p.power == Some(power));
            let consented = player.is_some_and(|p| p.progress_consented);
            // 滅亡した国の無政府状態は表示に影響しないので含めない
            let idle = player.is_some_and(|p| p.is_idle) && !game.is_power_eliminated(power);
            format!(
                "{}:{}:{}:{}:{}:{}",
                power.symbol(),
                phase.count_supply_centers(&power),
                units - fleets,
                fleets,
                consented,
                idle
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

///
/// SSE 配信の差分取得エラーの列挙体
///
#[derive(Debug)]
enum StreamUpdateError {
    Game(crate::GetGameError),
    Repository(RepositoryError),
}

/// SSE 配信の差分取得エラーの列挙体の実装（fmt::Display トレイト）
impl std::fmt::Display for StreamUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Game(error) => write!(f, "{}", error),
            Self::Repository(error) => write!(f, "{}", error),
        }
    }
}

///
/// 既読の位置の取得リクエスト Axum ハンドラ関数
///
pub(crate) async fn get_games_read_state<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    headers: HeaderMap,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    run_read_state_request(state, &game_uuid_str, &headers, None).await
}

///
/// 初めて卓を開いた時点の既読の位置の記録リクエスト Axum ハンドラ関数
///
pub(crate) async fn put_games_read_state_since<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path(game_uuid_str): Path<String>,
    headers: HeaderMap,
    Json(body): Json<PutReadStateRequestBody>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let target = ReadStateTarget::Since(body.message_uuid);
    run_read_state_request(state, &game_uuid_str, &headers, Some(target)).await
}

///
/// チャンネルの既読の位置の更新リクエスト Axum ハンドラ関数
///
pub(crate) async fn put_games_read_state_channel<U, G, D>(
    State(state): State<AppState<U, G, D>>,
    Path((game_uuid_str, channel_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<PutReadStateRequestBody>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let target = ReadStateTarget::Channel(channel_id, body.message_uuid);
    run_read_state_request(state, &game_uuid_str, &headers, Some(target)).await
}

/// 既読の位置の API の共通処理（`target` が `None` なら取得、`Some` なら更新）
async fn run_read_state_request<U, G, D>(
    state: AppState<U, G, D>,
    game_uuid_str: &str,
    headers: &HeaderMap,
    target: Option<ReadStateTarget>,
) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let Ok(game_uuid) = Uuid::parse_str(game_uuid_str) else {
        return bad_request_response("game_uuid is invalid");
    };
    let request = ReadStateRequest {
        authorization: headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string()),
        is_impersonating: is_impersonating(headers),
        game_uuid,
    };

    let result = tokio::task::spawn_blocking(move || match target {
        None => handle_get_read_state(
            &state.game_service,
            state.user_repository.as_ref(),
            state.message_repository.as_ref(),
            request,
        ),
        Some(target) => handle_put_read_state(
            &state.game_service,
            state.user_repository.as_ref(),
            state.message_repository.as_ref(),
            request,
            target,
        ),
    })
    .await;

    match result {
        Ok(Ok(response)) => (StatusCode::OK, Json(response)).into_response(),
        Ok(Err(error)) => (error.status(), Json(error.to_api_error_response())).into_response(),
        Err(join_err) => {
            eprintln!("read_state task failed: {}", join_err);
            internal_error_response()
        }
    }
}

///
/// 既読の位置の取得の純粋関数（テスト可能）
///
/// 成り代わり中は、成り代わり先のユーザーの既読の位置を返す。
///
pub(crate) fn handle_get_read_state<U, G>(
    service: &GameService<U, G>,
    user_repository: &U,
    message_repository: &SqliteMessageRepository,
    request: ReadStateRequest,
) -> Result<ReadStateResponse, ReadStateHandlerError>
where
    U: UserRepository,
    G: GameRepository,
{
    let user_uuid = authenticate_read_state_user(user_repository, &request)?;
    ensure_game_exists(service, request.game_uuid)?;
    find_read_state_response(message_repository, request.game_uuid, user_uuid)
}

///
/// 既読の位置の更新の純粋関数（テスト可能）
///
/// - 初めて開いた時点（`since`）は、すでに記録がある場合は何もしない。
/// - チャンネルは、今の値より新しい発言の UUID の場合だけ更新する。
/// - 成り代わり中は何もせず成功する（管理者が見ただけで、そのユーザーの発言を既読にしないため）。
///
/// 更新後の既読の位置を返す。
///
pub(crate) fn handle_put_read_state<U, G>(
    service: &GameService<U, G>,
    user_repository: &U,
    message_repository: &SqliteMessageRepository,
    request: ReadStateRequest,
    target: ReadStateTarget,
) -> Result<ReadStateResponse, ReadStateHandlerError>
where
    U: UserRepository,
    G: GameRepository,
{
    let user_uuid = authenticate_read_state_user(user_repository, &request)?;

    // リクエストの形式チェック
    enum Update {
        Since(Option<Uuid>),
        Channel(String, Uuid),
    }
    let update = match target {
        ReadStateTarget::Since(message_uuid) => Update::Since(message_uuid.as_deref().map(parse_message_uuid).transpose()?),
        ReadStateTarget::Channel(channel_id, message_uuid) => {
            validate_channel_id(&channel_id)?;
            let message_uuid = message_uuid
                .as_deref()
                .ok_or_else(|| ReadStateHandlerError::InvalidRequest("message_uuid is required".to_string()))?;
            Update::Channel(channel_id, parse_message_uuid(message_uuid)?)
        }
    };

    ensure_game_exists(service, request.game_uuid)?;

    if !request.is_impersonating {
        match update {
            Update::Since(message_uuid) => message_repository
                .record_read_state_since(request.game_uuid, user_uuid, message_uuid)
                .map_err(ReadStateHandlerError::Repository)?,
            Update::Channel(channel_id, message_uuid) => message_repository
                .record_read_state_channel(request.game_uuid, user_uuid, &channel_id, message_uuid)
                .map_err(ReadStateHandlerError::Repository)?,
        };
    }

    find_read_state_response(message_repository, request.game_uuid, user_uuid)
}

/// 既読の位置の API を呼んだユーザー（成り代わり中は成り代わり先）の UUID を返す
fn authenticate_read_state_user<U>(user_repository: &U, request: &ReadStateRequest) -> Result<Uuid, ReadStateHandlerError>
where
    U: UserRepository,
{
    let access_token = optional_bearer_token(request.authorization.as_deref());
    if access_token.is_empty() {
        return Err(ReadStateHandlerError::Unauthorized);
    }
    user_repository
        .find_by_access_token(access_token)
        .map_err(ReadStateHandlerError::Repository)?
        .map(|user| user.uuid)
        .ok_or(ReadStateHandlerError::Unauthorized)
}

/// 卓があることを確かめる（参加しているかどうかは問わない）
fn ensure_game_exists<U, G>(service: &GameService<U, G>, game_uuid: Uuid) -> Result<(), ReadStateHandlerError>
where
    U: UserRepository,
    G: GameRepository,
{
    service.get_game(game_uuid).map(|_| ()).map_err(|error| match error {
        crate::GetGameError::NotFound => ReadStateHandlerError::NotFound,
        crate::GetGameError::Repository(error) => ReadStateHandlerError::Repository(error),
    })
}

/// 既読の位置を読み出してレスポンスにする
fn find_read_state_response(
    message_repository: &SqliteMessageRepository,
    game_uuid: Uuid,
    user_uuid: Uuid,
) -> Result<ReadStateResponse, ReadStateHandlerError> {
    let ReadStateRecord { since, channels } = message_repository
        .find_read_state(game_uuid, user_uuid)
        .map_err(ReadStateHandlerError::Repository)?;
    Ok(ReadStateResponse { since, channels })
}

/// 発言の UUID の形を確かめる（その卓の発言かどうかまでは確かめない）
fn parse_message_uuid(value: &str) -> Result<Uuid, ReadStateHandlerError> {
    Uuid::parse_str(value.trim()).map_err(|_| ReadStateHandlerError::InvalidRequest("message_uuid is invalid".to_string()))
}

///
/// チャンネル ID の形を確かめる
///
/// `"open"` か、国のコード（`a` `e` `f` `g` `i` `r` `t`）の 1〜7 文字であること。並び順やメンバーの妥当性までは確かめない。
///
fn validate_channel_id(channel_id: &str) -> Result<(), ReadStateHandlerError> {
    let is_power_codes = (1..=Power::iter().count()).contains(&channel_id.chars().count())
        && channel_id
            .chars()
            .all(|c| Power::iter().any(|power| power.symbol() == c.to_string()));
    if channel_id == "open" || is_power_codes {
        Ok(())
    } else {
        Err(ReadStateHandlerError::InvalidRequest("channel_id is invalid".to_string()))
    }
}

/// 400 Bad Request（invalid_request）レスポンスを生成する
fn bad_request_response(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiErrorResponse {
            code: "invalid_request",
            message: message.to_string(),
        }),
    )
        .into_response()
}

/// 500 Internal Server Error レスポンスを生成する
fn internal_error_response() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiErrorResponse {
            code: "internal_error",
            message: "internal server error".to_string(),
        }),
    )
        .into_response()
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use chrono::Utc;

    use super::*;
    use crate::domain::DurationType;
    use crate::domain::FaceType;
    use crate::domain::Game;
    use crate::domain::Phase;
    use crate::domain::Player;
    use crate::domain::ProgressMode;
    use crate::domain::Province;
    use crate::domain::Regulation;
    use crate::domain::Unit;
    use crate::repositories::GameStatusFilter;
    use crate::repositories::GameSummary;
    use crate::repositories::NewGame;
    use crate::repositories::NewUser;
    use crate::repositories::UserId;
    use crate::repositories::UserProfileUpdate;
    use crate::repositories::UserRecord;

    // ------------------------------------------------------------------------
    // test doubles
    // ------------------------------------------------------------------------

    #[derive(Debug, Clone)]
    struct InMemoryUserRepository {
        users: Vec<UserRecord>,
    }

    impl UserRepository for InMemoryUserRepository {
        fn find_by_uuid(&self, user_uuid: Uuid) -> Result<Option<UserRecord>, RepositoryError> {
            Ok(self.users.iter().find(|user| user.uuid == user_uuid).cloned())
        }

        fn find_by_discord_user_id(&self, _discord_user_id: &str) -> Result<Option<UserRecord>, RepositoryError> {
            Ok(None)
        }

        fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, RepositoryError> {
            Ok(self.users.iter().find(|user| user.username == username).cloned())
        }

        fn find_by_access_token(&self, access_token: &str) -> Result<Option<UserRecord>, RepositoryError> {
            Ok(self.users.iter().find(|user| user.access_token == access_token).cloned())
        }

        fn update_last_access_at_by_access_token(
            &self,
            _access_token: &str,
            _last_access_at: DateTime<Utc>,
        ) -> Result<bool, RepositoryError> {
            Ok(false)
        }

        fn update_access_token(
            &self,
            _id: UserId,
            _current_token: &str,
            _new_token: &str,
        ) -> Result<UserRecord, RepositoryError> {
            Err(RepositoryError::Unavailable("not used".to_string()))
        }

        fn insert(&self, _new_user: NewUser) -> Result<UserRecord, RepositoryError> {
            Err(RepositoryError::Unavailable("not used".to_string()))
        }

        fn update_profile(&self, _id: UserId, _profile: UserProfileUpdate) -> Result<UserRecord, RepositoryError> {
            Err(RepositoryError::Unavailable("not used".to_string()))
        }
    }

    #[derive(Debug, Clone)]
    struct InMemoryGameRepository {
        games: Vec<Game>,
    }

    impl GameRepository for InMemoryGameRepository {
        fn insert(&self, _new_game: NewGame) -> Result<Game, RepositoryError> {
            Err(RepositoryError::Unavailable("not used".to_string()))
        }

        fn find_all_active(&self) -> Result<Vec<Game>, RepositoryError> {
            Ok(Vec::new())
        }

        fn find_by_uuid(&self, game_uuid: Uuid) -> Result<Option<Game>, RepositoryError> {
            Ok(self.games.iter().find(|game| game.uuid == game_uuid).cloned())
        }

        fn find_progress_candidates(&self, _now: chrono::NaiveDateTime) -> Result<Vec<Uuid>, RepositoryError> {
            Ok(Vec::new())
        }

        fn exists_active_game_for_user(&self, _user_uuid: Uuid) -> Result<bool, RepositoryError> {
            Ok(false)
        }

        fn update(&self, _game: &Game) -> Result<(), RepositoryError> {
            Ok(())
        }

        fn update_comment(&self, _game_uuid: Uuid, _comment: Option<&str>) -> Result<(), RepositoryError> {
            Err(RepositoryError::Unavailable("not used".to_string()))
        }

        fn add_player(&self, _game_uuid: Uuid, _user_uuid: Uuid, _requested_power: Option<Power>) -> Result<(), RepositoryError> {
            Ok(())
        }

        fn assign_game_number(&self, _game_uuid: Uuid) -> Result<i32, RepositoryError> {
            Ok(1)
        }

        fn find_paginated_by_status(
            &self,
            _filter: GameStatusFilter,
            _page: u32,
            _per_page: u32,
        ) -> Result<(Vec<GameSummary>, u64), RepositoryError> {
            Ok((Vec::new(), 0))
        }

        fn find_paginated_by_user_uuid(
            &self,
            _user_uuid: Uuid,
            _filter: Option<GameStatusFilter>,
            _page: u32,
            _per_page: u32,
        ) -> Result<(Vec<GameSummary>, u64), RepositoryError> {
            Ok((Vec::new(), 0))
        }
    }

    // ------------------------------------------------------------------------
    // fixtures
    // ------------------------------------------------------------------------

    struct Fixture {
        service: GameService<InMemoryUserRepository, InMemoryGameRepository>,
        user_repository: InMemoryUserRepository,
        message_repository: SqliteMessageRepository,
        game_uuid: Uuid,
        france_user_uuid: Uuid,
        england_user_uuid: Uuid,
    }

    fn user(username: &str, token: &str, is_admin: bool) -> UserRecord {
        UserRecord {
            id: 1,
            uuid: Uuid::now_v7(),
            discord_user_id: "123456789".to_string(),
            username: username.to_string(),
            global_name: Some(format!("{} global", username)),
            avatar_hash: None,
            avatar_url: Some(format!("https://example.com/{}.png", username)),
            access_token: token.to_string(),
            last_access_at: Utc::now(),
            is_admin,
        }
    }

    fn player(user_uuid: Uuid, power: Option<Power>) -> Player {
        Player {
            user_uuid,
            power,
            is_accepting_draw: false,
            progress_consented: false,
            is_idle: false,
            is_owner: false,
            requested_power: None,
        }
    }

    /// France（token-f）と England（token-e）が参加し、France と England だけがユニットを持つ卓を作る
    fn fixture(status: GameStatus) -> Fixture {
        let france = user("france", "token-f", false);
        let england = user("england", "token-e", false);
        let outsider = user("outsider", "token-o", false);
        let admin = user("admin", "token-admin", true);

        let ready = Phase::new_ready();
        let mut phases = vec![ready.clone()];
        match status {
            GameStatus::Preparing | GameStatus::Ready => {}
            GameStatus::InProgress => {
                let mut spring = Phase::new_spring_main(ready.year, ready.index);
                spring
                    .units
                    .push(Unit::new_army(Power::France, Province::from_code("par").expect("par")));
                spring
                    .units
                    .push(Unit::new_army(Power::England, Province::from_code("lon").expect("lon")));
                phases.push(spring);
            }
            _ => {
                let spring = Phase::new_spring_main(ready.year, ready.index);
                let debrief = Phase::new_debrief(spring.year, spring.index);
                phases.push(spring);
                phases.push(debrief);
            }
        }

        let assigned = !matches!(status, GameStatus::Preparing);
        let game = Game {
            uuid: Uuid::now_v7(),
            game_number: None,
            keyword: None,
            comment: None,
            regulation: Regulation::new(
                FaceType::Girls,
                ProgressMode::Scheduled,
                DurationType::Normal,
                chrono::NaiveDate::from_ymd_opt(2026, 1, 1).expect("date"),
                21,
            )
            .expect("regulation"),
            players: vec![
                player(france.uuid, assigned.then_some(Power::France)),
                player(england.uuid, assigned.then_some(Power::England)),
            ],
            phases,
            status,
            is_draw: false,
            is_solo: false,
            next_update_at: None,
        };
        let game_uuid = game.uuid;

        let user_repository = InMemoryUserRepository {
            users: vec![france.clone(), england.clone(), outsider, admin],
        };
        let game_repository = InMemoryGameRepository { games: vec![game] };
        let path = std::env::temp_dir().join(format!("moe3-message-handler-test-{}.messages.db", Uuid::now_v7()));

        Fixture {
            service: GameService::new(user_repository.clone(), game_repository),
            user_repository,
            message_repository: SqliteMessageRepository::new(&path.to_string_lossy()),
            game_uuid,
            france_user_uuid: france.uuid,
            england_user_uuid: england.uuid,
        }
    }

    fn body(kind: &str, recipients: Option<Vec<&str>>, context: &str, as_admin: bool) -> PostGameMessageRequestBody {
        PostGameMessageRequestBody {
            kind: kind.to_string(),
            recipients: recipients.map(|values| values.into_iter().map(|value| value.to_string()).collect()),
            context: context.to_string(),
            as_admin,
        }
    }

    fn post(
        fixture: &Fixture,
        token: Option<&str>,
        is_impersonating: bool,
        body: PostGameMessageRequestBody,
    ) -> Result<GameLogMessage, PostGameMessageHandlerError> {
        handle_post_games_messages(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            PostGameMessageRequest {
                authorization: token.map(|token| format!("Bearer {}", token)),
                is_impersonating,
                game_uuid: fixture.game_uuid,
                body,
            },
        )
    }

    fn collect(fixture: &Fixture, viewer: Option<Uuid>, cursor: Option<Uuid>, season: &str) -> StreamUpdate {
        collect_with_phase(fixture, viewer, cursor, season, "main")
    }

    fn collect_with_phase(
        fixture: &Fixture,
        viewer: Option<Uuid>,
        cursor: Option<Uuid>,
        season: &str,
        phase_kind: &str,
    ) -> StreamUpdate {
        collect_stream_update(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            fixture.game_uuid,
            StreamViewer::User(viewer),
            cursor,
            KnownPhase {
                season,
                phase_kind,
                board: None,
            },
        )
        .expect("collect should succeed")
    }

    // ------------------------------------------------------------------------
    // handle_post_games_messages
    // ------------------------------------------------------------------------

    // ------------------------------------------------------------------------
    // read state
    // ------------------------------------------------------------------------

    fn read_state_request(fixture: &Fixture, token: Option<&str>, is_impersonating: bool) -> ReadStateRequest {
        ReadStateRequest {
            authorization: token.map(|token| format!("Bearer {}", token)),
            is_impersonating,
            game_uuid: fixture.game_uuid,
        }
    }

    fn get_read_state(fixture: &Fixture, token: &str) -> ReadStateResponse {
        handle_get_read_state(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            read_state_request(fixture, Some(token), false),
        )
        .expect("get read state should succeed")
    }

    fn put_read_state(
        fixture: &Fixture,
        token: Option<&str>,
        is_impersonating: bool,
        target: ReadStateTarget,
    ) -> Result<ReadStateResponse, ReadStateHandlerError> {
        handle_put_read_state(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            read_state_request(fixture, token, is_impersonating),
            target,
        )
    }

    fn since(message_uuid: Option<Uuid>) -> ReadStateTarget {
        ReadStateTarget::Since(message_uuid.map(|uuid| uuid.to_string()))
    }

    fn channel(channel_id: &str, message_uuid: Uuid) -> ReadStateTarget {
        ReadStateTarget::Channel(channel_id.to_string(), Some(message_uuid.to_string()))
    }

    #[test]
    fn get_read_state_returns_empty_when_not_recorded() {
        let fixture = fixture(GameStatus::InProgress);
        let response = get_read_state(&fixture, "token-f");
        assert_eq!(response.since, None);
        assert!(response.channels.is_empty());
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            serde_json::json!({ "since": null, "channels": {} })
        );
    }

    #[test]
    fn read_state_requires_authentication() {
        let fixture = fixture(GameStatus::InProgress);
        let get = handle_get_read_state(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            read_state_request(&fixture, None, false),
        );
        assert!(matches!(get, Err(ReadStateHandlerError::Unauthorized)));
        let put = put_read_state(&fixture, Some("unknown-token"), false, since(None));
        assert!(matches!(put, Err(ReadStateHandlerError::Unauthorized)));
    }

    #[test]
    fn read_state_returns_not_found_for_missing_game() {
        let fixture = fixture(GameStatus::InProgress);
        let mut request = read_state_request(&fixture, Some("token-f"), false);
        request.game_uuid = Uuid::now_v7();
        let result = handle_put_read_state(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            request,
            since(None),
        );
        assert!(matches!(result, Err(ReadStateHandlerError::NotFound)));
    }

    #[test]
    fn put_read_state_since_is_recorded_only_once() {
        let fixture = fixture(GameStatus::InProgress);
        let first = Uuid::now_v7();
        let response = put_read_state(&fixture, Some("token-f"), false, since(Some(first))).unwrap();
        assert_eq!(response.since, Some(first.to_string()));

        let response = put_read_state(&fixture, Some("token-f"), false, since(Some(Uuid::now_v7()))).unwrap();
        assert_eq!(response.since, Some(first.to_string()));
        assert_eq!(get_read_state(&fixture, "token-f").since, Some(first.to_string()));
    }

    #[test]
    fn put_read_state_since_accepts_null_as_empty_string() {
        let fixture = fixture(GameStatus::InProgress);
        let response = put_read_state(&fixture, Some("token-f"), false, since(None)).unwrap();
        assert_eq!(response.since, Some(String::new()));
    }

    #[test]
    fn put_read_state_channel_moves_only_forward() {
        let fixture = fixture(GameStatus::InProgress);
        let older = Uuid::now_v7();
        let newer = Uuid::now_v7();

        // since がなくてもチャンネルだけ記録できる
        let response = put_read_state(&fixture, Some("token-f"), false, channel("open", newer)).unwrap();
        assert_eq!(response.since, None);
        assert_eq!(response.channels.get("open"), Some(&newer.to_string()));

        let response = put_read_state(&fixture, Some("token-f"), false, channel("open", older)).unwrap();
        assert_eq!(response.channels.get("open"), Some(&newer.to_string()));

        let newest = Uuid::now_v7();
        let response = put_read_state(&fixture, Some("token-f"), false, channel("open", newest)).unwrap();
        assert_eq!(response.channels.get("open"), Some(&newest.to_string()));
    }

    #[test]
    fn read_state_of_other_user_is_neither_visible_nor_changed() {
        let fixture = fixture(GameStatus::InProgress);
        let england_read = Uuid::now_v7();
        put_read_state(&fixture, Some("token-e"), false, channel("open", england_read)).unwrap();
        put_read_state(&fixture, Some("token-f"), false, since(Some(Uuid::now_v7()))).unwrap();
        put_read_state(&fixture, Some("token-f"), false, channel("open", Uuid::now_v7())).unwrap();

        let england = get_read_state(&fixture, "token-e");
        assert_eq!(england.since, None);
        assert_eq!(england.channels.get("open"), Some(&england_read.to_string()));
    }

    #[test]
    fn put_read_state_while_impersonating_does_not_change_record() {
        let fixture = fixture(GameStatus::InProgress);
        let recorded = Uuid::now_v7();
        put_read_state(&fixture, Some("token-f"), false, channel("open", recorded)).unwrap();

        // 成り代わり中は、成り代わり先（フランス）のトークンで届く
        let response = put_read_state(&fixture, Some("token-f"), true, channel("open", Uuid::now_v7())).unwrap();
        assert_eq!(response.channels.get("open"), Some(&recorded.to_string()));
        let response = put_read_state(&fixture, Some("token-f"), true, since(Some(Uuid::now_v7()))).unwrap();
        assert_eq!(response.since, None);

        let france = get_read_state(&fixture, "token-f");
        assert_eq!(france.since, None);
        assert_eq!(france.channels.get("open"), Some(&recorded.to_string()));
    }

    #[test]
    fn read_state_is_available_for_non_player() {
        let fixture = fixture(GameStatus::InProgress);
        let message_uuid = Uuid::now_v7();
        put_read_state(&fixture, Some("token-admin"), false, channel("efg", message_uuid)).unwrap();
        assert_eq!(
            get_read_state(&fixture, "token-admin").channels.get("efg"),
            Some(&message_uuid.to_string())
        );
    }

    #[test]
    fn put_read_state_rejects_invalid_request() {
        let fixture = fixture(GameStatus::InProgress);
        for channel_id in ["", "x", "E", "aefgirtx", "opened", "e f"] {
            let result = put_read_state(&fixture, Some("token-f"), false, channel(channel_id, Uuid::now_v7()));
            assert!(
                matches!(result, Err(ReadStateHandlerError::InvalidRequest(_))),
                "channel_id {:?} should be rejected",
                channel_id
            );
        }
        for channel_id in ["open", "f", "efg", "aefgirt"] {
            assert!(put_read_state(&fixture, Some("token-f"), false, channel(channel_id, Uuid::now_v7())).is_ok());
        }

        let invalid_uuid = ReadStateTarget::Channel("open".to_string(), Some("not-a-uuid".to_string()));
        assert!(matches!(
            put_read_state(&fixture, Some("token-f"), false, invalid_uuid),
            Err(ReadStateHandlerError::InvalidRequest(_))
        ));
        let missing_uuid = ReadStateTarget::Channel("open".to_string(), None);
        assert!(matches!(
            put_read_state(&fixture, Some("token-f"), false, missing_uuid),
            Err(ReadStateHandlerError::InvalidRequest(_))
        ));
        let invalid_since = ReadStateTarget::Since(Some("not-a-uuid".to_string()));
        assert!(matches!(
            put_read_state(&fixture, Some("token-f"), false, invalid_since),
            Err(ReadStateHandlerError::InvalidRequest(_))
        ));
    }

    #[test]
    fn read_state_notification_is_sent_only_to_owner_stream() {
        let fixture = fixture(GameStatus::InProgress);
        let mut receiver = fixture.message_repository.subscribe_read_state();
        put_read_state(&fixture, Some("token-f"), false, channel("open", Uuid::now_v7())).unwrap();

        let key = receiver.try_recv().expect("read state notification");
        assert!(is_own_read_state(key, fixture.game_uuid, Some(fixture.france_user_uuid)));
        assert!(!is_own_read_state(key, fixture.game_uuid, Some(fixture.england_user_uuid)));
        assert!(!is_own_read_state(key, fixture.game_uuid, None));
        assert!(!is_own_read_state(key, Uuid::now_v7(), Some(fixture.france_user_uuid)));

        // 成り代わり中の更新は通知しない
        put_read_state(&fixture, Some("token-f"), true, channel("open", Uuid::now_v7())).unwrap();
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn post_public_in_progress_is_recorded_as_power() {
        let fixture = fixture(GameStatus::InProgress);

        let message = post(&fixture, Some("token-f"), false, body("public", None, "こんにちは", false)).expect("should succeed");

        assert_eq!(message.sender, Some("f".to_string()));
        assert_eq!(message.sender_kind, "power");
        assert_eq!(message.sender_user, None);
        assert_eq!(message.kind, "public");
        assert_eq!(message.turn, "1901s");
        assert_eq!(message.context, Some("こんにちは".to_string()));
        assert_eq!(message.recipients, None);

        let stored = fixture
            .message_repository
            .find_by_game_and_season(fixture.game_uuid, "1901s", None)
            .expect("find should succeed");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].sender_user_uuid, Some(fixture.france_user_uuid));
    }

    #[test]
    fn post_confidential_sorts_recipients_in_power_order() {
        let fixture = fixture(GameStatus::InProgress);

        let message = post(
            &fixture,
            Some("token-f"),
            false,
            body("confidential", Some(vec!["g", "E"]), "密談", false),
        )
        .expect("should succeed");

        assert_eq!(message.kind, "confidential");
        assert_eq!(message.recipients, Some(vec!["e".to_string(), "g".to_string()]));
    }

    #[test]
    fn post_confidential_rejects_invalid_recipients() {
        let fixture = fixture(GameStatus::InProgress);
        let cases = vec![None, Some(vec![]), Some(vec!["f"]), Some(vec!["e", "e"]), Some(vec!["x"])];

        for recipients in cases {
            let error = post(
                &fixture,
                Some("token-f"),
                false,
                body("confidential", recipients.clone(), "密談", false),
            )
            .expect_err("should fail");
            assert_eq!(error.code(), "invalid_recipients", "recipients: {:?}", recipients);
            assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn post_public_rejects_recipients() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(
            &fixture,
            Some("token-f"),
            false,
            body("public", Some(vec!["e"]), "本文", false),
        )
        .expect_err("should fail");

        assert_eq!(error.code(), "invalid_recipients");
    }

    #[test]
    fn post_rejects_invalid_kind_and_context() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(&fixture, Some("token-f"), false, body("ghost", None, "本文", false)).expect_err("should fail");
        assert_eq!(error.code(), "invalid_kind");

        let error = post(&fixture, Some("token-f"), false, body("public", None, "  \n ", false)).expect_err("should fail");
        assert_eq!(error.code(), "empty_context");

        let long = "あ".repeat(MAX_CONTEXT_CHARS + 1);
        let error = post(&fixture, Some("token-f"), false, body("public", None, &long, false)).expect_err("should fail");
        assert_eq!(error.code(), "context_too_long");

        let just = "あ".repeat(MAX_CONTEXT_CHARS);
        post(&fixture, Some("token-f"), false, body("public", None, &just, false)).expect("max length should be accepted");
    }

    #[test]
    fn post_requires_authentication() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(&fixture, None, false, body("public", None, "本文", false)).expect_err("should fail");
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);

        let error = post(&fixture, Some("unknown"), false, body("public", None, "本文", false)).expect_err("should fail");
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn post_returns_not_found_for_missing_game() {
        let mut fixture = fixture(GameStatus::InProgress);
        fixture.game_uuid = Uuid::now_v7();

        let error = post(&fixture, Some("token-f"), false, body("public", None, "本文", false)).expect_err("should fail");

        assert_eq!(error.code(), "not_found");
        assert_eq!(error.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn post_rejects_non_player() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(&fixture, Some("token-o"), false, body("public", None, "本文", false)).expect_err("should fail");

        assert_eq!(error.code(), "not_a_player");
        assert_eq!(error.status(), StatusCode::FORBIDDEN);
    }

    /// Germany 担当（ユニットなし＝滅亡）のプレイヤーを追加したフィクスチャを返す
    fn fixture_with_eliminated_germany() -> Fixture {
        let fixture = fixture(GameStatus::InProgress);
        let germany = user("germany", "token-g", false);
        let mut game = fixture.service.get_game(fixture.game_uuid).expect("game");
        game.players.push(player(germany.uuid, Some(Power::Germany)));
        let mut users = fixture.user_repository.users.clone();
        users.push(germany);
        let user_repository = InMemoryUserRepository { users };
        Fixture {
            service: GameService::new(user_repository.clone(), InMemoryGameRepository { games: vec![game] }),
            user_repository,
            ..fixture
        }
    }

    #[test]
    fn post_public_by_eliminated_power_is_recorded_as_ghost() {
        let fixture = fixture_with_eliminated_germany();

        let message = post(&fixture, Some("token-g"), false, body("public", None, "本文", false)).expect("should succeed");

        assert_eq!(message.kind, "ghost");
        assert_eq!(message.sender, Some("g".to_string()));
        assert_eq!(message.sender_kind, "power");
        assert_eq!(message.context, Some("本文".to_string()));

        let stored = fixture
            .message_repository
            .find_by_game_and_season(fixture.game_uuid, "1901s", None)
            .expect("find should succeed");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].kind, "ghost");
    }

    #[test]
    fn post_personal_by_eliminated_power_is_allowed() {
        let fixture = fixture_with_eliminated_germany();

        let message = post(&fixture, Some("token-g"), false, body("personal", None, "独り言", false)).expect("should succeed");

        assert_eq!(message.kind, "personal");
        assert_eq!(message.sender, Some("g".to_string()));
    }

    #[test]
    fn post_confidential_by_eliminated_power_is_rejected() {
        let fixture = fixture_with_eliminated_germany();

        let error = post(
            &fixture,
            Some("token-g"),
            false,
            body("confidential", Some(vec!["f"]), "密談", false),
        )
        .expect_err("should fail");

        assert_eq!(error.code(), "power_eliminated");
        assert_eq!(error.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn stream_update_includes_ghost_for_everyone() {
        let fixture = fixture_with_eliminated_germany();
        let cursor = fixture
            .message_repository
            .find_latest_message_uuid(fixture.game_uuid)
            .expect("latest should succeed");
        post(&fixture, Some("token-g"), false, body("public", None, "亡国", false)).expect("ghost");

        // 滅亡していない参加者・第三者のどちらにも全文で配信する
        for viewer in [Some(fixture.france_user_uuid), None] {
            let update = collect(&fixture, viewer, cursor, "1901s");
            let kinds: Vec<_> = update.messages.iter().map(|m| m.kind.as_str()).collect();
            assert_eq!(kinds, vec!["ghost"], "viewer: {:?}", viewer);
            assert_eq!(update.messages[0].context, Some("亡国".to_string()));
        }
    }

    #[test]
    fn post_rejects_closed_and_aborted_games() {
        for status in [GameStatus::Closed, GameStatus::Aborted] {
            let fixture = fixture(status);

            let error = post(&fixture, Some("token-f"), false, body("public", None, "本文", false)).expect_err("should fail");
            assert_eq!(error.code(), "game_not_accepting_messages");

            let error = post(&fixture, Some("token-admin"), false, body("public", None, "本文", true)).expect_err("should fail");
            assert_eq!(error.code(), "game_not_accepting_messages");
        }
    }

    #[test]
    fn post_before_start_is_recorded_as_user_and_public_only() {
        for status in [GameStatus::Preparing, GameStatus::Ready] {
            let fixture = fixture(status);

            let message =
                post(&fixture, Some("token-f"), false, body("public", None, "よろしく", false)).expect("should succeed");
            assert_eq!(message.turn, "ready");
            assert_eq!(message.sender, None);
            assert_eq!(message.sender_kind, "user");
            assert_eq!(
                message.sender_user,
                Some(crate::api::GameLogSenderUser {
                    username: "france".to_string(),
                    global_name: Some("france global".to_string()),
                    avatar_url: Some("https://example.com/france.png".to_string()),
                })
            );

            let error = post(&fixture, Some("token-f"), false, body("personal", None, "独り言", false)).expect_err("should fail");
            assert_eq!(error.code(), "invalid_kind");

            let error = post(&fixture, Some("token-o"), false, body("public", None, "本文", false)).expect_err("should fail");
            assert_eq!(error.code(), "not_a_player");
        }
    }

    #[test]
    fn post_during_debrief_is_recorded_as_user_and_public_only() {
        for status in [GameStatus::Solo, GameStatus::Draw] {
            let fixture = fixture(status);

            let message = post(
                &fixture,
                Some("token-e"),
                false,
                body("public", None, "お疲れさまでした", false),
            )
            .expect("should succeed");
            assert_eq!(message.turn, "debrief");
            assert_eq!(message.sender_kind, "user");
            assert_eq!(message.sender_user.map(|user| user.username), Some("england".to_string()));

            let error = post(
                &fixture,
                Some("token-e"),
                false,
                body("confidential", Some(vec!["f"]), "密談", false),
            )
            .expect_err("should fail");
            assert_eq!(error.code(), "invalid_kind");

            let error = post(&fixture, Some("token-o"), false, body("public", None, "本文", false)).expect_err("should fail");
            assert_eq!(error.code(), "not_a_player");
        }
    }

    #[test]
    fn post_as_admin_is_recorded_as_admin_public() {
        let fixture = fixture(GameStatus::InProgress);

        let message =
            post(&fixture, Some("token-admin"), false, body("public", None, "管理人です", true)).expect("should succeed");

        assert_eq!(message.sender, None);
        assert_eq!(message.sender_kind, "admin");
        assert_eq!(message.sender_user, None);
        assert_eq!(message.kind, "public");
    }

    #[test]
    fn post_as_admin_by_non_player_is_allowed_before_start_and_during_debrief() {
        for status in [GameStatus::Preparing, GameStatus::Ready, GameStatus::Solo, GameStatus::Draw] {
            let fixture = fixture(status);

            let message =
                post(&fixture, Some("token-admin"), false, body("public", None, "管理人です", true)).expect("should succeed");
            assert_eq!(message.sender_kind, "admin");
            assert_eq!(message.kind, "public");

            let error =
                post(&fixture, Some("token-admin"), false, body("personal", None, "本文", true)).expect_err("should fail");
            assert_eq!(error.code(), "invalid_kind");
        }
    }

    #[test]
    fn post_as_admin_rejects_invalid_conditions() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(&fixture, Some("token-f"), false, body("public", None, "本文", true)).expect_err("should fail");
        assert_eq!(error.code(), "admin_post_not_allowed");
        assert_eq!(error.status(), StatusCode::FORBIDDEN);

        let error = post(&fixture, Some("token-admin"), true, body("public", None, "本文", true)).expect_err("should fail");
        assert_eq!(error.code(), "admin_post_not_allowed");

        let error = post(&fixture, Some("token-admin"), false, body("personal", None, "本文", true)).expect_err("should fail");
        assert_eq!(error.code(), "invalid_kind");
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn post_without_as_admin_by_non_player_admin_is_rejected() {
        let fixture = fixture(GameStatus::InProgress);

        let error = post(&fixture, Some("token-admin"), false, body("public", None, "本文", false)).expect_err("should fail");

        assert_eq!(error.code(), "not_a_player");
    }

    #[test]
    fn post_notifies_subscribers() {
        let fixture = fixture(GameStatus::InProgress);
        let mut receiver = fixture.message_repository.subscribe();

        post(&fixture, Some("token-f"), false, body("public", None, "本文", false)).expect("should succeed");

        assert_eq!(receiver.try_recv().expect("should be notified"), fixture.game_uuid);
    }

    /// 進行中の卓（1901 年春メインフェイズ）に、指定したフェイズを最新フェイズとして積んだフィクスチャを返す
    fn fixture_with_latest_phase(build: impl FnOnce(&Phase) -> Vec<Phase>) -> Fixture {
        let fixture = fixture(GameStatus::InProgress);
        let mut game = fixture.service.get_game(fixture.game_uuid).expect("game");
        let main = game.phases.last().cloned().expect("main phase");
        for mut phase in build(&main) {
            // 担当国が滅亡扱いにならないよう、ユニットを引き継ぐ
            phase.units = main.units.clone();
            game.phases.push(phase);
        }
        Fixture {
            service: GameService::new(fixture.user_repository.clone(), InMemoryGameRepository { games: vec![game] }),
            ..fixture
        }
    }

    type PhaseBuilder = fn(&Phase) -> Vec<Phase>;

    fn spring_retreat(main: &Phase) -> Vec<Phase> {
        vec![Phase::new_spring_retreat(main.year, main.index)]
    }

    fn fall_main(main: &Phase) -> Vec<Phase> {
        vec![Phase::new_fall_main(main.year, main.index)]
    }

    fn fall_retreat(main: &Phase) -> Vec<Phase> {
        let fall = Phase::new_fall_main(main.year, main.index);
        let retreat = Phase::new_fall_retreat(fall.year, fall.index);
        vec![fall, retreat]
    }

    fn adjustment(main: &Phase) -> Vec<Phase> {
        let fall = Phase::new_fall_main(main.year, main.index);
        let adjustment = Phase::new_adjustment(fall.year, fall.index);
        vec![fall, adjustment]
    }

    #[test]
    fn post_rejects_all_messages_during_retreat_and_adjustment() {
        let builders: [(&str, PhaseBuilder); 3] = [
            ("spring_retreat", spring_retreat),
            ("fall_retreat", fall_retreat),
            ("adjustment", adjustment),
        ];
        for (label, build) in builders {
            let fixture = fixture_with_latest_phase(build);
            let cases = [
                ("token-f", body("public", None, "公開", false)),
                ("token-f", body("personal", None, "独り言", false)),
                ("token-f", body("confidential", Some(vec!["e"]), "密談", false)),
                ("token-admin", body("public", None, "管理人です", true)),
            ];
            for (token, request_body) in cases {
                let kind = request_body.kind.clone();
                let as_admin = request_body.as_admin;
                let error = post(&fixture, Some(token), false, request_body).expect_err("should fail");
                assert_eq!(
                    error.code(),
                    "phase_not_accepting_messages",
                    "phase: {}, kind: {}, as_admin: {}",
                    label,
                    kind,
                    as_admin
                );
                assert_eq!(error.status(), StatusCode::FORBIDDEN);
            }

            let stored = fixture
                .message_repository
                .find_latest_message_uuid(fixture.game_uuid)
                .expect("latest should succeed");
            assert_eq!(stored, None, "phase: {}", label);
        }
    }

    #[test]
    fn post_is_accepted_during_main_phases() {
        for build in [(|_: &Phase| Vec::new()) as PhaseBuilder, fall_main] {
            let fixture = fixture_with_latest_phase(build);

            post(&fixture, Some("token-f"), false, body("public", None, "公開", false)).expect("public");
            post(&fixture, Some("token-f"), false, body("personal", None, "独り言", false)).expect("personal");
            post(
                &fixture,
                Some("token-f"),
                false,
                body("confidential", Some(vec!["e"]), "密談", false),
            )
            .expect("confidential");
            post(&fixture, Some("token-admin"), false, body("public", None, "管理人です", true)).expect("admin");
        }
    }

    #[test]
    fn post_is_accepted_before_start_and_during_debrief() {
        for status in [GameStatus::Ready, GameStatus::Solo, GameStatus::Draw] {
            let fixture = fixture(status);

            post(&fixture, Some("token-f"), false, body("public", None, "本文", false)).expect("player");
            post(&fixture, Some("token-admin"), false, body("public", None, "管理人です", true)).expect("admin");
        }
    }

    // ------------------------------------------------------------------------
    // collect_stream_update
    // ------------------------------------------------------------------------

    #[test]
    fn stream_update_applies_access_control_per_viewer() {
        let fixture = fixture(GameStatus::InProgress);
        let cursor = fixture
            .message_repository
            .find_latest_message_uuid(fixture.game_uuid)
            .expect("latest should succeed");
        post(&fixture, Some("token-f"), false, body("public", None, "公開", false)).expect("public");
        post(&fixture, Some("token-f"), false, body("personal", None, "独り言", false)).expect("personal");
        let last = post(
            &fixture,
            Some("token-f"),
            false,
            body("confidential", Some(vec!["e"]), "密談", false),
        )
        .expect("confidential");

        // 送信者本人は全文
        let update = collect(&fixture, Some(fixture.france_user_uuid), cursor, "1901s");
        let kinds: Vec<_> = update.messages.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, vec!["public", "personal", "confidential"]);
        assert_eq!(update.cursor, Some(last.message_uuid));
        assert_eq!(update.new_season, None);
        assert_eq!(update.new_phase_kind, None);

        // 宛先は独り言が見えず、密談は全文
        let update = collect(&fixture, Some(fixture.england_user_uuid), cursor, "1901s");
        let kinds: Vec<_> = update.messages.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, vec!["public", "confidential"]);

        // 第三者は密談が masked
        let update = collect(&fixture, None, cursor, "1901s");
        let kinds: Vec<_> = update.messages.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, vec!["public", "masked"]);
        assert_eq!(update.cursor, Some(last.message_uuid));
    }

    /// フランスが公開発言・独り言・イギリスへの密談を投稿し、投稿前のカーソルを返す
    fn post_mixed_messages(fixture: &Fixture) -> Option<Uuid> {
        let cursor = fixture
            .message_repository
            .find_latest_message_uuid(fixture.game_uuid)
            .expect("latest should succeed");
        post(fixture, Some("token-f"), false, body("public", None, "公開", false)).expect("public");
        post(fixture, Some("token-f"), false, body("personal", None, "独り言", false)).expect("personal");
        post(
            fixture,
            Some("token-f"),
            false,
            body("confidential", Some(vec!["e"]), "密談", false),
        )
        .expect("confidential");
        cursor
    }

    /// メッセージの種別と本文の組を返す
    fn kinds_and_contexts(messages: &[GameLogMessage]) -> Vec<(&str, Option<&str>)> {
        messages.iter().map(|m| (m.kind.as_str(), m.context.as_deref())).collect()
    }

    /// 管理者の全件閲覧で見えるはずの内容
    const ALL_MESSAGES: [(&str, Option<&str>); 3] = [
        ("public", Some("公開")),
        ("personal", Some("独り言")),
        ("confidential", Some("密談")),
    ];

    /// 担当国を持たない第三者として絞り込まれた内容
    const FILTERED_MESSAGES: [(&str, Option<&str>); 2] = [("public", Some("公開")), ("masked", None)];

    /// 指定のトークン・ヘッダで、管理者の全件閲覧かどうかを判定する（接続時・取得時の判定と同じ手順）
    fn resolve_log_viewer(fixture: &Fixture, token: &str, headers: &[(&'static str, &'static str)]) -> LogViewer {
        let mut header_map = HeaderMap::new();
        for (name, value) in headers {
            header_map.insert(*name, axum::http::HeaderValue::from_static(value));
        }
        let game = fixture.service.get_game(fixture.game_uuid).expect("game");
        let viewer_user = fixture.service.find_viewer_user(token).expect("find viewer");
        log_viewer_of(&game, viewer_user.as_ref(), is_admin_view_all_requested(&header_map))
    }

    #[test]
    fn stream_update_admin_view_all_returns_every_message_in_full() {
        let fixture = fixture(GameStatus::InProgress);
        let cursor = post_mixed_messages(&fixture);

        let update = collect_stream_update(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            fixture.game_uuid,
            StreamViewer::AdminAll,
            cursor,
            KnownPhase {
                season: "1901s",
                phase_kind: "main",
                board: None,
            },
        )
        .expect("collect should succeed");

        assert_eq!(kinds_and_contexts(&update.messages), ALL_MESSAGES.to_vec());
    }

    #[test]
    fn admin_view_all_is_enabled_only_for_admin_with_header() {
        let fixture = fixture(GameStatus::InProgress);

        // 管理者 + X-Admin-View: all（値の大文字小文字・前後の空白は問わない）
        assert_eq!(
            resolve_log_viewer(&fixture, "token-admin", &[("x-admin-view", "all")]),
            LogViewer::AdminAll
        );
        assert_eq!(
            resolve_log_viewer(&fixture, "token-admin", &[("x-admin-view", " ALL ")]),
            LogViewer::AdminAll
        );

        // 管理者でもヘッダが無い・値が違う場合は絞り込む
        assert_eq!(resolve_log_viewer(&fixture, "token-admin", &[]), LogViewer::Power(None));
        assert_eq!(
            resolve_log_viewer(&fixture, "token-admin", &[("x-admin-view", "none")]),
            LogViewer::Power(None)
        );

        // 管理者でないユーザーのヘッダは無視する
        assert_eq!(
            resolve_log_viewer(&fixture, "token-o", &[("x-admin-view", "all")]),
            LogViewer::Power(None)
        );
        assert_eq!(
            resolve_log_viewer(&fixture, "token-f", &[("x-admin-view", "all")]),
            LogViewer::Power(Some(Power::France))
        );

        // 成り代わりと同時の場合は成り代わりを優先する
        // （ルーターで Authorization は成り代わり先のトークンに差し替え済み）
        assert_eq!(
            resolve_log_viewer(
                &fixture,
                "token-e",
                &[("x-admin-view", "all"), ("x-impersonate-user-name", "england")]
            ),
            LogViewer::Power(Some(Power::England))
        );
    }

    #[tokio::test]
    async fn stream_admin_view_all_sends_every_message_in_full() {
        let fixture = fixture(GameStatus::InProgress);
        let cursor = fixture
            .message_repository
            .find_latest_message_uuid(fixture.game_uuid)
            .expect("latest should succeed");
        let mut state = stream_state(&fixture, None, cursor, false);
        state.admin_view_all = true;

        // 接続中に届いた他国間の密談・他国の独り言も全文で送る
        let personal = post(&fixture, Some("token-f"), false, body("personal", None, "独り言", false)).expect("personal");
        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains(&personal.message_uuid.to_string()), "event: {}", event);
        assert!(event.contains(r#"\"kind\":\"personal\""#), "event: {}", event);

        let confidential = post(
            &fixture,
            Some("token-f"),
            false,
            body("confidential", Some(vec!["e"]), "密談", false),
        )
        .expect("confidential");
        let (event, _) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains(&confidential.message_uuid.to_string()), "event: {}", event);
        assert!(event.contains(r#"\"kind\":\"confidential\""#), "event: {}", event);
    }

    // ------------------------------------------------------------------------
    // handle_get_games_logs（管理者の全件閲覧）
    // ------------------------------------------------------------------------

    fn logs(fixture: &Fixture, token: &str, admin_view_requested: bool) -> Vec<GameLogMessage> {
        super::super::game_handler::handle_get_games_logs(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            fixture.game_uuid,
            "1901s",
            None,
            Some(&format!("Bearer {}", token)),
            admin_view_requested,
        )
        .expect("get logs should succeed")
        .messages
    }

    #[test]
    fn logs_admin_view_all_returns_every_message_in_full() {
        let fixture = fixture(GameStatus::InProgress);
        post_mixed_messages(&fixture);

        assert_eq!(
            kinds_and_contexts(&logs(&fixture, "token-admin", true)),
            ALL_MESSAGES.to_vec()
        );
    }

    #[test]
    fn logs_admin_without_header_is_filtered() {
        let fixture = fixture(GameStatus::InProgress);
        post_mixed_messages(&fixture);

        assert_eq!(
            kinds_and_contexts(&logs(&fixture, "token-admin", false)),
            FILTERED_MESSAGES.to_vec()
        );
    }

    #[test]
    fn logs_non_admin_with_header_is_filtered() {
        let fixture = fixture(GameStatus::InProgress);
        post_mixed_messages(&fixture);

        assert_eq!(
            kinds_and_contexts(&logs(&fixture, "token-o", true)),
            FILTERED_MESSAGES.to_vec()
        );
        // 参加者は担当国の視点のまま（他国の独り言は見えず、自国宛ての密談は全文）
        assert_eq!(
            kinds_and_contexts(&logs(&fixture, "token-e", true)),
            vec![("public", Some("公開")), ("confidential", Some("密談"))]
        );
    }

    #[test]
    fn logs_admin_view_with_impersonation_is_filtered_as_target() {
        let fixture = fixture(GameStatus::InProgress);
        post_mixed_messages(&fixture);

        // 成り代わり時は Authorization が成り代わり先（イギリス）に差し替わり、全件閲覧は要求されない扱いになる
        let mut headers = HeaderMap::new();
        headers.insert("x-admin-view", axum::http::HeaderValue::from_static("all"));
        headers.insert("x-impersonate-user-name", axum::http::HeaderValue::from_static("england"));
        let admin_view_requested = is_admin_view_all_requested(&headers);
        assert!(!admin_view_requested);

        assert_eq!(
            kinds_and_contexts(&logs(&fixture, "token-e", admin_view_requested)),
            vec![("public", Some("公開")), ("confidential", Some("密談"))]
        );
    }

    #[test]
    fn stream_update_includes_system_notice() {
        let fixture = fixture(GameStatus::InProgress);
        let cursor = fixture
            .message_repository
            .find_latest_message_uuid(fixture.game_uuid)
            .expect("latest should succeed");
        let province = crate::domain::Province::from_code("mun").expect("mun");
        fixture
            .message_repository
            .append_territory_set_message(fixture.game_uuid, "1901s", province, Power::Germany)
            .expect("territory set");
        post(&fixture, Some("token-f"), false, body("public", None, "公開", false)).expect("public");

        let update = collect(&fixture, None, cursor, "1901s");

        assert_eq!(update.messages.len(), 2);
        let json = serde_json::to_value(&update.messages).expect("serialize");
        assert_eq!(
            json[0]["notice"],
            serde_json::json!({ "type": "territory_set", "params": { "province": "mun", "power": "g" } })
        );
        assert!(json[1]["notice"].is_null());
    }

    #[test]
    fn stream_update_reports_season_change() {
        let fixture = fixture(GameStatus::InProgress);

        let update = collect_with_phase(&fixture, None, None, "ready", "ready");

        assert_eq!(update.new_season, Some("1901s".to_string()));
        assert_eq!(update.new_phase_kind, Some("main"));
        assert!(update.messages.is_empty());
        assert_eq!(update.cursor, None);
    }

    #[test]
    fn stream_update_after_cursor_returns_only_newer_messages() {
        let fixture = fixture(GameStatus::InProgress);
        let first = post(&fixture, Some("token-f"), false, body("public", None, "1", false)).expect("first");
        let second = post(&fixture, Some("token-e"), false, body("public", None, "2", false)).expect("second");

        let update = collect(&fixture, None, Some(first.message_uuid), "1901s");

        assert_eq!(update.messages.len(), 1);
        assert_eq!(update.messages[0].message_uuid, second.message_uuid);

        let update = collect(&fixture, None, Some(second.message_uuid), "1901s");
        assert!(update.messages.is_empty());
        assert_eq!(update.cursor, Some(second.message_uuid));
    }

    fn stream_state(
        fixture: &Fixture,
        viewer: Option<Uuid>,
        cursor: Option<Uuid>,
        needs_fetch: bool,
    ) -> StreamState<InMemoryUserRepository, InMemoryGameRepository> {
        StreamState {
            game_service: Arc::new(GameService::new(
                fixture.user_repository.clone(),
                InMemoryGameRepository {
                    games: vec![fixture.service.get_game(fixture.game_uuid).expect("game")],
                },
            )),
            user_repository: Arc::new(fixture.user_repository.clone()),
            message_repository: Arc::new(fixture.message_repository.clone()),
            receiver: fixture.message_repository.subscribe(),
            read_state_receiver: fixture.message_repository.subscribe_read_state(),
            game_uuid: fixture.game_uuid,
            viewer_user_uuid: viewer,
            admin_view_all: false,
            cursor,
            season: "1901s".to_string(),
            phase_kind: "main",
            board: None,
            pending: VecDeque::new(),
            needs_fetch,
        }
    }

    #[tokio::test]
    async fn stream_yields_message_event_after_notification() {
        let fixture = fixture(GameStatus::InProgress);
        let state = stream_state(&fixture, Some(fixture.england_user_uuid), None, false);

        // 別卓の通知は無視され、対象卓の保存通知で差分が配信される
        fixture
            .message_repository
            .append_draw_message(Uuid::now_v7())
            .expect("other game message");
        let posted = post(
            &fixture,
            Some("token-f"),
            false,
            body("confidential", Some(vec!["e"]), "密談", false),
        )
        .expect("post");

        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains(&posted.message_uuid.to_string()), "event: {}", event);
        assert!(event.contains("message"), "event: {}", event);
        assert_eq!(state.cursor, Some(posted.message_uuid));
        assert!(state.pending.is_empty());
    }

    #[tokio::test]
    async fn stream_yields_read_state_event_only_for_owner() {
        let fixture = fixture(GameStatus::InProgress);
        let state = stream_state(&fixture, Some(fixture.france_user_uuid), None, false);

        // 別のユーザーの更新は無視され、本人の更新で read_state イベントが届く
        put_read_state(&fixture, Some("token-e"), false, channel("open", Uuid::now_v7())).unwrap();
        put_read_state(&fixture, Some("token-f"), false, channel("open", Uuid::now_v7())).unwrap();

        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains("read_state"), "event: {}", event);
        assert!(state.pending.is_empty());
        assert_eq!(state.cursor, None);
    }

    #[tokio::test]
    async fn stream_resends_missed_messages_on_reconnect() {
        let fixture = fixture(GameStatus::InProgress);
        let first = post(&fixture, Some("token-f"), false, body("public", None, "1", false)).expect("first");
        let second = post(&fixture, Some("token-f"), false, body("public", None, "2", false)).expect("second");
        let state = stream_state(&fixture, None, Some(first.message_uuid), true);

        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");

        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains(&second.message_uuid.to_string()), "event: {}", event);
        assert_eq!(state.cursor, Some(second.message_uuid));
    }

    #[test]
    fn stream_update_reports_phase_change_without_season_change() {
        let fixture = fixture_with_latest_phase(spring_retreat);

        let update = collect_with_phase(&fixture, None, None, "1901s", "main");

        assert_eq!(update.new_season, None);
        assert_eq!(update.new_phase_kind, Some("retreat"));

        let update = collect_with_phase(&fixture, None, None, "1901s", "retreat");
        assert_eq!(update.new_phase_kind, None);
    }

    #[test]
    fn stream_update_reports_both_season_and_phase_change() {
        let fixture = fixture_with_latest_phase(fall_main);

        let update = collect_with_phase(&fixture, None, None, "1901s", "retreat");

        assert_eq!(update.new_season, Some("1901f".to_string()));
        assert_eq!(update.new_phase_kind, Some("main"));
    }

    #[test]
    fn stream_update_reports_adjustment_phase() {
        let fixture = fixture_with_latest_phase(adjustment);

        let update = collect_with_phase(&fixture, None, None, "1901f", "main");

        assert_eq!(update.new_season, None);
        assert_eq!(update.new_phase_kind, Some("adjustment"));
    }

    #[tokio::test]
    async fn stream_yields_phase_event_when_main_phase_turns_into_retreat() {
        // 接続時はメインフェイズ（1901s / main）で、その後撤退フェイズへ進んだ状態を再現する
        let fixture = fixture_with_latest_phase(spring_retreat);
        let state = stream_state(&fixture, None, None, false);

        fixture.message_repository.notify_game_updated(fixture.game_uuid);

        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains("event: phase"), "event: {}", event);
        assert!(
            event.contains(r#"{\"season\":\"1901s\",\"phase_kind\":\"retreat\"}"#),
            "event: {}",
            event
        );
        assert_eq!(state.phase_kind, "retreat");
        assert_eq!(state.season, "1901s");
        assert!(state.pending.is_empty());
    }

    #[tokio::test]
    async fn stream_yields_season_and_phase_events_when_season_also_changes() {
        let fixture = fixture_with_latest_phase(fall_main);
        let mut state = stream_state(&fixture, None, None, false);
        state.phase_kind = "retreat";

        fixture.message_repository.notify_game_updated(fixture.game_uuid);

        let (first, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let first = format!("{:?}", first.expect("infallible"));
        assert!(first.contains("event: season"), "event: {}", first);
        assert_eq!(state.pending.len(), 1);
        let second = format!("{:?}", state.pending.front().expect("phase event"));
        assert!(second.contains("event: phase"), "event: {}", second);
        assert!(
            second.contains(r#"{\"season\":\"1901f\",\"phase_kind\":\"main\"}"#),
            "event: {}",
            second
        );
        assert_eq!(state.season, "1901f");
        assert_eq!(state.phase_kind, "main");
    }

    #[tokio::test]
    async fn stream_yields_board_event_when_power_status_changes() {
        let fixture = fixture(GameStatus::InProgress);
        let original = fixture.service.get_game(fixture.game_uuid).expect("game");
        let original_board = board_fingerprint(&original);

        // 状況が変わらなければ board イベントは送らない
        let update = collect_stream_update(
            &fixture.service,
            &fixture.user_repository,
            &fixture.message_repository,
            fixture.game_uuid,
            StreamViewer::User(None),
            None,
            KnownPhase {
                season: "1901s",
                phase_kind: "main",
                board: Some(&original_board),
            },
        )
        .expect("collect should succeed");
        assert!(!update.board_changed);

        // フランスが即時進行に合意した状態を再現する
        let mut game = original.clone();
        game.players[0].progress_consented = true;
        let fixture = Fixture {
            service: GameService::new(fixture.user_repository.clone(), InMemoryGameRepository { games: vec![game] }),
            ..fixture
        };
        let mut state = stream_state(&fixture, None, None, false);
        state.board = Some(original_board.clone());

        fixture.message_repository.notify_game_updated(fixture.game_uuid);

        let (event, state) = tokio::time::timeout(Duration::from_secs(5), next_stream_event(state))
            .await
            .expect("should not time out")
            .expect("stream should yield");
        let event = format!("{:?}", event.expect("infallible"));
        assert!(event.contains("event: board"), "event: {}", event);
        assert_ne!(state.board.as_deref(), Some(original_board.as_str()));
        assert!(state.pending.is_empty());
    }

    #[test]
    fn board_fingerprint_changes_when_player_becomes_idle() {
        let fixture = fixture(GameStatus::InProgress);
        let original = fixture.service.get_game(fixture.game_uuid).expect("game");
        let original_board = board_fingerprint(&original);

        let mut game = original.clone();
        game.players[0].is_idle = true;
        assert_ne!(board_fingerprint(&game), original_board);

        // 復帰すれば元に戻る
        game.players[0].is_idle = false;
        assert_eq!(board_fingerprint(&game), original_board);
    }

    #[test]
    fn phase_event_data_serializes_as_expected() {
        let json = serde_json::to_string(&PhaseEventData {
            season: "1901s".to_string(),
            phase_kind: "retreat",
        })
        .expect("serialize");

        assert_eq!(json, r#"{"season":"1901s","phase_kind":"retreat"}"#);
    }

    #[test]
    fn season_event_data_serializes_as_expected() {
        let json = serde_json::to_string(&SeasonEventData {
            season: "1901f".to_string(),
        })
        .expect("serialize");

        assert_eq!(json, r#"{"season":"1901f"}"#);
    }

    #[test]
    fn game_log_message_json_does_not_include_internal_fields() {
        let fixture = fixture(GameStatus::Ready);
        let message = post(&fixture, Some("token-f"), false, body("public", None, "本文", false)).expect("should succeed");

        let json = serde_json::to_value(&message).expect("serialize");

        assert!(json.get("sender_user_uuid").is_none());
        assert_eq!(json["sender_kind"], "user");
        assert_eq!(json["sender_user"]["username"], "france");
        assert!(json["sender_user"].get("discord_user_id").is_none());
    }
}
