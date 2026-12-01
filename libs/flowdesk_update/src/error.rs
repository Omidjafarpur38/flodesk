use crate::contract::Code;
use std::{fmt, io};

#[derive(Debug)]
pub enum UpdateError {
    Contract(Code),
    State(String),
    Locked,
    NoRollbackTarget(String),
    Io(io::Error),
}
pub type Result<T> = std::result::Result<T, UpdateError>;
impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for UpdateError {}
impl From<io::Error> for UpdateError {
    fn from(e: io::Error) -> Self {
        UpdateError::Io(e)
    }
}
impl From<Code> for UpdateError {
    fn from(c: Code) -> Self {
        UpdateError::Contract(c)
    }
}
