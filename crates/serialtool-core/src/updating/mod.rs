//! Online self-update pure logic: SemVer 2.0 parsing/ordering, GitHub Releases &
//! Official Mirror (`app.cor2m4tes.com`) manifest parsing, candidate resolution,
//! target executable naming, and Windows PE64 header validation.

pub mod github;
pub mod mirror;
pub mod plan;
pub mod semver;

pub use github::{
    DEFAULT_RELEASE_ASSET_NAME, GitHubReleaseAssetDto, GitHubReleaseDto, GitHubReleaseParser,
    ReleaseCandidate, TargetArch,
};
pub use mirror::{
    DEFAULT_MIRROR_HOST, DEFAULT_MIRROR_MANIFEST_URL, GITHUB_SOURCE_NAME, MIRROR_SOURCE_NAME,
    MirrorManifestDto, MirrorManifestParser, MirrorPackageDto, UpdateSourceEndpoints,
    UpdateSourceMode,
};
pub use plan::UpdatePlanResolver;
pub use semver::{AppSemVer, SemVerError};
