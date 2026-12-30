use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreId {
    Numeric(u64),
    Alpha(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::Alpha(_)) => Ordering::Less,
            (Self::Alpha(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::Alpha(a), Self::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ParseVersionError {
    Empty,
    InvalidSegment(String),
    InvalidPrerelease(String),
    InvalidBuild(String),
}

impl fmt::Display for ParseVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty version string"),
            Self::InvalidSegment(s) => write!(f, "invalid numeric version segment: {s}"),
            Self::InvalidPrerelease(s) => write!(f, "invalid prerelease identifier: {s}"),
            Self::InvalidBuild(s) => write!(f, "invalid build metadata: {s}"),
        }
    }
}

impl std::error::Error for ParseVersionError {}

#[derive(Clone, Debug)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub extra: Vec<u64>,
    pub prerelease: Vec<PreId>,
    pub build: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Result<Self, ParseVersionError> {
        let trimmed = raw.trim();
        let without_v = trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V')).unwrap_or(trimmed);
        if without_v.is_empty() {
            return Err(ParseVersionError::Empty);
        }

        let (before_build, build) = match without_v.split_once('+') {
            Some((left, right)) => {
                if right.is_empty()
                    || !right.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                {
                    return Err(ParseVersionError::InvalidBuild(right.to_string()));
                }
                (left, Some(right.to_string()))
            }
            None => (without_v, None),
        };

        let (core, prerelease) = match before_build.split_once('-') {
            Some((left, right)) => {
                if right.is_empty() {
                    return Err(ParseVersionError::InvalidPrerelease(String::new()));
                }
                let mut ids = Vec::new();
                for part in right.split('.') {
                    if part.is_empty()
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        return Err(ParseVersionError::InvalidPrerelease(part.to_string()));
                    }
                    if part.bytes().all(|b| b.is_ascii_digit()) {
                        let num = part
                            .parse::<u64>()
                            .map_err(|_| ParseVersionError::InvalidPrerelease(part.to_string()))?;
                        ids.push(PreId::Numeric(num));
                    } else {
                        ids.push(PreId::Alpha(part.to_string()));
                    }
                }
                (left, ids)
            }
            None => (before_build, Vec::new()),
        };

        if core.is_empty() {
            return Err(ParseVersionError::Empty);
        }

        let mut nums = Vec::new();
        for part in core.split('.') {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ParseVersionError::InvalidSegment(part.to_string()));
            }
            let num = part
                .parse::<u64>()
                .map_err(|_| ParseVersionError::InvalidSegment(part.to_string()))?;
            nums.push(num);
        }

        let major = nums[0];
        let minor = nums.get(1).copied().unwrap_or(0);
        let patch = nums.get(2).copied().unwrap_or(0);
        let extra = if nums.len() > 3 { nums[3..].to_vec() } else { Vec::new() };

        Ok(Self { major, minor, patch, extra, prerelease, build })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    fn cmp_core(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| {
                let max_len = self.extra.len().max(other.extra.len());
                for i in 0..max_len {
                    let a = self.extra.get(i).copied().unwrap_or(0);
                    let b = other.extra.get(i).copied().unwrap_or(0);
                    match a.cmp(&b) {
                        Ordering::Equal => {}
                        ord => return ord,
                    }
                }
                Ordering::Equal
            })
    }
}

impl PartialEq for SemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for SemVer {}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_core(other).then_with(|| {
            match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.prerelease.cmp(&other.prerelease),
            }
        })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for n in &self.extra {
            write!(f, ".{n}")?;
        }
        if !self.prerelease.is_empty() {
            f.write_str("-")?;
            for (i, id) in self.prerelease.iter().enumerate() {
                if i > 0 {
                    f.write_str(".")?;
                }
                match id {
                    PreId::Numeric(n) => write!(f, "{n}")?,
                    PreId::Alpha(s) => f.write_str(s)?,
                }
            }
        }
        if let Some(build) = &self.build {
            write!(f, "+{build}")?;
        }
        Ok(())
    }
}

fn parse_lenient_parts(raw: &str) -> Vec<u64> {
    let v = raw.trim();
    let v = v.strip_prefix('v').or_else(|| v.strip_prefix('V')).unwrap_or(v);
    let v = match v.find(['-', '+']) {
        Some(idx) => &v[..idx],
        None => v,
    };
    v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect()
}

pub fn compare_versions(v1: &str, v2: &str) -> Ordering {
    if let (Ok(a), Ok(b)) = (SemVer::parse(v1), SemVer::parse(v2)) {
        return a.cmp(&b);
    }
    let p1 = parse_lenient_parts(v1);
    let p2 = parse_lenient_parts(v2);
    let max_len = p1.len().max(p2.len());
    for i in 0..max_len {
        let n1 = p1.get(i).copied().unwrap_or(0);
        let n2 = p2.get(i).copied().unwrap_or(0);
        match n1.cmp(&n2) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    Ordering::Equal
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    compare_versions(remote, current) == Ordering::Greater
}

pub fn parse_version_output(stdout: &str) -> Option<SemVer> {
    let first_line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    for token in first_line.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| c == ',' || c == ';');
        if cleaned.contains('.') {
            if let Ok(ver) = SemVer::parse(cleaned) {
                return Some(ver);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        let cases = [
            ("0.13.0", "0.12.5", true),
            ("v0.13.0", "0.12.5", true),
            ("0.12.5", "0.12.5", false),
            ("0.12.4", "0.12.5", false),
            ("1.0.0", "0.12.5", true),
            ("0.12.5.1", "0.12.5", true),
            ("0.12.5", "0.12.5.1", false),
        ];

        for (remote, current, newer) in cases {
            assert_eq!(is_newer_version(remote, current), newer, "is_newer_version({remote:?}, {current:?})");
        }
    }

    #[test]
    fn semver_prerelease_and_build_precedence() {
        let chain = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for pair in chain.windows(2) {
            assert!(is_newer_version(pair[1], pair[0]), "{} should be newer than {}", pair[1], pair[0]);
            assert!(!is_newer_version(pair[0], pair[1]), "{} should not be newer than {}", pair[0], pair[1]);
        }

        assert_eq!(compare_versions("1.0.0+build.1", "1.0.0+build.2"), Ordering::Equal);
        assert_eq!(compare_versions("V1.2", "1.2.0"), Ordering::Equal);
        assert_eq!(compare_versions("1.2.0.0", "1.2.0"), Ordering::Equal);
        assert!(SemVer::parse("1.0.0-beta.1").unwrap().is_prerelease());
        assert!(!SemVer::parse("1.0.0").unwrap().is_prerelease());
    }

    #[test]
    fn semver_rejects_bad_inputs_and_lenient_fallback_handles_legacy() {
        assert!(SemVer::parse("").is_err());
        assert!(SemVer::parse("v").is_err());
        assert!(SemVer::parse("1.2.x").is_err());
        assert!(SemVer::parse("1.2.3-").is_err());
        assert!(SemVer::parse("1.2.3+").is_err());
        assert!(is_newer_version("1.2.x", "1.1.0"));
    }

    #[test]
    fn parses_version_cli_output() {
        assert_eq!(parse_version_output("Echo 0.51.0\n"), Some(SemVer::parse("0.51.0").unwrap()));
        assert_eq!(parse_version_output("EchoAide v0.51.0-beta.1\r\n"), Some(SemVer::parse("0.51.0-beta.1").unwrap()));
        assert_eq!(parse_version_output("0.51.0"), Some(SemVer::parse("0.51.0").unwrap()));
        assert_eq!(parse_version_output("Echo unknown"), None);
    }
}
