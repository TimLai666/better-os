use crate::defaults::{AdapterId, DefaultIntegration, IntegrationId, IntegrationKind};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use thiserror::Error;

pub const CURRENT_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComponentId(String);

impl ComponentId {
    pub fn new(value: impl Into<String>) -> Result<Self, ManifestError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 64
            || !value.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
            })
            || value.starts_with('-')
            || value.ends_with('-')
        {
            return Err(ManifestError::InvalidComponentId(value));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ComponentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentType {
    Replacement,
    Enhancement,
    Diagnostic,
}

/// The presentation icon a component asks for. This is a closed set so an
/// untrusted manifest cannot make a presentation layer load arbitrary assets,
/// and so a missing value stays visibly generic instead of being guessed from
/// the component ID.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentIcon {
    Manager,
    Monitor,
    Files,
    Launcher,
    Touchpad,
    #[default]
    Generic,
}

/// How far a session must be interrupted before a component change takes
/// effect. A manifest that omits this stays undeclared; the manager must not
/// invent a scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartScope {
    None,
    Application,
    Logout,
    Reboot,
}

/// The longest summary a component row can show without crowding out its
/// version, state, and action at the narrowest supported window width.
pub const MAX_SUMMARY_LENGTH: usize = 120;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentManifest {
    pub schema_version: u32,
    pub id: ComponentId,
    pub display_name: String,
    pub component_type: ComponentType,
    pub version: Version,
    /// One line describing what the component is for.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub icon: ComponentIcon,
    /// Declared restart or logout requirement. `None` means the manifest does
    /// not declare one.
    #[serde(default)]
    pub restart: Option<RestartScope>,
    pub targets: TargetMatrix,
    #[serde(default)]
    pub replaces: Vec<String>,
    #[serde(default)]
    pub enhances: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    #[serde(default)]
    pub conflicts: Vec<ComponentId>,
    pub artifacts: Vec<Artifact>,
    pub lifecycle: Lifecycle,
    #[serde(default)]
    pub health_checks: Vec<String>,
    #[serde(default)]
    pub benchmarks: Vec<BenchmarkDefinition>,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub release_notes: Vec<String>,
    /// The system integrations this component asks to own. Empty means the
    /// component takes part in no defaults at all, which is the only safe
    /// reading of a manifest that says nothing.
    #[serde(default)]
    pub default_integrations: Vec<DefaultIntegration>,
    /// The kernels, filesystems, and device transports the component's claims
    /// are made for. `None` means the manifest declares none, which is the
    /// right reading for every component that does not touch hardware.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_support: Option<HardwareSupport>,
    /// True for a component that is either installed or removed: turning it
    /// off would need the root privilege only its package's own scripts have
    /// (the boot splash, ADR 0048), so Better Manager offers Remove and no
    /// Turn off. A manager from before this field ignores it, as it ignores
    /// every unknown top-level key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove_to_turn_off: bool,
}

/// Where a hardware-facing component's promises hold.
///
/// A declaration, not a gate: nothing here is executed, and the manager does
/// not refuse an install on a kernel or a device outside it. It says which
/// kernels, filesystems, and transports the component's own claims (for
/// Better Storage, "Ready to unplug") are made for, so a person and a reviewer
/// can see the boundary without reading the source.
///
/// Values are lower-case tokens rather than a closed enum on purpose. The
/// remote catalog (ADR 0013) is read by every released manager, and a closed
/// set would make a manager refuse the whole manifest the day a later one
/// names a filesystem it has never heard of. A token names nothing that can be
/// loaded or run, so an unrecognized one is kept and shown as declared.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HardwareSupport {
    /// The oldest kernel release the component is built and tested for, as
    /// `major.minor`, such as `5.15`.
    pub minimum_kernel: String,
    /// Filesystem type names as the kernel and UDisks2 report them (`vfat`,
    /// `exfat`, `ntfs`, `ext4`).
    pub filesystems: Vec<String>,
    /// Device transports as UDisks2's `Drive.ConnectionBus` reports them
    /// (`usb`, `sdio`, `mmc`, `thunderbolt`, `ieee1394`).
    pub transports: Vec<String>,
}

impl HardwareSupport {
    /// `minimum_kernel` as `(major, minor)`, once validated.
    pub fn minimum_kernel_version(&self) -> Option<(u32, u32)> {
        let (major, minor) = self.minimum_kernel.split_once('.')?;
        let numeric = |part: &str| {
            (!part.is_empty() && part.len() <= 4 && part.chars().all(|c| c.is_ascii_digit()))
                .then(|| part.parse::<u32>().ok())
                .flatten()
        };
        Some((numeric(major)?, numeric(minor)?))
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if self.minimum_kernel_version().is_none() {
            return Err(ManifestError::InvalidHardwareSupport(format!(
                "minimum_kernel {:?} is not major.minor",
                self.minimum_kernel
            )));
        }
        for (field, values) in [
            ("filesystems", &self.filesystems),
            ("transports", &self.transports),
        ] {
            if values.is_empty() {
                return Err(ManifestError::InvalidHardwareSupport(format!(
                    "{field} is empty"
                )));
            }
            let mut seen = HashSet::new();
            for value in values {
                let token = !value.is_empty()
                    && value.len() <= 32
                    && value.starts_with(|c: char| c.is_ascii_lowercase())
                    && value
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if !token {
                    return Err(ManifestError::InvalidHardwareSupport(format!(
                        "{field} entry {value:?} is not a lower-case token"
                    )));
                }
                if !seen.insert(value.as_str()) {
                    return Err(ManifestError::InvalidHardwareSupport(format!(
                        "{field} entry {value:?} is declared more than once"
                    )));
                }
            }
        }
        Ok(())
    }
}

impl ComponentManifest {
    pub fn parse_yaml(input: &str) -> Result<Self, ManifestError> {
        let manifest: Self = serde_yaml::from_str(input)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        ComponentId::new(self.id.0.clone())?;
        if self.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.display_name.trim().is_empty() {
            return Err(ManifestError::MissingField("display_name"));
        }
        if let Some(summary) = &self.summary {
            if summary.trim().is_empty() {
                return Err(ManifestError::MissingField("summary"));
            }
            if summary.chars().count() > MAX_SUMMARY_LENGTH {
                return Err(ManifestError::SummaryTooLong(summary.chars().count()));
            }
        }
        if self.targets.distributions.is_empty()
            || self.targets.releases.is_empty()
            || self.targets.architectures.is_empty()
        {
            return Err(ManifestError::MissingField("targets"));
        }
        if self.artifacts.is_empty() {
            return Err(ManifestError::InvalidArtifact);
        }

        let mut variants = HashSet::new();
        for artifact in &self.artifacts {
            if !self.targets.releases.contains(&artifact.release)
                || !self.targets.architectures.contains(&artifact.architecture)
            {
                return Err(ManifestError::UnsupportedArtifactVariant {
                    release: artifact.release.clone(),
                    architecture: artifact.architecture.clone(),
                });
            }
            if artifact.url.trim().is_empty()
                || !artifact.url.starts_with("https://")
                || artifact.sha256.len() != 64
                || !artifact
                    .sha256
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
                || artifact.release_asset.trim().is_empty()
                || artifact
                    .release_asset
                    .chars()
                    .any(|character| character == '/' || character == '\\')
            {
                return Err(ManifestError::InvalidArtifact);
            }
            let expected_asset = format!(
                "{}_{}_ubuntu-{}_{}.deb",
                self.id, self.version, artifact.release, artifact.architecture
            );
            if artifact.release_asset != expected_asset
                || !artifact.url.ends_with(&artifact.release_asset)
            {
                return Err(ManifestError::InvalidArtifact);
            }
            if !variants.insert((artifact.release.clone(), artifact.architecture.clone())) {
                return Err(ManifestError::DuplicateArtifactVariant {
                    release: artifact.release.clone(),
                    architecture: artifact.architecture.clone(),
                });
            }
            if artifact.download_size_bytes == Some(0) || artifact.required_disk_bytes == Some(0) {
                return Err(ManifestError::InvalidArtifactSize);
            }
            if artifact.companions.len() > MAX_COMPANIONS {
                return Err(ManifestError::InvalidArtifact);
            }
            let mut packages = vec![&self.id];
            for companion in &artifact.companions {
                let expected_asset = format!(
                    "{}_{}_ubuntu-{}_{}.deb",
                    companion.package, self.version, artifact.release, artifact.architecture
                );
                if packages.contains(&&companion.package)
                    || !companion.package.as_str().starts_with("better-")
                    || !companion.url.starts_with("https://")
                    || !companion.url.ends_with(&companion.release_asset)
                    || companion.release_asset != expected_asset
                    || companion.sha256.len() != 64
                    || !companion
                        .sha256
                        .chars()
                        .all(|character| character.is_ascii_hexdigit())
                {
                    return Err(ManifestError::InvalidArtifact);
                }
                if companion.download_size_bytes == Some(0) {
                    return Err(ManifestError::InvalidArtifactSize);
                }
                packages.push(&companion.package);
            }
        }

        for release in &self.targets.releases {
            for architecture in &self.targets.architectures {
                if !variants.contains(&(release.clone(), architecture.clone())) {
                    return Err(ManifestError::MissingArtifactVariant {
                        release: release.clone(),
                        architecture: architecture.clone(),
                    });
                }
            }
        }
        if self.lifecycle.install.trim().is_empty()
            || self.lifecycle.enable.trim().is_empty()
            || self.lifecycle.disable.trim().is_empty()
            || self.lifecycle.remove.trim().is_empty()
            || self.lifecycle.rollback.trim().is_empty()
        {
            return Err(ManifestError::MissingField("lifecycle"));
        }
        if self.conflicts.iter().any(|id| id == &self.id) {
            return Err(ManifestError::SelfConflict(self.id.clone()));
        }
        if self.release_notes.iter().any(|note| note.trim().is_empty()) {
            return Err(ManifestError::EmptyReleaseNote);
        }
        crate::defaults::validate_declarations(&self.default_integrations)?;
        if let Some(support) = &self.hardware_support {
            support.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TargetMatrix {
    pub distributions: Vec<String>,
    pub releases: Vec<String>,
    pub architectures: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Dependency {
    pub id: ComponentId,
    pub version: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub release: String,
    pub architecture: String,
    pub url: String,
    pub sha256: String,
    pub release_asset: String,
    /// Declared transfer size. `None` means the catalog does not declare one.
    #[serde(default)]
    pub download_size_bytes: Option<u64>,
    /// Declared installed size. `None` means the catalog does not declare one.
    #[serde(default)]
    pub required_disk_bytes: Option<u64>,
    #[serde(default)]
    pub signature: Option<String>,
    /// Packages installed in the same APT transaction as this one (ADR 0018):
    /// first-party packages the component's package recommends that no APT
    /// source carries, built from the same tree at the same version. Empty
    /// for every component but those that need one. A manager from before
    /// this field ignores it and installs the component's own package alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<CompanionArtifact>,
}

/// One package that travels with a component's own (ADR 0018).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CompanionArtifact {
    /// The Debian package name, which also names the release asset.
    pub package: ComponentId,
    pub url: String,
    pub sha256: String,
    pub release_asset: String,
    #[serde(default)]
    pub download_size_bytes: Option<u64>,
}

/// Most companions one artifact may carry, the same limit the daemon applies.
pub const MAX_COMPANIONS: usize = 4;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Lifecycle {
    pub install: String,
    pub enable: String,
    pub disable: String,
    pub remove: String,
    pub rollback: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkDefinition {
    pub name: String,
    pub workload: String,
    pub metric: String,
    pub minimum_improvement_percent: f64,
    pub maximum_regression_percent: f64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Permission {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("failed to parse manifest: {0}")]
    Parse(#[from] serde_yaml::Error),
    #[error("component id is invalid: {0}")]
    InvalidComponentId(String),
    #[error("manifest schema version {0} is unsupported")]
    UnsupportedSchemaVersion(u32),
    #[error("required field is missing or empty: {0}")]
    MissingField(&'static str),
    #[error("artifact URL or SHA-256 checksum is invalid")]
    InvalidArtifact,
    #[error("declared artifact size must be greater than zero")]
    InvalidArtifactSize,
    #[error("release notes must not contain an empty entry")]
    EmptyReleaseNote,
    #[error("summary is {0} characters and exceeds the {MAX_SUMMARY_LENGTH} character limit")]
    SummaryTooLong(usize),
    #[error("artifact variant {release}/{architecture} is not declared by targets")]
    UnsupportedArtifactVariant {
        release: String,
        architecture: String,
    },
    #[error("artifact variant {release}/{architecture} is declared more than once")]
    DuplicateArtifactVariant {
        release: String,
        architecture: String,
    },
    #[error("artifact variant {release}/{architecture} is missing")]
    MissingArtifactVariant {
        release: String,
        architecture: String,
    },
    #[error("component {0} conflicts with itself")]
    SelfConflict(ComponentId),
    #[error("duplicate component id: {0}")]
    DuplicateComponent(ComponentId),
    #[error("dependency {dependency} required by {component} is missing")]
    MissingDependency {
        component: ComponentId,
        dependency: ComponentId,
    },
    #[error("dependency cycle detected: {0:?}")]
    DependencyCycle(Vec<ComponentId>),
    #[error("hardware_support is invalid: {0}")]
    InvalidHardwareSupport(String),
    #[error("default integration id is invalid: {0}")]
    InvalidIntegrationId(String),
    #[error("default integration {0} is declared more than once")]
    DuplicateIntegration(IntegrationId),
    #[error("default integration is missing a required field: {0}")]
    MissingIntegrationField(&'static str),
    #[error("default integration {integration} declares an invalid target key: {key}")]
    InvalidIntegrationTargetKey { integration: String, key: String },
    #[error("default integration {integration} declares a value that a {kind:?} cannot carry")]
    IntegrationValueMismatch {
        integration: String,
        kind: IntegrationKind,
    },
    #[error("default integration {integration} names {adapter:?}, which cannot serve a {kind:?}")]
    IntegrationAdapterMismatch {
        integration: String,
        adapter: AdapterId,
        kind: IntegrationKind,
    },
    #[error("default integration {integration} names read-only {adapter:?} as its apply adapter")]
    ReadOnlyApplyAdapter {
        integration: String,
        adapter: AdapterId,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentCatalog {
    manifests: HashMap<ComponentId, ComponentManifest>,
}

impl ComponentCatalog {
    pub fn from_manifests(
        manifests: impl IntoIterator<Item = ComponentManifest>,
    ) -> Result<Self, ManifestError> {
        let mut catalog = Self::default();
        for manifest in manifests {
            manifest.validate()?;
            if catalog.manifests.contains_key(&manifest.id) {
                return Err(ManifestError::DuplicateComponent(manifest.id.clone()));
            }
            catalog.manifests.insert(manifest.id.clone(), manifest);
        }
        catalog.validate_graph()?;
        Ok(catalog)
    }

    pub fn manifests(&self) -> impl Iterator<Item = &ComponentManifest> {
        self.manifests.values()
    }

    pub fn get(&self, id: &ComponentId) -> Option<&ComponentManifest> {
        self.manifests.get(id)
    }

    fn validate_graph(&self) -> Result<(), ManifestError> {
        // A companion rides along with root's authority under another
        // component's plan, so it can never be a component of its own: that
        // would let one plan change a component without a step for it.
        for manifest in self.manifests.values() {
            for artifact in &manifest.artifacts {
                if artifact
                    .companions
                    .iter()
                    .any(|companion| self.manifests.contains_key(&companion.package))
                {
                    return Err(ManifestError::InvalidArtifact);
                }
            }
        }
        for manifest in self.manifests.values() {
            for dependency in &manifest.dependencies {
                if !self.manifests.contains_key(&dependency.id) {
                    return Err(ManifestError::MissingDependency {
                        component: manifest.id.clone(),
                        dependency: dependency.id.clone(),
                    });
                }
            }
        }

        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        for id in self.manifests.keys() {
            let mut path = Vec::new();
            self.visit(id, &mut visiting, &mut visited, &mut path)?;
        }
        Ok(())
    }

    fn visit(
        &self,
        id: &ComponentId,
        visiting: &mut HashSet<ComponentId>,
        visited: &mut HashSet<ComponentId>,
        path: &mut Vec<ComponentId>,
    ) -> Result<(), ManifestError> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.clone()) {
            let cycle_start = path.iter().position(|item| item == id).unwrap_or(0);
            return Err(ManifestError::DependencyCycle(path[cycle_start..].to_vec()));
        }
        path.push(id.clone());
        if let Some(manifest) = self.manifests.get(id) {
            for dependency in &manifest.dependencies {
                self.visit(&dependency.id, visiting, visited, path)?;
            }
        }
        path.pop();
        visiting.remove(id);
        visited.insert(id.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_companion(asset: &str, package: &str) -> String {
        yaml("better-manager", None, None).replace(
            "    release_asset: better-manager_1.0.0_ubuntu-24.04_amd64.deb\n",
            &format!(
                "    release_asset: better-manager_1.0.0_ubuntu-24.04_amd64.deb\n    companions:\n      - package: {package}\n        url: https://example.com/{asset}\n        sha256: {hash}\n        release_asset: {asset}\n",
                hash = "b".repeat(64)
            ),
        )
    }

    /// ADR 0018: a companion is a first-party package built from the same
    /// tree, named like the component's own asset, at the same version.
    #[test]
    fn a_companion_artifact_is_named_and_versioned_like_its_component() {
        let manifest = ComponentManifest::parse_yaml(&with_companion(
            "better-shell-adapter_1.0.0_ubuntu-24.04_amd64.deb",
            "better-shell-adapter",
        ))
        .unwrap();
        assert_eq!(manifest.artifacts[0].companions.len(), 1);
        assert_eq!(
            manifest.artifacts[0].companions[0].package.as_str(),
            "better-shell-adapter"
        );
        for (asset, package) in [
            // Another version.
            (
                "better-shell-adapter_0.9.0_ubuntu-24.04_amd64.deb",
                "better-shell-adapter",
            ),
            // Not a Better OS package.
            ("gnome-shell_1.0.0_ubuntu-24.04_amd64.deb", "gnome-shell"),
            // The component itself.
            (
                "better-manager_1.0.0_ubuntu-24.04_amd64.deb",
                "better-manager",
            ),
        ] {
            assert!(
                ComponentManifest::parse_yaml(&with_companion(asset, package)).is_err(),
                "{package} {asset}"
            );
        }
        // Without the field, nothing changes.
        let plain = ComponentManifest::parse_yaml(&yaml("better-manager", None, None)).unwrap();
        assert!(plain.artifacts[0].companions.is_empty());

        // A companion that is a component of the catalog is refused there.
        let carries_monitor = ComponentManifest::parse_yaml(&with_companion(
            "better-monitor_1.0.0_ubuntu-24.04_amd64.deb",
            "better-monitor",
        ))
        .unwrap();
        let monitor = ComponentManifest::parse_yaml(&yaml("better-monitor", None, None)).unwrap();
        assert!(matches!(
            ComponentCatalog::from_manifests(vec![carries_monitor.clone(), monitor]),
            Err(ManifestError::InvalidArtifact)
        ));
        assert!(ComponentCatalog::from_manifests(vec![carries_monitor]).is_ok());
    }

    fn yaml(id: &str, dependency: Option<&str>, conflict: Option<&str>) -> String {
        let dependency = dependency
            .map(|value| format!("\n  - id: {value}\n    version: '>=1.0.0'"))
            .unwrap_or_default();
        let conflict = conflict
            .map(|value| format!("\n  - {value}"))
            .unwrap_or_default();
        format!(
            "schema_version: 2\nid: {id}\ndisplay_name: {id}\ncomponent_type: diagnostic\nversion: 1.0.0\ntargets:\n  distributions: [ubuntu]\n  releases: [24.04]\n  architectures: [amd64]\nartifacts:\n  - release: \"24.04\"\n    architecture: amd64\n    url: https://example.com/{id}_1.0.0_ubuntu-24.04_amd64.deb\n    sha256: {hash}\n    release_asset: {id}_1.0.0_ubuntu-24.04_amd64.deb\nlifecycle:\n  install: plan-install\n  enable: plan-enable\n  disable: plan-disable\n  remove: plan-remove\n  rollback: plan-rollback\ndependencies:{dependency}\nconflicts:{conflict}\n",
            hash = "a".repeat(64),
        )
    }

    #[test]
    fn parses_valid_manifest() {
        let manifest = ComponentManifest::parse_yaml(&yaml("better-monitor", None, None)).unwrap();
        assert_eq!(manifest.id.as_str(), "better-monitor");
        assert_eq!(manifest.artifacts[0].release, "24.04");
        assert_eq!(manifest.artifacts[0].architecture, "amd64");
    }

    #[test]
    fn rejects_missing_required_fields() {
        let input = yaml("better-monitor", None, None)
            .replace("display_name: better-monitor", "display_name: ''");
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::MissingField("display_name"))
        ));
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let input =
            yaml("better-monitor", None, None).replace("schema_version: 2", "schema_version: 3");
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::UnsupportedSchemaVersion(3))
        ));
    }

    #[test]
    fn rejects_missing_artifact_variant() {
        let input = yaml("better-monitor", None, None)
            .replace("releases: [24.04]", "releases: [22.04, 24.04]");
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::MissingArtifactVariant { .. })
        ));
    }

    #[test]
    fn rejects_duplicate_artifact_variant() {
        let input = yaml("better-monitor", None, None).replace(
            "lifecycle:",
            "  - release: \"24.04\"\n    architecture: amd64\n    url: https://example.com/better-monitor_1.0.0_ubuntu-24.04_amd64.deb\n    sha256: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n    release_asset: better-monitor_1.0.0_ubuntu-24.04_amd64.deb\nlifecycle:",
        );
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::DuplicateArtifactVariant { .. })
        ));
    }

    #[test]
    fn rejects_artifact_variant_outside_target_matrix() {
        let input =
            yaml("better-monitor", None, None).replace("release: \"24.04\"", "release: \"22.04\"");
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::UnsupportedArtifactVariant { .. })
        ));
    }

    #[test]
    fn rejects_non_hex_artifact_checksums() {
        let input = yaml("better-monitor", None, None).replace(&"a".repeat(64), &"g".repeat(64));
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::InvalidArtifact)
        ));
    }

    #[test]
    fn rejects_mismatched_release_asset_name() {
        let input = yaml("better-monitor", None, None).replace(
            "release_asset: better-monitor_1.0.0_ubuntu-24.04_amd64.deb",
            "release_asset: wrong-name.deb",
        );
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::InvalidArtifact)
        ));
    }

    #[test]
    fn rejects_invalid_component_ids_from_deserialization() {
        let input = yaml("Better Monitor", None, None);
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::InvalidComponentId(_))
        ));
    }

    #[test]
    fn parses_optional_release_and_disk_metadata() {
        let input = yaml("better-monitor", None, None).replace(
            "    sha256:",
            "    download_size_bytes: 1024\n    required_disk_bytes: 2048\n    sha256:",
        ) + "release_notes:\n  - Initial mock release\n";
        let manifest = ComponentManifest::parse_yaml(&input).unwrap();

        assert_eq!(manifest.artifacts[0].download_size_bytes, Some(1024));
        assert_eq!(manifest.artifacts[0].required_disk_bytes, Some(2048));
        assert_eq!(
            manifest.release_notes,
            vec!["Initial mock release".to_string()]
        );
    }

    #[test]
    fn rejects_zero_declared_artifact_size() {
        let input = yaml("better-monitor", None, None)
            .replace("    sha256:", "    download_size_bytes: 0\n    sha256:");
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::InvalidArtifactSize)
        ));
    }

    #[test]
    fn defaults_presentation_and_restart_metadata_when_undeclared() {
        let manifest = ComponentManifest::parse_yaml(&yaml("better-monitor", None, None)).unwrap();

        assert_eq!(manifest.summary, None);
        assert_eq!(manifest.icon, ComponentIcon::Generic);
        assert_eq!(manifest.restart, None);
    }

    #[test]
    fn parses_declared_presentation_and_restart_metadata() {
        let input = yaml("better-monitor", None, None)
            + "summary: Low-cost desktop observation\nicon: monitor\nrestart: logout\n";
        let manifest = ComponentManifest::parse_yaml(&input).unwrap();

        assert_eq!(
            manifest.summary.as_deref(),
            Some("Low-cost desktop observation")
        );
        assert_eq!(manifest.icon, ComponentIcon::Monitor);
        assert_eq!(manifest.restart, Some(RestartScope::Logout));
    }

    #[test]
    fn rejects_an_empty_summary() {
        let input = yaml("better-monitor", None, None) + "summary: '   '\n";
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::MissingField("summary"))
        ));
    }

    #[test]
    fn rejects_a_summary_longer_than_the_row_budget() {
        let input =
            yaml("better-monitor", None, None) + &format!("summary: '{}'\n", "n".repeat(121));
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::SummaryTooLong(121))
        ));
    }

    #[test]
    fn rejects_an_unknown_icon_key() {
        let input = yaml("better-monitor", None, None) + "icon: spreadsheet\n";
        assert!(matches!(
            ComponentManifest::parse_yaml(&input),
            Err(ManifestError::Parse(_))
        ));
    }

    #[test]
    fn rejects_dependency_cycles() {
        let first = ComponentManifest::parse_yaml(&yaml("first", Some("second"), None)).unwrap();
        let second = ComponentManifest::parse_yaml(&yaml("second", Some("first"), None)).unwrap();
        assert!(matches!(
            ComponentCatalog::from_manifests([first, second]),
            Err(ManifestError::DependencyCycle(_))
        ));
    }

    #[test]
    fn rejects_conflicts_with_a_missing_dependency() {
        let first =
            ComponentManifest::parse_yaml(&yaml("first", Some("missing"), Some("second"))).unwrap();
        let second = ComponentManifest::parse_yaml(&yaml("second", None, None)).unwrap();
        assert!(matches!(
            ComponentCatalog::from_manifests([first, second]),
            Err(ManifestError::MissingDependency { .. })
        ));
    }

    fn with_hardware(block: &str) -> Result<ComponentManifest, ManifestError> {
        ComponentManifest::parse_yaml(&format!(
            "{}hardware_support:\n{block}",
            yaml("better-storage", None, None)
        ))
    }

    #[test]
    fn a_manifest_without_hardware_support_declares_none() {
        let manifest = ComponentManifest::parse_yaml(&yaml("better-monitor", None, None)).unwrap();
        assert_eq!(manifest.hardware_support, None);
    }

    #[test]
    fn hardware_support_parses_and_keeps_an_unrecognized_token() {
        let manifest = with_hardware(
            "  minimum_kernel: \"5.15\"\n  filesystems: [vfat, exfat, some-future-fs]\n  transports: [usb]\n",
        )
        .unwrap();
        let support = manifest.hardware_support.unwrap();
        assert_eq!(support.minimum_kernel_version(), Some((5, 15)));
        assert!(support.filesystems.contains(&"some-future-fs".to_string()));
    }

    #[test]
    fn hardware_support_rejects_a_malformed_kernel_empty_lists_duplicates_and_odd_tokens() {
        for block in [
            "  minimum_kernel: \"5\"\n  filesystems: [ext4]\n  transports: [usb]\n",
            "  minimum_kernel: \"5.x\"\n  filesystems: [ext4]\n  transports: [usb]\n",
            "  minimum_kernel: \"5.15\"\n  filesystems: []\n  transports: [usb]\n",
            "  minimum_kernel: \"5.15\"\n  filesystems: [ext4]\n  transports: []\n",
            "  minimum_kernel: \"5.15\"\n  filesystems: [ext4, ext4]\n  transports: [usb]\n",
            "  minimum_kernel: \"5.15\"\n  filesystems: [\"../ext4\"]\n  transports: [usb]\n",
            "  minimum_kernel: \"5.15\"\n  filesystems: [Ext4]\n  transports: [usb]\n",
        ] {
            assert!(
                matches!(
                    with_hardware(block),
                    Err(ManifestError::InvalidHardwareSupport(_))
                ),
                "accepted {block}"
            );
        }
    }

    /// The property every released manager relies on to read a manifest that
    /// carries `hardware_support`: the top level does not deny unknown keys,
    /// so a key a manager has never heard of is skipped, not refused. If this
    /// test ever fails, adding any top-level group breaks released managers.
    #[test]
    fn an_unknown_top_level_group_is_ignored_rather_than_refused() {
        let manifest = ComponentManifest::parse_yaml(&format!(
            "{}some_future_group:\n  anything: [1, 2]\n",
            yaml("better-monitor", None, None)
        ));
        assert!(manifest.is_ok());
    }

    #[test]
    fn hardware_support_survives_a_serialize_round_trip() {
        let manifest = with_hardware(
            "  minimum_kernel: \"5.15\"\n  filesystems: [ext4]\n  transports: [usb]\n",
        )
        .unwrap();
        let text = serde_yaml::to_string(&manifest).unwrap();
        assert_eq!(ComponentManifest::parse_yaml(&text).unwrap(), manifest);
    }

    #[test]
    fn remove_to_turn_off_defaults_to_false_and_round_trips() {
        let plain = ComponentManifest::parse_yaml(&yaml("better-monitor", None, None)).unwrap();
        assert!(!plain.remove_to_turn_off);
        assert!(
            !serde_yaml::to_string(&plain)
                .unwrap()
                .contains("remove_to_turn_off")
        );
        let marked = ComponentManifest::parse_yaml(&format!(
            "{}remove_to_turn_off: true\n",
            yaml("better-monitor", None, None)
        ))
        .unwrap();
        assert!(marked.remove_to_turn_off);
        let text = serde_yaml::to_string(&marked).unwrap();
        assert_eq!(ComponentManifest::parse_yaml(&text).unwrap(), marked);
    }
}
