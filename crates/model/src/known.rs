//! Names from a list that other versions of Overtone may have added to.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

/// An enum whose values are stored and sent as fixed names.
pub trait Named: Copy {
    fn as_str(self) -> &'static str;
    fn parse(name: &str) -> Option<Self>;
}

/// Defines an enum from one list of values and their names, so each name is
/// written once. Databases, scripts and other devices rely on these names, so never
/// change an existing one.
macro_rules! named_enum {
    ($(#[$meta:meta])* $enum:ident { $($(#[$value_meta:meta])* $value:ident => $name:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
        #[ts(export)]
        pub enum $enum {
            $($(#[$value_meta])* #[serde(rename = $name)] $value,)+
        }

        impl $enum {
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$value,)+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$value => $name,)+
                }
            }

            #[must_use]
            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|value| value.as_str() == name)
            }
        }

        impl $crate::Named for $enum {
            fn as_str(self) -> &'static str {
                self.as_str()
            }

            fn parse(name: &str) -> Option<Self> {
                Self::parse(name)
            }
        }

        impl std::fmt::Display for $enum {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

/// A stored or received name that this version may not know, because a newer
/// version wrote it. An unknown name is kept as it is, so one such value
/// doesn't make the rest unreadable, and it is written back unchanged.
///
/// Make one from text with [`from_name`](Self::from_name), never with
/// `Unknown` directly: a known name in `Unknown` doesn't equal its `Known`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, TS)]
#[ts(export, untagged)]
pub enum MaybeKnown<T> {
    Known(T),
    Unknown(String),
}

impl<T: Named> MaybeKnown<T> {
    #[must_use]
    pub fn from_name(name: String) -> Self {
        T::parse(&name).map_or(Self::Unknown(name), Self::Known)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Known(value) => value.as_str(),
            Self::Unknown(name) => name,
        }
    }
}

impl<T: Named> From<T> for MaybeKnown<T> {
    fn from(value: T) -> Self {
        Self::Known(value)
    }
}

impl<T: Named> fmt::Display for MaybeKnown<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<T: Named> Serialize for MaybeKnown<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de, T: Named> Deserialize<'de> for MaybeKnown<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from_name)
    }
}

#[cfg(test)]
mod tests {
    use crate::{CompanionOpKind, MaybeKnown, Named, Provider, SourceCodec};

    /// Libraries, phones and the CLI's JSON hold these names.
    #[test]
    fn stored_names_never_change() {
        fn check<T>(all: &[T], names: &[&str])
        where
            T: Named + std::fmt::Debug + PartialEq + serde::Serialize + serde::de::DeserializeOwned,
        {
            let texts: Vec<_> = all.iter().map(|value| value.as_str()).collect();
            assert_eq!(texts, names);
            for value in all {
                assert_eq!(T::parse(value.as_str()).as_ref(), Some(value));
                let json = serde_json::to_string(value).expect("json");
                assert_eq!(json, format!("\"{}\"", value.as_str()));
                assert_eq!(&serde_json::from_str::<T>(&json).expect("parse"), value);
            }
        }
        check(
            &CompanionOpKind::ALL,
            &[
                "vibe_create",
                "vibe_rename",
                "vibe_delete",
                "vibe_assign",
                "vibe_unassign",
                "set_review",
                "set_field_override",
                "clear_field_override",
            ],
        );
        check(&Provider::ALL, &["acoustid", "musicbrainz", "discogs"]);
        check(
            &SourceCodec::ALL,
            &["mp3", "aac", "vorbis", "opus", "wma", "mp2", "musepack"],
        );
    }

    #[test]
    fn an_unknown_name_is_kept_as_it_is() {
        for (name, expected) in [
            ("discogs", MaybeKnown::Known(Provider::Discogs)),
            ("beatport", MaybeKnown::Unknown("beatport".into())),
            // Names are exact, so what was stored is what is written back.
            ("Discogs", MaybeKnown::Unknown("Discogs".into())),
            ("", MaybeKnown::Unknown(String::new())),
        ] {
            let json = serde_json::to_string(name).expect("json");
            let read: MaybeKnown<Provider> = serde_json::from_str(&json).expect("read");
            assert_eq!(read, expected);
            assert_eq!(read, MaybeKnown::from_name(name.to_owned()));
            assert_eq!(read.to_string(), name);
            assert_eq!(serde_json::to_string(&read).expect("write"), json);
        }
        assert!(serde_json::from_str::<MaybeKnown<Provider>>("7").is_err());
    }
}
