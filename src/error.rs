use thiserror::Error;

/// A failure that ends a check with an error (exit 2), with a message safe to print
#[derive(Debug, Error)]
pub enum Error {
    /// The API key is not in the environment
    #[error("HALCYON_API_KEY is not set. Export a workspace API key (hcy_...) to run a check")]
    MissingKey,
    /// An argument the API would refuse
    #[error("{0}")]
    Input(String),
    /// The API refused the request, with its message
    #[error("{0}")]
    Refused(String),
    /// The API stayed unavailable past the retry window
    #[error("Halcyon is unavailable (HTTP {0}). Try again later")]
    Unavailable(u16),
    /// The API could not be reached past the retry window
    #[error("Could not reach Halcyon at {url} ({reason})")]
    Unreachable { url: String, reason: String },
    /// The API answered something that is not the expected JSON
    #[error("Halcyon answered with an unexpected response")]
    Decode,
}
