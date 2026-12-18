// ============================================================================
// imports
// ============================================================================

use std::error::Error;
use std::fs::File;
use std::io::Error as IoError;
use std::io::ErrorKind::WouldBlock;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::extract::Json;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::http::header::CONTENT_TYPE;
use axum::middleware::Next;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use axum::routing::put;
use chrono::DateTime;
use chrono::Utc;
use fs4::FileExt;
use tokio::sync::Mutex as TokioMutex;
use tower_http::cors::AllowOrigin;
use tower_http::cors::CorsLayer;

use super::ApiErrorResponse;
use super::AuthService;
use super::DiscordApiClient;
use super::DiscordIdentityProvider;
use super::GameRepository;
use super::GameService;
use super::GlobalPreHandler;
use super::SqliteGameRepository;
use super::SqliteMessageRepository;
use super::SqliteOrderSubmissionRepository;
use super::SqliteUserRepository;
use super::UserRepository;
use super::handlers::delete_admin_games_territories;
use super::handlers::delete_admin_games_units;
use super::handlers::get_game;
use super::handlers::get_games;
use super::handlers::get_games_board;
use super::handlers::get_games_logs;
use super::handlers::get_games_messages_stream;
use super::handlers::get_games_order_submissions;
use super::handlers::get_games_orders;
use super::handlers::get_games_read_state;
use super::handlers::get_games_result;
use super::handlers::get_users_me;
use super::handlers::post_auth_login;
use super::handlers::post_auth_reset_token;
use super::handlers::post_games;
use super::handlers::post_games_messages;
use super::handlers::post_games_players;
use super::handlers::put_admin_games_comment;
use super::handlers::put_admin_games_draw_proposal;
use super::handlers::put_admin_games_next_update_at;
use super::handlers::put_admin_games_progress_mode;
use super::handlers::put_admin_games_start;
use super::handlers::put_admin_games_territories;
use super::handlers::put_admin_games_units;
use super::handlers::put_games_orders;
use super::handlers::put_games_progress_consensus;
use super::handlers::put_games_read_state_channel;
use super::handlers::put_games_read_state_since;

// ============================================================================
// definitions
// ============================================================================

/// グローバルロックファイルハンドル
static INSTANCE_LOCK: Mutex<Option<Arc<File>>> = Mutex::new(None);

/// 成り代わり先ユーザー ID を指定するヘッダ名
const IMPERSONATE_USER_NAME_HEADER: HeaderName = HeaderName::from_static("x-impersonate-user-name");

/// 管理者による全件閲覧を指定するヘッダ名
const ADMIN_VIEW_HEADER: HeaderName = HeaderName::from_static("x-admin-view");

/// SSE 再接続時の最終イベント ID ヘッダ名
const LAST_EVENT_ID_HEADER: HeaderName = HeaderName::from_static("last-event-id");

///
/// リクエストした本人のアクセストークン（リクエストの拡張）
///
/// 成り代わり（`X-Impersonate-User-Name`）では Authorization ヘッダを切り替え先のトークンに差し替えるため、
/// 差し替える前の本人のトークンをグローバルプリハンドラがリクエストの拡張に入れておく。
/// Authorization ヘッダにトークンが無いリクエストには入れない。
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequesterAccessToken(pub String);

///
/// ルーター起動パラメータ構造体
///
pub(crate) struct AppState<U, G, D>
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    pub user_repository: Arc<U>,
    pub message_repository: Arc<SqliteMessageRepository>,
    pub order_submission_repository: Arc<SqliteOrderSubmissionRepository>,
    pub game_service: Arc<GameService<U, G>>,
    pub auth_service: Arc<AuthService<U, D>>,
    pub pre_handler: Arc<GlobalPreHandler<U, G>>,
    pub game_update_lock: Arc<TokioMutex<()>>,
}

/// ルーター起動パラメータ構造体の実装
impl<U, G, D> AppState<U, G, D>
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    pub(crate) fn new(
        user_repository: U,
        message_repository: SqliteMessageRepository,
        order_submission_repository: SqliteOrderSubmissionRepository,
        game_service: GameService<U, G>,
        auth_service: AuthService<U, D>,
        pre_handler: GlobalPreHandler<U, G>,
    ) -> Self {
        Self {
            user_repository: Arc::new(user_repository),
            message_repository: Arc::new(message_repository),
            order_submission_repository: Arc::new(order_submission_repository),
            game_service: Arc::new(game_service),
            auth_service: Arc::new(auth_service),
            pre_handler: Arc::new(pre_handler),
            game_update_lock: Arc::new(TokioMutex::new(())),
        }
    }
}

/// ルーター起動パラメータ構造体の実装（Clone トレイト）
impl<U, G, D> Clone for AppState<U, G, D>
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            user_repository: Arc::clone(&self.user_repository),
            message_repository: Arc::clone(&self.message_repository),
            order_submission_repository: Arc::clone(&self.order_submission_repository),
            game_service: Arc::clone(&self.game_service),
            auth_service: Arc::clone(&self.auth_service),
            pre_handler: Arc::clone(&self.pre_handler),
            game_update_lock: Arc::clone(&self.game_update_lock),
        }
    }
}

// ============================================================================
// functions
// ============================================================================

///
/// API サーバーを起動する非同期関数
///
pub async fn serve(
    addr: SocketAddr,
    main_db_path: &str,
    messages_db_path: &str,
    cors_allowed_origins: &[String],
) -> Result<(), Box<dyn Error + Send + Sync>> {
    // 複数起動防止インスタンスロック獲得
    acquire_instance_lock(main_db_path)?;

    let cors_layer = create_cors_layer(cors_allowed_origins)?;
    let user_repository = SqliteUserRepository::new(main_db_path)?;
    let message_repository = SqliteMessageRepository::new(messages_db_path);
    let game_repository = SqliteGameRepository::new(main_db_path)?;
    let order_submission_repository = SqliteOrderSubmissionRepository::new(main_db_path)?;
    let game_service = GameService::new(user_repository.clone(), game_repository.clone());
    // reqwest の blocking クライアントは非同期コンテキスト内で生成すると panic するため、ブロッキングスレッドで生成する
    let discord_api_client = tokio::task::spawn_blocking(DiscordApiClient::new).await?;
    let auth_service = AuthService::new(user_repository.clone(), discord_api_client);
    let pre_handler = GlobalPreHandler::new(user_repository.clone(), game_repository, message_repository.clone());
    let state = AppState::new(
        user_repository.clone(),
        message_repository,
        order_submission_repository,
        game_service,
        auth_service,
        pre_handler,
    );
    // プリフライトリクエストがグローバルプリハンドラを通らないよう、CORS レイヤーは最外層に配置する
    let router = create_router(state).layer(cors_layer);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}

///
/// CORS レイヤー生成関数
///
/// `allowed_origins` に `*` が含まれる場合は全オリジンを許可する。
/// 認証は Cookie ではなく Authorization ヘッダで行うため、クレデンシャルは許可しない。
///
fn create_cors_layer(allowed_origins: &[String]) -> Result<CorsLayer, Box<dyn Error + Send + Sync>> {
    let allow_origin = if allowed_origins.iter().any(|origin| origin == "*") {
        AllowOrigin::any()
    } else {
        let origins = allowed_origins
            .iter()
            .map(|origin| HeaderValue::from_str(origin).map_err(|e| format!("invalid CORS origin '{}': {}", origin, e)))
            .collect::<Result<Vec<_>, _>>()?;
        AllowOrigin::list(origins)
    };

    Ok(CorsLayer::new()
        .allow_origin(allow_origin)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([
            AUTHORIZATION,
            CONTENT_TYPE,
            IMPERSONATE_USER_NAME_HEADER,
            ADMIN_VIEW_HEADER,
            LAST_EVENT_ID_HEADER,
        ]))
}

///
/// グローバルロック獲得関数
///
fn acquire_instance_lock(main_db_path: &str) -> Result<(), Box<dyn Error + Send + Sync>> {
    let lock_path = format!("{}.lock", main_db_path);
    let file = File::create(&lock_path)?;

    match file.try_lock_exclusive() {
        Ok(()) => {
            let mut lock = INSTANCE_LOCK
                .lock()
                .map_err(|_| IoError::other(format!("instance lock mutex was poisoned while acquiring {}", lock_path)))?;
            *lock = Some(Arc::new(file));
            println!("[LOCK] Acquired exclusive lock on {}", lock_path);
            Ok(())
        }
        Err(err) if err.kind() == WouldBlock => {
            Err(format!("Another instance is already running (lock file: {})", lock_path).into())
        }
        Err(err) => Err(format!("Failed to acquire instance lock on {}: {}", lock_path, err).into()),
    }
}

///
/// グローバルプリハンドラ実行非同期関数
///
async fn run_global_pre_handler<U, G, D>(State(state): State<AppState<U, G, D>>, mut request: Request, next: Next) -> Response
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    let skip_pre_handler = request.method() == axum::http::Method::PUT
        && request.uri().path().starts_with("/games/")
        && request.uri().path().ends_with("/progress-consensus");

    let access_token = extract_bearer_access_token(request.headers().get("authorization").and_then(|value| value.to_str().ok()));

    // アイドル判定の誤検知を防ぐため、last_access_at の更新を先行して行う
    // 成り代わり時も、最終アクセス時刻はリクエストした本人（管理者）のものを更新する
    // （無政府状態からの復帰も、リクエストした本人についてだけ扱う）
    let mut accessing_user_uuid = None;
    if let Some(access_token) = access_token.clone() {
        let user_repository = Arc::clone(&state.user_repository);
        let touch_result = tokio::task::spawn_blocking(move || {
            touch_last_access_at_by_access_token(user_repository.as_ref(), &access_token, Utc::now())
        })
        .await;

        match touch_result {
            Ok(Ok(user_uuid)) => accessing_user_uuid = user_uuid,
            Ok(Err(error)) => eprintln!("failed to update last_access_at: {}", error),
            Err(error) => eprintln!("failed to execute last_access_at task: {}", error),
        }
    }

    // 成り代わりで Authorization ヘッダを差し替える前に、本人のトークンを残しておく
    if let Some(access_token) = access_token.clone() {
        request.extensions_mut().insert(RequesterAccessToken(access_token));
    }

    // 管理者による成り代わり: Authorization ヘッダを成り代わり先ユーザーのトークンに差し替える
    // トークンリセットは本人のトークンを対象とすべきなので成り代わりの対象外とする
    let impersonation_target = request.uri().path() != "/auth/token";
    if let (true, Some(access_token)) = (impersonation_target, access_token) {
        let impersonate_user_name = request
            .headers()
            .get(&IMPERSONATE_USER_NAME_HEADER)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).trim().to_string())
            .filter(|value| !value.is_empty());
        let user_repository = Arc::clone(&state.user_repository);
        let resolve_result = tokio::task::spawn_blocking(move || {
            resolve_impersonated_access_token(user_repository.as_ref(), &access_token, impersonate_user_name.as_deref())
        })
        .await;

        let error = match resolve_result {
            Ok(Ok(None)) => None,
            Ok(Ok(Some(impersonated_token))) => match HeaderValue::from_str(&format!("Bearer {}", impersonated_token)) {
                Ok(value) => {
                    request.headers_mut().insert(AUTHORIZATION, value);
                    None
                }
                Err(error) => Some((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "impersonation_failed",
                    format!("invalid access token of impersonated user: {}", error),
                )),
            },
            Ok(Err(ImpersonationError::UserNotFound)) => Some((
                StatusCode::NOT_FOUND,
                "impersonate_user_not_found",
                "user specified by X-Impersonate-User-Name was not found".to_string(),
            )),
            Ok(Err(ImpersonationError::Repository(error))) => {
                Some((StatusCode::INTERNAL_SERVER_ERROR, "impersonation_failed", error.to_string()))
            }
            Err(error) => Some((
                StatusCode::INTERNAL_SERVER_ERROR,
                "impersonation_failed",
                format!("failed to execute impersonation task: {}", error),
            )),
        };

        if let Some((status, code, message)) = error {
            return (status, Json(ApiErrorResponse { code, message })).into_response();
        }
    }

    if skip_pre_handler {
        return next.run(request).await;
    }

    // Serialize progression updates (not entire request) through lock.
    let _game_update_guard = state.game_update_lock.lock().await;

    let pre_handler = Arc::clone(&state.pre_handler);
    let pre_handler_result = tokio::task::spawn_blocking(move || pre_handler.run(accessing_user_uuid)).await;

    match pre_handler_result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiErrorResponse {
                    code: "pre_handler_failed",
                    message: error.to_string(),
                }),
            )
                .into_response();
        }
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiErrorResponse {
                    code: "pre_handler_failed",
                    message: format!("failed to execute pre-handler task: {}", error),
                }),
            )
                .into_response();
        }
    }

    drop(_game_update_guard);

    next.run(request).await
}

/// 最終アクセス時刻更新関数
fn touch_last_access_at_by_access_token<U>(
    user_repository: &U,
    access_token: &str,
    last_access_at: DateTime<Utc>,
) -> Result<Option<uuid::Uuid>, super::RepositoryError>
where
    U: UserRepository,
{
    if !user_repository.update_last_access_at_by_access_token(access_token, last_access_at)? {
        return Ok(None);
    }
    Ok(user_repository.find_by_access_token(access_token)?.map(|user| user.uuid))
}

///
/// 成り代わりエラーの列挙体
///
#[derive(Debug)]
pub(crate) enum ImpersonationError {
    UserNotFound,
    Repository(super::RepositoryError),
}

///
/// 成り代わり先アクセストークン解決関数
///
/// リクエストユーザーが管理者で、かつ成り代わり先ユーザー名が指定されている場合のみ、
/// 成り代わり先ユーザーのアクセストークンを返す。それ以外は `None` を返す（リクエストユーザー自身の権限で実行）。
///
pub(crate) fn resolve_impersonated_access_token<U>(
    user_repository: &U,
    access_token: &str,
    impersonate_user_name: Option<&str>,
) -> Result<Option<String>, ImpersonationError>
where
    U: UserRepository,
{
    let Some(impersonate_user_name) = impersonate_user_name else {
        return Ok(None);
    };

    let requester = user_repository
        .find_by_access_token(access_token)
        .map_err(ImpersonationError::Repository)?;
    if !requester.is_some_and(|user| user.is_admin) {
        return Ok(None);
    }

    let target = user_repository
        .find_by_username(impersonate_user_name)
        .map_err(ImpersonationError::Repository)?
        .ok_or(ImpersonationError::UserNotFound)?;

    Ok(Some(target.access_token))
}

/// アクセストークン取得関数
fn extract_bearer_access_token(authorization: Option<&str>) -> Option<String> {
    let (scheme, token) = authorization?.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }

    let token = token.trim();
    if token.is_empty() {
        return None;
    }

    Some(token.to_string())
}

///
/// API ルーター生成関数
///
fn create_router<U, G, D>(state: AppState<U, G, D>) -> Router
where
    U: UserRepository + Send + Sync + 'static,
    G: GameRepository + Send + Sync + 'static,
    D: DiscordIdentityProvider + Send + Sync + 'static,
{
    Router::new()
        .route("/games", get(get_games::<U, G, D>).post(post_games::<U, G, D>))
        .route("/games/{game_uuid}", get(get_game::<U, G, D>))
        .route("/games/{game_uuid}/board", get(get_games_board::<U, G, D>))
        .route(
            "/games/{game_uuid}/orders",
            get(get_games_orders::<U, G, D>).put(put_games_orders::<U, G, D>),
        )
        .route(
            "/games/{game_uuid}/order-submissions",
            get(get_games_order_submissions::<U, G, D>),
        )
        .route("/games/{game_uuid}/logs/{season}", get(get_games_logs::<U, G, D>))
        .route("/games/{game_uuid}/result/{season}", get(get_games_result::<U, G, D>))
        .route("/games/{game_uuid}/messages", post(post_games_messages::<U, G, D>))
        .route(
            "/games/{game_uuid}/messages/stream",
            get(get_games_messages_stream::<U, G, D>),
        )
        .route("/games/{game_uuid}/read-state", get(get_games_read_state::<U, G, D>))
        .route(
            "/games/{game_uuid}/read-state/since",
            put(put_games_read_state_since::<U, G, D>),
        )
        .route(
            "/games/{game_uuid}/read-state/channels/{channel_id}",
            put(put_games_read_state_channel::<U, G, D>),
        )
        .route("/games/{game_uuid}/players", post(post_games_players::<U, G, D>))
        .route(
            "/games/{game_uuid}/progress-consensus",
            put(put_games_progress_consensus::<U, G, D>),
        )
        .route("/admin/games/{game_uuid}/comment", put(put_admin_games_comment::<U, G, D>))
        .route(
            "/admin/games/{game_uuid}/draw-proposal",
            put(put_admin_games_draw_proposal::<U, G, D>),
        )
        .route(
            "/admin/games/{game_uuid}/next-update-at",
            put(put_admin_games_next_update_at::<U, G, D>),
        )
        .route("/admin/games/{game_uuid}/start", put(put_admin_games_start::<U, G, D>))
        .route(
            "/admin/games/{game_uuid}/units/{location}",
            put(put_admin_games_units::<U, G, D>).delete(delete_admin_games_units::<U, G, D>),
        )
        .route(
            "/admin/games/{game_uuid}/territories/{code}",
            put(put_admin_games_territories::<U, G, D>).delete(delete_admin_games_territories::<U, G, D>),
        )
        .route(
            "/admin/games/{game_uuid}/progress-mode",
            put(put_admin_games_progress_mode::<U, G, D>),
        )
        .route("/auth/login", post(post_auth_login::<U, G, D>))
        .route("/auth/token", post(post_auth_reset_token::<U, G, D>))
        .route("/users/me", get(get_users_me::<U, G, D>))
        .with_state(state.clone())
        .layer(from_fn_with_state(state, run_global_pre_handler::<U, G, D>))
}

// ============================================================================
// tests
// ============================================================================

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::repositories::NewUser;
    use crate::repositories::UserId;
    use crate::repositories::UserProfileUpdate;
    use crate::repositories::UserRecord;

    #[derive(Debug, Clone)]
    struct InMemoryUserRepository {
        users: std::sync::Arc<std::sync::Mutex<Vec<UserRecord>>>,
    }

    impl InMemoryUserRepository {
        fn new(users: Vec<UserRecord>) -> Self {
            Self {
                users: std::sync::Arc::new(std::sync::Mutex::new(users)),
            }
        }
    }

    impl UserRepository for InMemoryUserRepository {
        fn find_by_uuid(&self, user_uuid: uuid::Uuid) -> Result<Option<UserRecord>, super::super::RepositoryError> {
            Ok(self
                .users
                .lock()
                .expect("lock should succeed")
                .iter()
                .find(|row| row.uuid == user_uuid)
                .cloned())
        }

        fn find_by_discord_user_id(&self, discord_user_id: &str) -> Result<Option<UserRecord>, super::super::RepositoryError> {
            Ok(self
                .users
                .lock()
                .expect("lock should succeed")
                .iter()
                .find(|row| row.discord_user_id == discord_user_id)
                .cloned())
        }

        fn find_by_username(&self, username: &str) -> Result<Option<UserRecord>, super::super::RepositoryError> {
            Ok(self
                .users
                .lock()
                .expect("lock should succeed")
                .iter()
                .find(|row| row.username == username)
                .cloned())
        }

        fn find_by_access_token(&self, access_token: &str) -> Result<Option<UserRecord>, super::super::RepositoryError> {
            Ok(self
                .users
                .lock()
                .expect("lock should succeed")
                .iter()
                .find(|row| row.access_token == access_token)
                .cloned())
        }

        fn update_last_access_at_by_access_token(
            &self,
            access_token: &str,
            last_access_at: DateTime<Utc>,
        ) -> Result<bool, super::super::RepositoryError> {
            let mut users = self.users.lock().expect("lock should succeed");
            let Some(row) = users.iter_mut().find(|row| row.access_token == access_token) else {
                return Ok(false);
            };

            row.last_access_at = last_access_at;
            Ok(true)
        }

        fn update_access_token(
            &self,
            id: UserId,
            current_token: &str,
            new_token: &str,
        ) -> Result<UserRecord, super::super::RepositoryError> {
            let mut users = self.users.lock().expect("lock should succeed");
            let row = users
                .iter_mut()
                .find(|r| r.id == id && r.access_token == current_token)
                .ok_or(super::super::RepositoryError::NotFound)?;
            row.access_token = new_token.to_string();
            Ok(row.clone())
        }

        fn insert(&self, _new_user: NewUser) -> Result<UserRecord, super::super::RepositoryError> {
            Err(super::super::RepositoryError::Unavailable("not used".to_string()))
        }

        fn update_profile(&self, _id: UserId, _profile: UserProfileUpdate) -> Result<UserRecord, super::super::RepositoryError> {
            Err(super::super::RepositoryError::Unavailable("not used".to_string()))
        }
    }

    #[test]
    fn touch_last_access_at_by_access_token_updates_known_user() {
        let initial = Utc::now() - chrono::TimeDelta::minutes(10);
        let user_uuid = uuid::Uuid::now_v7();
        let repository = InMemoryUserRepository::new(vec![UserRecord {
            id: 1,
            uuid: user_uuid,
            discord_user_id: "1001".to_string(),
            username: "asagi".to_string(),
            global_name: None,
            avatar_hash: None,
            avatar_url: None,
            access_token: "token-1".to_string(),
            last_access_at: initial,
            is_admin: false,
        }]);
        let touched_at = Utc::now();

        let touched_user_uuid =
            touch_last_access_at_by_access_token(&repository, "token-1", touched_at).expect("touch should succeed");

        assert_eq!(touched_user_uuid, Some(user_uuid));

        let updated = repository
            .find_by_access_token("token-1")
            .expect("find should succeed")
            .expect("user should exist");
        assert_eq!(updated.last_access_at, touched_at);
    }

    #[test]
    fn touch_last_access_at_by_access_token_ignores_unknown_token() {
        let initial = Utc::now() - chrono::TimeDelta::minutes(10);
        let repository = InMemoryUserRepository::new(vec![UserRecord {
            id: 1,
            uuid: uuid::Uuid::now_v7(),
            discord_user_id: "1001".to_string(),
            username: "asagi".to_string(),
            global_name: None,
            avatar_hash: None,
            avatar_url: None,
            access_token: "token-1".to_string(),
            last_access_at: initial,
            is_admin: false,
        }]);

        let touched_user_uuid =
            touch_last_access_at_by_access_token(&repository, "missing-token", Utc::now()).expect("touch should succeed");

        assert_eq!(touched_user_uuid, None);

        let unchanged = repository
            .find_by_access_token("token-1")
            .expect("find should succeed")
            .expect("user should exist");
        assert_eq!(unchanged.last_access_at, initial);
    }

    fn user_record(id: UserId, access_token: &str, is_admin: bool) -> UserRecord {
        UserRecord {
            id,
            uuid: uuid::Uuid::now_v7(),
            discord_user_id: format!("{}", 1000 + id),
            username: format!("user-{}", id),
            global_name: None,
            avatar_hash: None,
            avatar_url: None,
            access_token: access_token.to_string(),
            last_access_at: Utc::now(),
            is_admin,
        }
    }

    #[test]
    fn resolve_impersonated_access_token_returns_target_token_for_admin() {
        let admin = user_record(1, "admin-token", true);
        let target = user_record(2, "target-token", false);
        let target_username = target.username.clone();
        let repository = InMemoryUserRepository::new(vec![admin, target]);

        let resolved = resolve_impersonated_access_token(&repository, "admin-token", Some(&target_username))
            .expect("resolve should succeed");

        assert_eq!(resolved, Some("target-token".to_string()));
    }

    #[test]
    fn resolve_impersonated_access_token_returns_none_without_header() {
        let repository = InMemoryUserRepository::new(vec![user_record(1, "admin-token", true)]);

        let resolved = resolve_impersonated_access_token(&repository, "admin-token", None).expect("resolve should succeed");

        assert_eq!(resolved, None);
    }

    #[test]
    fn resolve_impersonated_access_token_ignores_header_for_non_admin() {
        let requester = user_record(1, "user-token", false);
        let target = user_record(2, "target-token", false);
        let target_username = target.username.clone();
        let repository = InMemoryUserRepository::new(vec![requester, target]);

        let resolved =
            resolve_impersonated_access_token(&repository, "user-token", Some(&target_username)).expect("resolve should succeed");

        assert_eq!(resolved, None);
    }

    #[test]
    fn resolve_impersonated_access_token_ignores_header_for_unknown_token() {
        let target = user_record(2, "target-token", false);
        let target_username = target.username.clone();
        let repository = InMemoryUserRepository::new(vec![target]);

        let resolved = resolve_impersonated_access_token(&repository, "unknown-token", Some(&target_username))
            .expect("resolve should succeed");

        assert_eq!(resolved, None);
    }

    #[test]
    fn resolve_impersonated_access_token_rejects_unknown_target_for_admin() {
        let repository = InMemoryUserRepository::new(vec![user_record(1, "admin-token", true)]);
        let result = resolve_impersonated_access_token(&repository, "admin-token", Some("unknown-user"));

        assert!(matches!(result, Err(ImpersonationError::UserNotFound)));
    }

    #[test]
    fn extract_bearer_access_token_rejects_invalid_authorization() {
        assert_eq!(extract_bearer_access_token(None), None);
        assert_eq!(extract_bearer_access_token(Some("Basic abc")), None);
        assert_eq!(extract_bearer_access_token(Some("Bearer   ")), None);
        assert_eq!(
            extract_bearer_access_token(Some("bearer token-1")),
            Some("token-1".to_string())
        );
        assert_eq!(
            extract_bearer_access_token(Some("Bearer token-1")),
            Some("token-1".to_string())
        );
    }
}
