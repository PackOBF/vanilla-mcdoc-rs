use crate::error::Error;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

/// A Minecraft Java Edition release version (e.g. `1.21.4`, `1.21.11`, `26.1`, `26.4`, `26.4.1`).
///
/// Comparisons are component-wise with implicit trailing zeros, so `1.21 == 1.21.0`,
/// `26.4 == 26.4.0 < 26.4.1`, and `1.21.4 < 1.21.11 < 26.1 < 26.4 < 26.4.1`.
#[derive(Clone, Debug)]
pub struct McVersion {
    parts: Vec<u32>,
}

impl McVersion {
    /// Creates a new version from numeric components (e.g. `&[1, 21, 4]`, `&[26, 4]`, or `&[26, 4, 1]`).
    #[must_use]
    pub fn new(parts: &[u32]) -> Self {
        Self {
            parts: parts.to_vec(),
        }
    }

    /// Parses a version string such as `"1.21.4"`, `"v1.21.4"`, `"v1-21-4"`, `"26.4"`, or `"26.4.1"`.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        raw.parse()
    }

    /// Returns the raw numeric components of this version.
    #[must_use]
    pub fn parts(&self) -> &[u32] {
        &self.parts
    }

    /// Returns the component slice with trailing zeros trimmed for canonical equality/hashing.
    fn trimmed(&self) -> &[u32] {
        let mut end = self.parts.len();
        while end > 0 && self.parts[end - 1] == 0 {
            end -= 1;
        }
        &self.parts[..end]
    }

    /// Maps a resource-pack `pack_format` major number to the corresponding baseline
    /// [`McVersion`], compatible with PackOBF's `MinecraftVersion` enum.
    #[must_use]
    pub fn from_pack_format(pack_format: u32) -> Option<Self> {
        match pack_format {
            34 => Some(Self::new(&[1, 21, 1])),
            42 => Some(Self::new(&[1, 21, 2])),
            46 => Some(Self::new(&[1, 21, 4])),
            55 => Some(Self::new(&[1, 21, 5])),
            63 => Some(Self::new(&[1, 21, 6])),
            64 => Some(Self::new(&[1, 21, 7])),
            69 => Some(Self::new(&[1, 21, 9])),
            75 => Some(Self::new(&[1, 21, 11])),
            84 => Some(Self::new(&[26, 1])),
            88 => Some(Self::new(&[26, 2])),
            97 => Some(Self::new(&[26, 3])),
            104 => Some(Self::new(&[26, 4])),
            _ => None,
        }
    }

    /// Maps a [`McVersion`] to its Minecraft resource-pack `(major, minor)` pack format, if known.
    #[must_use]
    pub fn pack_format(&self) -> Option<(u32, u32)> {
        let p = self.trimmed();
        match p {
            [1, 21] | [1, 21, 1] => Some((34, 0)),
            [1, 21, 2] | [1, 21, 3] => Some((42, 0)),
            [1, 21, 4] => Some((46, 0)),
            [1, 21, 5] => Some((55, 0)),
            [1, 21, 6] => Some((63, 0)),
            [1, 21, 7] | [1, 21, 8] => Some((64, 0)),
            [1, 21, 9] | [1, 21, 10] => Some((69, 0)),
            [1, 21, 11] => Some((75, 0)),
            [26, 1] => Some((84, 0)),
            [26, 2] => Some((88, 0)),
            [26, 3] => Some((97, 0)),
            [26, 4] | [26, 4, 1] => Some((104, 0)),
            _ => None,
        }
    }
}

impl PartialEq for McVersion {
    fn eq(&self, other: &Self) -> bool {
        self.trimmed() == other.trimmed()
    }
}

impl Eq for McVersion {}

impl Hash for McVersion {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.trimmed().hash(state);
    }
}

impl PartialOrd for McVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for McVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.parts.len().max(other.parts.len());
        for i in 0..len {
            let a = self.parts.get(i).copied().unwrap_or(0);
            let b = other.parts.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                non_eq => return non_eq,
            }
        }
        Ordering::Equal
    }
}

impl FromStr for McVersion {
    type Err = Error;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let trimmed = raw.trim();
        let stripped = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        if stripped.is_empty() {
            return Err(Error::InvalidVersion(raw.to_string()));
        }
        let mut parts = Vec::new();
        for seg in stripped.split(['.', '-']) {
            if seg.is_empty() {
                return Err(Error::InvalidVersion(raw.to_string()));
            }
            let num = seg
                .parse::<u32>()
                .map_err(|_| Error::InvalidVersion(raw.to_string()))?;
            parts.push(num);
        }
        Ok(Self { parts })
    }
}

impl fmt::Display for McVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{part}")?;
        }
        Ok(())
    }
}

/// Half-open Minecraft version range `[since, until)` following `vanilla-mcdoc` conventions:
/// - `since`: inclusive lower bound (`version >= since`)
/// - `until`: exclusive upper bound (`version < until`)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionRange {
    /// Inclusive lower bound (`#[since="..."]`).
    pub since: Option<McVersion>,
    /// Exclusive upper bound (`#[until="..."]`).
    pub until: Option<McVersion>,
}

impl VersionRange {
    /// Returns `true` if neither `since` nor `until` is set.
    #[must_use]
    pub const fn is_unbounded(&self) -> bool {
        self.since.is_none() && self.until.is_none()
    }

    /// Returns `true` if `version` falls within `[since, until)`.
    #[must_use]
    pub fn contains(&self, version: &McVersion) -> bool {
        let after_since = self.since.as_ref().is_none_or(|s| version >= s);
        let before_until = self.until.as_ref().is_none_or(|u| version < u);
        after_since && before_until
    }

    /// Returns the intersection of two version ranges.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        let since = match (&self.since, &other.since) {
            (Some(a), Some(b)) => Some(a.max(b).clone()),
            (Some(a), None) | (None, Some(a)) => Some(a.clone()),
            (None, None) => None,
        };
        let until = match (&self.until, &other.until) {
            (Some(a), Some(b)) => Some(a.min(b).clone()),
            (Some(a), None) | (None, Some(a)) => Some(a.clone()),
            (None, None) => None,
        };
        Self { since, until }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn version_ordering_and_equality() {
        let v1_21 = McVersion::parse("1.21").unwrap();
        let v1_21_0 = McVersion::parse("1.21.0").unwrap();
        let v1_21_4 = McVersion::parse("1.21.4").unwrap();
        let v1_21_11 = McVersion::parse("1.21.11").unwrap();
        let v26_1 = McVersion::parse("26.1").unwrap();
        let v26_3 = McVersion::parse("26.3").unwrap();
        let v26_4 = McVersion::parse("26.4").unwrap();
        let v26_4_0 = McVersion::parse("26.4.0").unwrap();
        let v26_4_1 = McVersion::parse("26.4.1").unwrap();

        assert_eq!(v1_21, v1_21_0);
        assert!(v1_21_0 < v1_21_4);
        assert!(v1_21_4 < v1_21_11);
        assert!(v1_21_11 < v26_1);
        assert!(v26_1 < v26_3);
        assert!(v26_3 < v26_4);
        assert_eq!(v26_4, v26_4_0);
        assert!(v26_4 < v26_4_1);
        assert_eq!(McVersion::parse("v1-21-4").unwrap(), v1_21_4);
        assert_eq!(McVersion::parse("v26-4-1").unwrap(), v26_4_1);
        assert_eq!(v1_21_4.to_string(), "1.21.4");
        assert_eq!(v26_4.to_string(), "26.4");
        assert_eq!(v26_4_1.to_string(), "26.4.1");
    }

    #[test]
    fn pack_format_mapping_includes_26_4_and_26_4_1() {
        assert_eq!(
            McVersion::from_pack_format(104),
            Some(McVersion::new(&[26, 4]))
        );
        assert_eq!(McVersion::new(&[26, 4]).pack_format(), Some((104, 0)));
        assert_eq!(McVersion::new(&[26, 4, 0]).pack_format(), Some((104, 0)));
        assert_eq!(McVersion::new(&[26, 4, 1]).pack_format(), Some((104, 0)));
        assert_eq!(McVersion::from_pack_format(97), Some(McVersion::new(&[26, 3])));
        assert_eq!(McVersion::new(&[26, 3]).pack_format(), Some((97, 0)));
    }

    #[test]
    fn version_range_half_open_semantics() {
        let range = VersionRange {
            since: Some(McVersion::new(&[1, 21, 2])),
            until: Some(McVersion::new(&[1, 21, 4])),
        };
        assert!(!range.contains(&McVersion::new(&[1, 21, 1])));
        assert!(range.contains(&McVersion::new(&[1, 21, 2])));
        assert!(range.contains(&McVersion::new(&[1, 21, 3])));
        assert!(!range.contains(&McVersion::new(&[1, 21, 4])));

        let since_26_4 = VersionRange {
            since: Some(McVersion::new(&[26, 4])),
            until: None,
        };
        assert!(!since_26_4.contains(&McVersion::new(&[26, 3])));
        assert!(since_26_4.contains(&McVersion::new(&[26, 4])));
        assert!(since_26_4.contains(&McVersion::new(&[26, 4, 1])));

        let until_26_4 = VersionRange {
            since: None,
            until: Some(McVersion::new(&[26, 4])),
        };
        assert!(until_26_4.contains(&McVersion::new(&[26, 3])));
        assert!(!until_26_4.contains(&McVersion::new(&[26, 4])));
        assert!(!until_26_4.contains(&McVersion::new(&[26, 4, 1])));
    }
}
