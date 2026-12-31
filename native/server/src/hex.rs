use std::fmt::Write;

/// Lowercase hex, as `{:x}` formatted digests before the digest 0.11 line.
pub fn lower(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}
