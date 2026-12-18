// ============================================================================
// modules
// ============================================================================

mod auth_service;
mod discord_api_client;
mod error;
mod game_progression_service;
mod game_service;
mod order_service;

// ============================================================================
// exports
// ============================================================================

pub(crate) use auth_service::AuthService;
pub(crate) use auth_service::DiscordIdentityProvider;
pub(crate) use auth_service::LoginCommand;
pub(crate) use auth_service::LoginUser;
pub(crate) use discord_api_client::DiscordApiClient;
pub(crate) use error::AuthError;
pub(crate) use error::CreateGameError;
pub(crate) use error::DiscordClientError;
pub(crate) use error::GameProgressionError;
pub(crate) use error::GetGameError;
pub(crate) use error::JoinGameError;
pub(crate) use error::JoinGameForbiddenReason;
pub(crate) use error::ListGamesError;
pub(crate) use error::OrdersError;
pub(crate) use error::SetCommentError;
pub(crate) use error::SetDrawProposalError;
pub(crate) use error::SetNextUpdateAtError;
pub(crate) use error::SetProgressConsensusError;
pub(crate) use error::SetProgressModeError;
pub(crate) use error::SetStartError;
pub(crate) use error::SetTerritoryError;
pub(crate) use error::SetUnitError;
pub(crate) use game_progression_service::GameProgressionService;
pub(crate) use game_service::CreateGameCommand;
pub(crate) use game_service::GameService;
pub(crate) use game_service::JoinGameCommand;
pub(crate) use game_service::ListGamesResult;
pub(crate) use game_service::SetCommentCommand;
pub(crate) use game_service::SetDrawProposalCommand;
pub(crate) use game_service::SetNextUpdateAtCommand;
pub(crate) use game_service::SetProgressConsensusCommand;
pub(crate) use game_service::SetProgressModeCommand;
pub(crate) use game_service::SetStartCommand;
pub(crate) use game_service::SetTerritoryCommand;
pub(crate) use game_service::SetUnitCommand;
pub(crate) use game_service::UnitSpec;
pub(crate) use order_service::GetOrdersCommand;
pub(crate) use order_service::OrderSpec;
pub(crate) use order_service::OrdersView;
pub(crate) use order_service::SubmitOrdersCommand;
pub(crate) use order_service::phase_kind_of;

// ============================================================================
// re-exports
// ============================================================================

pub(crate) use super::DiscordProfile;
pub(crate) use super::Game;
pub(crate) use super::GameRepository;
pub(crate) use super::GameStatus;
pub(crate) use super::GameStatusFilter;
pub(crate) use super::GameSummary;
pub(crate) use super::NewGame;
pub(crate) use super::NewUser;
pub(crate) use super::Phase;
pub(crate) use super::PhaseContext;
pub(crate) use super::Player;
pub(crate) use super::Power;
pub(crate) use super::Province;
pub(crate) use super::Regulation;
pub(crate) use super::RepositoryError;
pub(crate) use super::Unit;
pub(crate) use super::UserProfileUpdate;
pub(crate) use super::UserRecord;
pub(crate) use super::UserRepository;
