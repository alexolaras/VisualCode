use std::fmt;

/// A 128-bit fingerprint: BLAKE3, truncated.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct H128([u8; 16]);

impl H128 {
    pub const ZERO: H128 = H128([0; 16]);

    pub fn of(bytes: &[u8]) -> Self {
        let mut hasher = Hasher128::default();
        hasher.write(bytes);
        hasher.finish()
    }

    /// Fingerprint of a source file, ignoring the difference between `\r\n` and `\n`.
    ///
    /// Git stores blobs with `\n` while a Windows checkout usually has `\r\n`.
    /// Without this, every file would look different from its committed version.
    pub fn of_source(text: &[u8]) -> Self {
        let mut hasher = Hasher128::default();
        let mut start = 0;
        for cr in memchr::memchr_iter(b'\r', text) {
            if text.get(cr + 1) == Some(&b'\n') {
                hasher.write(&text[start..cr]);
                start = cr + 1;
            }
        }
        hasher.write(&text[start..]);
        hasher.finish()
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        H128(bytes)
    }
}

impl fmt::Display for H128 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for H128 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Builds an [`H128`] incrementally.
#[derive(Clone, Default)]
pub struct Hasher128(blake3::Hasher);

impl Hasher128 {
    /// Adds raw bytes. Consecutive writes are concatenated.
    pub fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// Adds bytes preceded by their length, so that `("ab", "c")` and
    /// `("a", "bc")` give different results.
    pub fn write_delimited(&mut self, bytes: &[u8]) {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    pub fn finish(&self) -> H128 {
        let mut out = [0; 16];
        out.copy_from_slice(&self.0.finalize().as_bytes()[..16]);
        H128(out)
    }
}
