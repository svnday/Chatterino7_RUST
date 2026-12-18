//! Helix errors, from the C++ `HelixEnums.hpp` failure enums.

/// Why a Helix request failed. The union of the C++ per-endpoint error
/// enums (`HelixBanUserError`, `HelixGetChattersError`, ...); each method
/// lists the kinds it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Anything not mapped below, including network errors.
    Unknown,
    /// Twitch's message is meant to be shown as is.
    Forwarded,
    UserMissingScope,
    UserNotAuthenticated,
    UserNotAuthorized,
    UserNotBroadcaster,
    Ratelimited,
    ConflictingOperation,
    // Whispers
    NoVerifiedPhone,
    RecipientBlockedUser,
    WhisperSelf,
    // Chat color
    InvalidColor,
    // Bans
    TargetBanned,
    CannotBanUser,
    TargetNotBanned,
    // Warnings
    CannotWarnUser,
    // Chat settings
    /// A duration outside Twitch's range ("must be in the range").
    OutOfRange,
    // Raids
    CantRaidYourself,
    NoRaidPending,
    // Shoutouts
    UserIsBroadcaster,
    BroadcasterNotLive,
    // Commercials
    TokenMustMatchBroadcaster,
    BroadcasterNotStreaming,
    MissingLengthParameter,
    // Clips
    ClipsUnavailable,
    ClipsDisabled,
    ClipsRestricted,
    ClipsRestrictedCategory,
    // Shield mode
    /// "Requester does not have permissions" (not a moderator).
    MissingPermission,
    // Moderators
    TargetAlreadyModded,
    TargetIsVIP,
    TargetNotModded,
    // Messages
    MessageUnavailable,
    /// Send Chat Message: 422.
    MessageTooLarge,
    // Pins
    AlreadyPinned,
    // AutoMod
    MessageAlreadyProcessed,
    MessageNotFound,
    // EventSub subscriptions
    BadRequest,
    Forbidden,
    /// The websocket session is gone (`NoSession`).
    NoSession,
}

/// A failed Helix request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub kind: ErrorKind,
    /// The HTTP status, or `None` if no response arrived.
    pub status: Option<u16>,
    /// Twitch's `message` for the failure, or the network error.
    pub message: String,
}
