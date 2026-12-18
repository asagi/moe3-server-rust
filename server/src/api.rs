// ============================================================================
// modules
// ============================================================================

mod handlers;
mod middleware;
mod requests;
mod responses;
mod router;

// ============================================================================
// exports
// ============================================================================

pub use router::serve;

pub(crate) use middleware::GlobalPreHandler;
pub(crate) use requests::AuthLoginRequest;
pub(crate) use requests::AuthRequestValidationError;
pub(crate) use requests::AuthResetTokenRequest;
pub(crate) use requests::AuthResetTokenRequestValidationError;
pub(crate) use requests::CreateGameRequest;
pub(crate) use requests::CreateGameRequestBody;
pub(crate) use requests::CreateGameRequestValidationError;
pub(crate) use requests::DeleteTerritoryQueryParams;
pub(crate) use requests::DeleteUnitQueryParams;
pub(crate) use requests::GetGameBoardQueryParams;
pub(crate) use requests::GetGameLogsQueryParams;
pub(crate) use requests::GetGameMessagesStreamQueryParams;
pub(crate) use requests::GetGamesQueryParams;
pub(crate) use requests::GetGamesRequest;
pub(crate) use requests::GetGamesRequestValidationError;
pub(crate) use requests::JoinGameRequest;
pub(crate) use requests::JoinGameRequestBody;
pub(crate) use requests::JoinGameRequestValidationError;
pub(crate) use requests::PostGameMessageRequestBody;
pub(crate) use requests::SetCommentRequest;
pub(crate) use requests::SetCommentRequestBody;
pub(crate) use requests::SetCommentRequestValidationError;
pub(crate) use requests::SetDrawProposalRequest;
pub(crate) use requests::SetDrawProposalRequestBody;
pub(crate) use requests::SetDrawProposalRequestValidationError;
pub(crate) use requests::SetNextUpdateAtRequest;
pub(crate) use requests::SetNextUpdateAtRequestBody;
pub(crate) use requests::SetNextUpdateAtRequestValidationError;
pub(crate) use requests::SetProgressConsensusRequest;
pub(crate) use requests::SetProgressConsensusRequestBody;
pub(crate) use requests::SetProgressConsensusRequestValidationError;
pub(crate) use requests::SetProgressModeRequest;
pub(crate) use requests::SetProgressModeRequestBody;
pub(crate) use requests::SetProgressModeRequestValidationError;
pub(crate) use requests::SetStartRequest;
pub(crate) use requests::SetStartRequestBody;
pub(crate) use requests::SetStartRequestValidationError;
pub(crate) use requests::SetTerritoryRequest;
pub(crate) use requests::SetTerritoryRequestBody;
pub(crate) use requests::SetTerritoryRequestValidationError;
pub(crate) use requests::SetUnitRequest;
pub(crate) use requests::SetUnitRequestBody;
pub(crate) use requests::SetUnitRequestValidationError;
pub(crate) use requests::UnitSpecBody;
pub(crate) use responses::ApiErrorResponse;
pub(crate) use responses::AuthLoginResponse;
pub(crate) use responses::AuthLoginResponseUser;
pub(crate) use responses::AuthResetTokenResponse;
pub(crate) use responses::CreateGameResponse;
pub(crate) use responses::GameBoardPowerResponse;
pub(crate) use responses::GameBoardTerritoryResponse;
pub(crate) use responses::GameBoardUnitResponse;
pub(crate) use responses::GameListItem;
pub(crate) use responses::GameListItemOwner;
pub(crate) use responses::GameListItemRegulation;
pub(crate) use responses::GameLogMessage;
pub(crate) use responses::GameLogNotice;
pub(crate) use responses::GameLogSenderUser;
pub(crate) use responses::GameResultOrderResponse;
pub(crate) use responses::GameResultPhaseResponse;
pub(crate) use responses::GameResultUnitResponse;
pub(crate) use responses::GetGameBoardResponse;
pub(crate) use responses::GetGameLogsResponse;
pub(crate) use responses::GetGameResponse;
pub(crate) use responses::GetGameResponseGame;
pub(crate) use responses::GetGameResponsePlayer;
pub(crate) use responses::GetGameResponseUser;
pub(crate) use responses::GetGameResultResponse;
pub(crate) use responses::GetGamesResponse;
pub(crate) use responses::GetMeResponse;
pub(crate) use responses::JoinGameResponse;
pub(crate) use responses::SetCommentResponse;
pub(crate) use responses::SetDrawProposalResponse;
pub(crate) use responses::SetNextUpdateAtResponse;
pub(crate) use responses::SetProgressConsensusResponse;
pub(crate) use responses::SetProgressModeResponse;
pub(crate) use responses::SetStartResponse;
pub(crate) use responses::SetTerritoryResponse;
pub(crate) use responses::SetUnitResponse;
pub(crate) use responses::UnitResponseBody;
pub(crate) use router::AppState;
pub(crate) use router::RequesterAccessToken;

// ============================================================================
// re-exports
// ============================================================================

pub(crate) use super::AuthError;
pub(crate) use super::AuthService;
pub(crate) use super::CreateGameCommand;
pub(crate) use super::CreateGameError;
pub(crate) use super::DiscordApiClient;
pub(crate) use super::DiscordClientError;
pub(crate) use super::DiscordIdentityProvider;
pub(crate) use super::DurationType;
pub(crate) use super::FaceType;
pub(crate) use super::GameProgressionError;
pub(crate) use super::GameProgressionService;
pub(crate) use super::GameRepository;
pub(crate) use super::GameService;
pub(crate) use super::GameStatus;
pub(crate) use super::GameStatusFilter;
pub(crate) use super::GetGameError;
pub(crate) use super::JoinGameCommand;
pub(crate) use super::JoinGameError;
pub(crate) use super::ListGamesError;
pub(crate) use super::ListGamesResult;
pub(crate) use super::LoginCommand;
pub(crate) use super::LoginUser;
pub(crate) use super::Power;
pub(crate) use super::ProgressMode;
pub(crate) use super::Regulation;
pub(crate) use super::RepositoryError;
pub(crate) use super::SetCommentCommand;
pub(crate) use super::SetCommentError;
pub(crate) use super::SetDrawProposalCommand;
pub(crate) use super::SetDrawProposalError;
pub(crate) use super::SetNextUpdateAtCommand;
pub(crate) use super::SetNextUpdateAtError;
pub(crate) use super::SetProgressConsensusCommand;
pub(crate) use super::SetProgressConsensusError;
pub(crate) use super::SetProgressModeCommand;
pub(crate) use super::SetProgressModeError;
pub(crate) use super::SetStartCommand;
pub(crate) use super::SetStartError;
pub(crate) use super::SetTerritoryCommand;
pub(crate) use super::SetTerritoryError;
pub(crate) use super::SetUnitCommand;
pub(crate) use super::SetUnitError;
pub(crate) use super::SqliteGameRepository;
pub(crate) use super::SqliteMessageRepository;
pub(crate) use super::SqliteOrderSubmissionRepository;
pub(crate) use super::SqliteUserRepository;
pub(crate) use super::UnitSpec;
pub(crate) use super::User;
pub(crate) use super::UserRepository;
