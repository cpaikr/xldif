//! A published release, as its `release-manifest.json` describes it, and
//! where its pages and files are.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::App;

/// A plain `major.minor.patch` version. A prerelease or a build cannot be
/// written as one: it is not a stable release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            // No sign, no leading zero, no suffix.
            let plain =
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
            plain.then(|| part.parse::<u64>().ok()).flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        Self::parse(&text).ok_or_else(|| format!("not a release version: {text}"))
    }
}

impl From<Version> for String {
    fn from(version: Version) -> Self {
        version.to_string()
    }
}

/// The release archive this platform installs from: the Rust target triple
/// the release workflows build (`TARGET` in `release.yml`). Other platforms
/// have no archive and update from source.
pub const TARGET: Option<&str> = if cfg!(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")) {
    Some("x86_64-pc-windows-msvc")
} else {
    None
};

pub const GITHUB: &str = "https://github.com";

/// The latest release's manifest, below the release origin. This is GitHub's
/// documented link to an asset of the latest release, which github.com and the
/// asset host serve rather than the REST API, so the API's limit of 60
/// requests an hour does not apply. GitHub's latest release is never a draft
/// or a prerelease.
pub fn latest_manifest_path(app: &App) -> String {
    format!("/{}/releases/latest/download/release-manifest.json", app.repository)
}

/// Where `app` finds releases, and whether requests there must stay on HTTPS:
/// GitHub, or for a debug build the local origin a test names.
pub fn origin(app: &App) -> (String, bool) {
    let test = app.fixture("RELEASE_ORIGIN").map(|origin| origin.trim_end_matches('/').to_owned());
    test.map_or_else(|| (GITHUB.to_owned(), true), |origin| (origin, false))
}

/// The fields a release's manifest is read for.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    tag: String,
    targets: Vec<Archive>,
}

/// One target's archive, as a manifest lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Archive {
    target: String,
    /// Not in the manifest of xldif's first release.
    #[serde(default)]
    pub sha256: String,
}

/// A stable release. Its workflow uploads every file before it publishes, so
/// the archives a published manifest lists are there.
#[derive(Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    archives: Vec<Archive>,
}

impl Release {
    /// Reads a manifest; an error says what "the latest release manifest" is
    /// or does not do.
    pub fn read(manifest: &[u8]) -> Result<Self, &'static str> {
        let manifest: Manifest = serde_json::from_slice(manifest).map_err(|_| "is not valid release-manifest JSON")?;
        let version = Version::parse(&manifest.version)
            .filter(|version| manifest.tag == format!("v{version}"))
            .ok_or("does not name a stable v<version> release")?;
        Ok(Self { version, archives: manifest.targets })
    }

    pub fn archive(&self, target: &str) -> Option<&Archive> {
        self.archives.iter().find(|archive| archive.target == target)
    }
}

/// The page of a release.
pub fn page(app: &App, version: Version) -> String {
    format!("{GITHUB}/{}/releases/tag/v{version}", app.repository)
}

/// What the release workflow names a target's archive, before `.zip`, and the
/// one folder in it.
pub fn archive_name(app: &App, version: Version, target: &str) -> String {
    format!("{}-v{version}-{target}", app.name)
}

/// Where a target's archive is, below the release origin.
pub fn archive_path(app: &App, version: Version, target: &str) -> String {
    format!("/{}/releases/download/v{version}/{}.zip", app.repository, archive_name(app, version, target))
}

/// How to build a version from source.
pub fn cargo_install(app: &App, version: &str) -> String {
    format!("cargo install --locked --force --git {GITHUB}/{} --tag v{version} {}-cli", app.repository, app.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order_numerically_and_reject_other_identities() {
        assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
        assert!(Version::parse("1.0.0") > Version::parse("0.99.99"));
        assert_eq!(Version::parse("1.2.3").map(|v| v.to_string()).as_deref(), Some("1.2.3"));
        for bad in ["", "1.2", "1.2.3.4", "01.2.3", "1..3", "+1.2.3", "v1.2.3", "1.2.3-rc.1", "1.2.3+build"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_manifest_names_a_stable_release_and_its_archives() {
        // As the workflow writes it, and as v0.1.0 of xldif was published,
        // before manifests held digests.
        let digest = "98ea6e4f216f2fb4b69fff9b3a44842c38686ca685f3f55dc48c5d3fb1107be4";
        let entry = r#""target":"x86_64-pc-windows-msvc","archive":"tooldif-v0.0.2-x86_64-pc-windows-msvc.zip""#;
        let current = format!(
            r#"{{"version":"0.0.2","tag":"v0.0.2","sourceRevision":"abc123","targets":[{{{entry},"sha256":"{digest}"}}]}}"#
        );
        let first = format!(r#"{{"version":"0.0.2","tag":"v0.0.2","targets":[{{{entry}}}]}}"#);
        for (manifest, sha256) in [(current, digest), (first, "")] {
            let release = Release::read(manifest.as_bytes()).unwrap();
            assert_eq!(release.version, Version(0, 0, 2));
            let archive = release.archive("x86_64-pc-windows-msvc").unwrap();
            assert_eq!(archive.sha256, sha256);
            let path = archive_path(&crate::TEST, release.version, "x86_64-pc-windows-msvc");
            let file = "tooldif-v0.0.2-x86_64-pc-windows-msvc.zip";
            assert_eq!(path, format!("/cpaikr/tooldif/releases/download/v0.0.2/{file}"));
            assert_eq!(release.archive("aarch64-apple-darwin"), None);
        }
        for (version, tag) in
            [("1.0.0", "v0.9.0"), ("1.0.0", "1.0.0"), ("1.0.0-rc.1", "v1.0.0-rc.1"), ("latest", "vlatest")]
        {
            let manifest = format!(r#"{{"version":"{version}","tag":"{tag}","targets":[]}}"#);
            assert!(Release::read(manifest.as_bytes()).unwrap_err().contains("stable"), "{version} {tag}");
        }
        assert!(Release::read(b"{").unwrap_err().contains("not valid"));
    }
}
