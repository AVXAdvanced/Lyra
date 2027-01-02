use std::io;
use std::path::PathBuf;

pub type Result<T, E = LyraError> = std::result::Result<T, E>;

/// Everything that can go wrong. Variants are meant to be shown to users as-is.
#[derive(Debug, thiserror::Error)]
pub enum LyraError {
    #[error("nothing to encrypt: no input paths were given")]
    NoInputs,

    #[error("input not found: {}", .0.display())]
    InputNotFound(PathBuf),

    #[error("two inputs are both named {0:?}; rename one or put it in a folder")]
    DuplicateName(String),

    #[error("{} changed while it was being encrypted; try again", .0.display())]
    InputChanged(PathBuf),

    #[error("output already exists: {}", .0.display())]
    OutputExists(PathBuf),

    #[error("password must not be empty")]
    EmptyPassphrase,

    #[error("this is not a Lyra package")]
    NotAPackage,

    #[error("package format version {0} is not supported by this version of Lyra")]
    UnsupportedVersion(u8),

    #[error("wrong password")]
    WrongPassphrase,

    #[error("package is corrupted or has been tampered with")]
    Corrupted,

    #[error("package contains an unsafe entry and was rejected: {0}")]
    UnsafeEntry(String),

    #[error("cancelled; the extracted files were deleted")]
    Declined,

    #[error("cancelled before it was finished")]
    Cancelled,

    #[error("this package is locked with a key, not a password")]
    NeedsKey,

    #[error("this package is locked with a password, not a key")]
    NeedsPassword,

    #[error("none of your keys can open this package")]
    NoMatchingKey,

    #[error("choose at least one key to lock the package with")]
    NoRecipients,

    #[error("a package can be locked with at most {0} keys")]
    TooManyRecipients(usize),

    #[error("this is not a valid key")]
    InvalidKey,

    #[error("this is not a Lyra key file")]
    NotAKeyFile,

    #[error("key file version {0} is not supported by this version of Lyra")]
    UnsupportedKeyFile(u8),

    #[error("encryption error: {0}")]
    Crypto(String),

    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<age::DecryptError> for LyraError {
    fn from(e: age::DecryptError) -> Self {
        use age::DecryptError as D;
        match e {
            D::DecryptionFailed | D::KeyDecryptionFailed | D::NoMatchingKeys => {
                LyraError::WrongPassphrase
            }
            D::InvalidHeader | D::InvalidMac | D::UnknownFormat => LyraError::Corrupted,
            D::Io(e) => LyraError::Io(e),
            other => LyraError::Crypto(other.to_string()),
        }
    }
}

impl From<age::EncryptError> for LyraError {
    fn from(e: age::EncryptError) -> Self {
        match e {
            age::EncryptError::Io(e) => LyraError::Io(e),
            other => LyraError::Crypto(other.to_string()),
        }
    }
}

/// While reading the decrypted stream, age reports failed chunk authentication
/// (tampering) as `InvalidData` and truncation as `UnexpectedEof`.
pub(crate) fn classify_read_error(e: io::Error) -> LyraError {
    match e.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => LyraError::Corrupted,
        _ => LyraError::Io(e),
    }
}
