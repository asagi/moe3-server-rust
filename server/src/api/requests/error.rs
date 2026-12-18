// ============================================================================
// definitions
// ============================================================================

///
/// ログインリクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthRequestValidationError {
    MissingDiscordAccessToken,
}

///
/// トークンリセットリクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthResetTokenRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
}

///
/// 卓作成リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CreateGameRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidFaceType,
    InvalidProgressMode,
    InvalidDurationType,
    InvalidStartDate,
    InvalidRequestedPower,
    InvalidFirstPeriodHour,
    InvalidKeyword,
    CommentTooLong,
}

///
/// 卓参加リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JoinGameRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidRequestedPower,
    InvalidKeyword,
}

///
/// 卓のコメント設定リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetCommentRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    CommentTooLong,
}

///
/// 和平終了フラグ設定リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetDrawProposalRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidSeason,
}

///
/// ユニット配置制御リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetUnitRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidSeason,
}

///
/// 占領情報編集リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetTerritoryRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidSeason,
}

///
/// 進行モード変更リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetProgressModeRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidSeason,
}

///
/// 即時進行合意設定リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetProgressConsensusRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
}

///
/// 次回更新時刻変更リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetNextUpdateAtRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidSeason,
}

///
/// 開始日・更新時刻変更リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SetStartRequestValidationError {
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidGameUuid,
    InvalidStartDate,
    InvalidFirstPeriodHour,
}

///
/// 卓一覧取得リクエストのバリデーションエラーの列挙体
///
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GetGamesRequestValidationError {
    InvalidStatus,
    InvalidUser,
    MissingAuthorization,
    InvalidAuthorizationScheme,
    MissingAccessToken,
    InvalidPage,
    InvalidPerPage,
}
