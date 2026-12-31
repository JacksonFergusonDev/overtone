//! Text that must not end up in logs or output.

use std::fmt;

use serde::Deserialize;

/// A token or API key.
///
/// `Debug` hides the value, and there is no `Display`, `Deref` or `Serialize`,
/// so it only leaves through [`expose`](Self::expose). A type that has to send
/// one writes a `serialize_with` for that field.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value itself, for sending or storing it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_value_and_expose_returns_it() {
        let secret: Secret = serde_json::from_str("\"hunter2\"").expect("parse");
        assert_eq!(secret.expose(), "hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(..)");
        assert_eq!(format!("{:#?}", Some(secret)), "Some(\n    Secret(..),\n)");
    }
}
