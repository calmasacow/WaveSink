use thiserror::Error;

/// All backend errors; the control socket reports them as strings.
#[derive(Debug, Error)]
pub enum SinkError {
    #[error("unknown virtual sink: {0}")]
    UnknownSink(String),

    #[error("config error: {0}")]
    Config(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
