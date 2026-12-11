use thiserror::Error;

#[derive(Debug, Clone, Error)]
#[error("{message}")]
pub struct SessoraError {
    pub code: String,
    pub message: String,
}

impl SessoraError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub type Result<T> = std::result::Result<T, SessoraError>;

#[macro_export]
macro_rules! demand {
    ($cond:expr, $code:expr, $msg:expr) => {
        if !($cond) {
            return Err($crate::error::SessoraError::new($code, $msg));
        }
    };
}
