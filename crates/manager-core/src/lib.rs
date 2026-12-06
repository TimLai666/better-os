//! Shared, non-privileged component lifecycle planning and execution control.
//!
//! Manifest lifecycle descriptors remain untrusted data. This crate never
//! interprets them as shell commands, package-manager invocations, or system
//! mutation. It plans transactions and advances the lifecycle state machine;
//! whether a stage was actually carried out on the host is decided by a driver
//! in [`exec`], never here.

pub mod catalog;
pub mod exec;
pub mod login_watch;
pub mod personal_data;
pub mod reconcile;
pub mod repair;

use better_core::{
    Artifact, ComponentCatalog, ComponentId, ComponentManifest, ComponentType, ManifestError,
    RestartScope,
};
pub use manager_platform::SystemProfile;
use manager_platform::dpkg::{PackageStateProbe, upstream_version};
use manager_platform::{PlatformError, SystemCapabilities};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Version 2 adds artifact identity to plan steps, component records, and
/// snapshots, which a real execution path needs in order to know what it is
/// installing and what it would restore.
pub const STATE_SCHEMA_VERSION: u32 = 2;

/// The catalog component this manager itself ships as.
///
/// The manager is installed from the same catalog it presents, so it is the one
/// component whose lifecycle it cannot carry out from the outside. Knowing which
/// row that is belongs here rather than in a presentation layer.
pub const SELF_COMPONENT_ID: &str = "better-manager";

/// Whether a component id names the manager itself.
pub fn is_self_component(id: &ComponentId) -> bool {
    id.as_str() == SELF_COMPONENT_ID
}

/// How the manager came to believe a component is installed.
///
/// This is not decoration. A record the manager wrote carries an artifact, a
/// restore snapshot, and health evidence; a record adopted from the dpkg
/// database carries none of those, and presenting the two as the same thing
/// would claim a history that does not exist.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallProvenance {
    /// A transaction this manager planned, reviewed, and carried out.
    #[default]
    Manager,
    /// Observed in the dpkg database. Something outside Better Manager — apt,
    /// the bootstrap installer, a hand-run `dpkg -i` — put it there.
    Dpkg,
}

/// Whether a transaction is a deterministic simulation or a real host change.
///
/// A mock transaction never leaves this crate; a real one is carried out by a
/// driver that talks to the privileged boundary. The distinction is persisted
/// so a state file cannot be reloaded with the wrong meaning.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    #[default]
    Mock,
    Real,
}

/// The artifact a step installs, carried far enough into execution that a
/// driver never has to re-derive it from the catalog.
///
/// `url` is absent for a restore, which reinstalls a version that is already
/// cached rather than fetching it again.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanArtifact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub sha256: String,
    pub release_asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_bytes: Option<u64>,
    /// Packages installed in the same APT transaction (ADR 0018), fetched
    /// and staged beside the step's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<PlanCompanion>,
}

/// One companion package of a step's artifact, carried like the artifact
/// itself: `url` is absent for a restore, which reinstalls cached bytes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanCompanion {
    pub package: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub sha256: String,
    pub release_asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseChannel {
    #[default]
    Stable,
    Preview,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredLocale {
    #[default]
    System,
    EnUs,
    ZhTw,
}

/// Better OS follows the desktop's appearance (ADR 0019): a manager that has
/// never been configured opens in the desktop's light or dark, and the other
/// two values are explicit choices.
///
/// A stored `dark` is kept. Every save has always written the field, so a
/// dark written as the old default cannot be told apart from a chosen one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredTheme {
    #[default]
    System,
    Light,
    Dark,
}

impl StoredTheme {
    /// In the order a picker lists them: the default first.
    pub const ALL: [StoredTheme; 3] = [StoredTheme::System, StoredTheme::Light, StoredTheme::Dark];
}

/// A theme this version cannot read is the default, rather than a reason to
/// set the whole state file aside as corrupt.
fn theme_or_default<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<StoredTheme, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Field {
        Known(StoredTheme),
        Unknown(serde::de::IgnoredAny),
    }
    Ok(match Field::deserialize(deserializer)? {
        Field::Known(theme) => theme,
        Field::Unknown(_) => StoredTheme::default(),
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentFilterPreference {
    #[default]
    All,
    Installed,
    Updates,
    Disabled,
    NeedsAttention,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManagerSettings {
    pub release_channel: ReleaseChannel,
    pub locale: StoredLocale,
    /// Older state files predate the theme choice and follow the desktop.
    #[serde(default, deserialize_with = "theme_or_default")]
    pub theme: StoredTheme,
    pub check_updates: bool,
    pub auto_download: bool,
    pub diagnostic_logs: bool,
    pub onboarding_complete: bool,
    pub component_filter: ComponentFilterPreference,
}

impl Default for ManagerSettings {
    fn default() -> Self {
        Self {
            release_channel: ReleaseChannel::Stable,
            locale: StoredLocale::System,
            theme: StoredTheme::System,
            check_updates: true,
            auto_download: false,
            diagnostic_logs: true,
            onboarding_complete: false,
            component_filter: ComponentFilterPreference::All,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesiredOperation {
    Install,
    Update,
    Enable,
    Disable,
    Verify,
    Restore,
    Remove,
    /// Installs the companion packages (ADR 0018, ADR 0028) an installed
    /// component is missing, at the component's own installed version. The
    /// component's own package is handed over again and is unchanged.
    AddCompanions,
}

impl DesiredOperation {
    pub fn mutates_component(self) -> bool {
        !matches!(self, Self::Verify)
    }

    /// Whether the operation needs a package artifact to act on. Enabling,
    /// disabling, verifying, and removing all work from what is already
    /// installed.
    pub fn uses_artifact(self) -> bool {
        matches!(
            self,
            Self::Install | Self::Update | Self::Restore | Self::AddCompanions
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStage {
    Downloading,
    Installing,
    ApplyingSettings,
    CheckingHealth,
}

impl OperationStage {
    pub const ALL: [Self; 4] = [
        Self::Downloading,
        Self::Installing,
        Self::ApplyingSettings,
        Self::CheckingHealth,
    ];

    fn next(self) -> Option<Self> {
        match self {
            Self::Downloading => Some(Self::Installing),
            Self::Installing => Some(Self::ApplyingSettings),
            Self::ApplyingSettings => Some(Self::CheckingHealth),
            Self::CheckingHealth => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentStatus {
    Available,
    Downloading,
    ReadyToInstall,
    Installing,
    Verifying,
    Healthy,
    UpdateAvailable,
    Disabled,
    Incompatible,
    Degraded,
    Failed,
    RestoreAvailable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    #[default]
    Healthy,
    Degraded,
    Failed,
}

/// How far a session must be interrupted before a planned change takes effect.
/// A manifest that declares nothing stays `NotDeclared`; the manager must not
/// downgrade an undeclared component to "no restart needed".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartRequirement {
    #[default]
    NotDeclared,
    NotRequired,
    RestartApplication,
    LogOut,
    Reboot,
}

impl From<Option<RestartScope>> for RestartRequirement {
    fn from(scope: Option<RestartScope>) -> Self {
        match scope {
            None => Self::NotDeclared,
            Some(RestartScope::None) => Self::NotRequired,
            Some(RestartScope::Application) => Self::RestartApplication,
            Some(RestartScope::Logout) => Self::LogOut,
            Some(RestartScope::Reboot) => Self::Reboot,
        }
    }
}

impl RestartRequirement {
    /// Whether the user has to interrupt something before the change applies.
    pub fn interrupts_session(self) -> bool {
        matches!(self, Self::RestartApplication | Self::LogOut | Self::Reboot)
    }

    /// The requirement a whole transaction inherits, which is the widest
    /// interruption any of its steps declares.
    pub fn widest(steps: impl IntoIterator<Item = Self>) -> Self {
        steps
            .into_iter()
            .max_by_key(|requirement| match requirement {
                Self::NotRequired => 0,
                Self::NotDeclared => 1,
                Self::RestartApplication => 2,
                Self::LogOut => 3,
                Self::Reboot => 4,
            })
            .unwrap_or(Self::NotDeclared)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskSpaceCheck {
    NotRequired,
    #[default]
    NotDeclared,
    Sufficient {
        required_bytes: u64,
        available_bytes: u64,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryStatus {
    Restored,
    PartiallyRestored,
    ManualRecoveryRequired,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FailureRecord {
    pub component: ComponentId,
    pub stage: OperationStage,
    /// A stable machine key. Presentation layers own the localized wording.
    pub evidence: String,
    /// Context a driver observed, such as the tail of a failed command. It is
    /// diagnostic only: nothing branches on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub recovery: Option<RecoveryStatus>,
}

impl FailureRecord {
    /// The stable key and the machine detail, however the two were recorded.
    ///
    /// The privileged service reports one string shaped `key:detail`
    /// (`daemon.error.plan_rejected:plan targets release 24.04 but this host is
    /// 18`). Older records kept it whole, which meant a presentation layer
    /// matched the key prefix, printed a generic sentence, and dropped the only
    /// part that said what was actually wrong. Reading it apart here keeps
    /// those records usable without rewriting them.
    pub fn evidence_parts(&self) -> (&str, Option<&str>) {
        if let Some(detail) = self.detail.as_deref() {
            return (self.evidence.as_str(), Some(detail));
        }
        match self.evidence.split_once(':') {
            Some((key, detail)) if !detail.trim().is_empty() => (key, Some(detail)),
            _ => (self.evidence.as_str(), None),
        }
    }
}

/// What a component looked like before a transaction touched it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComponentSnapshot {
    pub installed_version: Option<String>,
    pub enabled: bool,
    pub health: HealthState,
    /// The artifact that produced `installed_version`. Without it a restore has
    /// a version to name but nothing to reinstall, which a real transaction
    /// must refuse rather than pretend to satisfy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<PlanArtifact>,
}

impl ComponentSnapshot {
    fn from_record(record: Option<&ComponentRecord>) -> Self {
        match record {
            Some(record) => Self {
                installed_version: record.installed_version.clone(),
                enabled: record.enabled,
                health: record.health,
                artifact: record.installed_artifact.clone(),
            },
            None => Self {
                installed_version: None,
                enabled: false,
                health: HealthState::Healthy,
                artifact: None,
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComponentRecord {
    pub installed_version: Option<String>,
    pub enabled: bool,
    pub health: HealthState,
    /// The artifact that produced `installed_version`, when the install was
    /// recorded by a version of the manager that tracked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_artifact: Option<PlanArtifact>,
    /// Who installed what `installed_version` names. Older state files predate
    /// the distinction and load as manager-installed, which is what they were.
    #[serde(default)]
    pub provenance: InstallProvenance,
    pub restore_snapshot: Option<ComponentSnapshot>,
    pub failure: Option<FailureRecord>,
    pub recovery: Option<RecoveryStatus>,
    /// Set when the host and this record disagree. Reported, never silently
    /// resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<DriftKind>,
}

impl Default for ComponentRecord {
    fn default() -> Self {
        Self {
            installed_version: None,
            enabled: false,
            health: HealthState::Healthy,
            installed_artifact: None,
            provenance: InstallProvenance::Manager,
            restore_snapshot: None,
            failure: None,
            recovery: None,
            drift: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Information,
    Success,
    Warning,
    Failure,
    RecoverySuccess,
    RecoveryPartial,
    ManualRecovery,
}

impl ActivityKind {
    pub fn is_recovery_success(self) -> bool {
        matches!(self, Self::RecoverySuccess)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActivityRecord {
    pub sequence: u64,
    pub kind: ActivityKind,
    pub component: Option<ComponentId>,
    pub operation: Option<DesiredOperation>,
    pub stage: Option<OperationStage>,
    pub evidence: Option<String>,
    /// When the entry was recorded, in seconds since the Unix epoch. Entries
    /// written before this field existed have none, and an older manager
    /// reading a newer file ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at_unix_seconds: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub component: ComponentId,
    pub operation: DesiredOperation,
    pub before_version: Option<String>,
    pub after_version: Option<String>,
    pub dependencies: Vec<ComponentId>,
    pub conflicts: Vec<ComponentId>,
    /// Third-party software this component takes over from, as declared by the
    /// manifest. Reviewers need this before approving a replacement.
    #[serde(default)]
    pub replaces: Vec<String>,
    /// Third-party software this component augments without displacing.
    #[serde(default)]
    pub enhances: Vec<String>,
    pub paths: Vec<String>,
    pub restart_requirement: RestartRequirement,
    /// The artifact this step acts on, for the operations that act on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<PlanArtifact>,
    pub estimated_download_bytes: Option<u64>,
    #[serde(default)]
    pub required_disk_bytes: Option<u64>,
    #[serde(default)]
    pub release_notes: Vec<String>,
    pub rollback_available: bool,
    /// Whether this step leaves the component enabled, and therefore has to
    /// leave its systemd user units enabled and running. It is decided once,
    /// where the step is planned, so a driver never re-derives it from a record
    /// the step is about to change. A plan persisted by a version that predates
    /// the field reads as `false`, which manages no units rather than guessing
    /// at them.
    #[serde(default)]
    pub leaves_enabled: bool,
    /// The companion packages a Verify step checks beside the component's
    /// own: an installed component missing one is not healthy (ADR 0028).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verify_companions: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TransactionPlan {
    /// The state revision when the user reviewed this plan. Beginning a plan
    /// rejects it if the durable state has since changed.
    state_revision: u64,
    steps: Vec<PlanStep>,
    dry_run: bool,
    roots: Vec<ComponentId>,
    #[serde(default)]
    disk_space: DiskSpaceCheck,
}

impl TransactionPlan {
    pub fn state_revision(&self) -> u64 {
        self.state_revision
    }

    pub fn steps(&self) -> &[PlanStep] {
        &self.steps
    }

    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// Whether carrying this plan out would change the host.
    pub fn execution_mode(&self) -> ExecutionMode {
        if self.dry_run {
            ExecutionMode::Mock
        } else {
            ExecutionMode::Real
        }
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn roots(&self) -> &[ComponentId] {
        &self.roots
    }

    pub fn disk_space(&self) -> DiskSpaceCheck {
        self.disk_space
    }

    /// The interruption the whole transaction inherits from its steps.
    pub fn restart_requirement(&self) -> RestartRequirement {
        RestartRequirement::widest(self.steps.iter().map(|step| step.restart_requirement))
    }

    /// Third-party software this transaction takes over from, deduplicated
    /// across steps.
    pub fn replaces(&self) -> Vec<String> {
        Self::collect(self.steps.iter().flat_map(|step| step.replaces.iter()))
    }

    /// Third-party software this transaction augments, deduplicated across
    /// steps.
    pub fn enhances(&self) -> Vec<String> {
        Self::collect(self.steps.iter().flat_map(|step| step.enhances.iter()))
    }

    fn collect<'a>(values: impl Iterator<Item = &'a String>) -> Vec<String> {
        values
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActiveOperation {
    pub plan: TransactionPlan,
    pub stage: OperationStage,
    pub snapshots: BTreeMap<ComponentId, Option<ComponentRecord>>,
}

impl ActiveOperation {
    /// Whether this transaction is putting a component back, which is the only
    /// case where a partial or failed recovery is a meaningful outcome.
    fn restores(&self) -> bool {
        self.plan
            .steps
            .last()
            .is_some_and(|step| matches!(step.operation, DesiredOperation::Restore))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManagerState {
    pub schema_version: u32,
    pub revision: u64,
    #[serde(default)]
    pub components: BTreeMap<ComponentId, ComponentRecord>,
    #[serde(default)]
    pub activity: Vec<ActivityRecord>,
    #[serde(default)]
    pub settings: ManagerSettings,
    #[serde(default)]
    pub active_operation: Option<ActiveOperation>,
}

impl Default for ManagerState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            revision: 0,
            components: BTreeMap::new(),
            activity: Vec::new(),
            settings: ManagerSettings::default(),
            active_operation: None,
        }
    }
}

impl ManagerState {
    /// Whether `package` is installed, by Better Manager's record or by dpkg:
    /// a package apt installed outside Better Manager is installed too.
    /// `None` when the record says no and dpkg cannot be read, so a caller
    /// acting on the answer can wait rather than guess.
    pub fn installed_by_record_or_dpkg(
        &self,
        package: &str,
        packages: &dyn manager_platform::dpkg::PackageStateProbe,
    ) -> Option<bool> {
        if self.is_installed(package) {
            return Some(true);
        }
        packages
            .installed_version(package)
            .ok()
            .map(|version| version.is_some())
    }

    /// Whether the record has this component installed.
    pub fn is_installed(&self, component: &str) -> bool {
        self.components
            .iter()
            .any(|(id, record)| id.as_str() == component && record.installed_version.is_some())
    }

    pub fn validate(&self) -> Result<(), StateValidationError> {
        if self.schema_version != STATE_SCHEMA_VERSION {
            return Err(StateValidationError::UnsupportedSchemaVersion(
                self.schema_version,
            ));
        }
        for (id, record) in &self.components {
            validate_component_id(id)?;
            validate_component_record(id, record)?;
        }
        for (offset, activity) in self.activity.iter().enumerate() {
            let expected = offset as u64 + 1;
            if activity.sequence != expected {
                return Err(StateValidationError::InvalidActivitySequence {
                    expected,
                    actual: activity.sequence,
                });
            }
            if let Some(component) = &activity.component {
                validate_component_id(component)?;
            }
        }
        if let Some(active) = &self.active_operation {
            if active.plan.steps.is_empty() {
                return Err(StateValidationError::InvalidActivePlan(
                    "active plan has no steps".to_string(),
                ));
            }
            if active.plan.state_revision > self.revision {
                return Err(StateValidationError::InvalidActivePlan(
                    "active plan revision is newer than state".to_string(),
                ));
            }
            // A real plan is now allowed, but only if it carries what a real
            // execution needs. A step that would install something without
            // naming the artifact it installs cannot be resumed or audited, so
            // it is not a valid thing to have persisted.
            if !active.plan.dry_run {
                for step in &active.plan.steps {
                    if !step.operation.uses_artifact() {
                        continue;
                    }
                    let Some(artifact) = &step.artifact else {
                        return Err(StateValidationError::InvalidActivePlan(format!(
                            "real plan step for {} has no artifact",
                            step.component
                        )));
                    };
                    if !is_sha256(&artifact.sha256) {
                        return Err(StateValidationError::InvalidActivePlan(format!(
                            "real plan step for {} has an invalid checksum",
                            step.component
                        )));
                    }
                }
            }
            if active.plan.roots.is_empty()
                || active
                    .plan
                    .roots
                    .iter()
                    .any(|root| !active.plan.steps.iter().any(|step| &step.component == root))
            {
                return Err(StateValidationError::InvalidActivePlan(
                    "active plan roots do not match its steps".to_string(),
                ));
            }
            let mut seen_roots = BTreeSet::new();
            if active
                .plan
                .roots
                .iter()
                .any(|root| !seen_roots.insert(root.clone()))
            {
                return Err(StateValidationError::InvalidActivePlan(
                    "active plan contains a duplicate root".to_string(),
                ));
            }
            let mut seen_steps = BTreeSet::new();
            for step in &active.plan.steps {
                validate_component_id(&step.component)?;
                if !seen_steps.insert(step.component.clone()) {
                    return Err(StateValidationError::InvalidActivePlan(
                        "active plan contains a duplicate component".to_string(),
                    ));
                }
                validate_optional_version(&step.component, step.before_version.as_deref())?;
                validate_optional_version(&step.component, step.after_version.as_deref())?;
                for dependency in &step.dependencies {
                    validate_component_id(dependency)?;
                }
                for conflict in &step.conflicts {
                    validate_component_id(conflict)?;
                }
                if !active.snapshots.contains_key(&step.component) {
                    return Err(StateValidationError::InvalidActivePlan(
                        "active plan is missing a component snapshot".to_string(),
                    ));
                }
            }
            for (id, snapshot) in &active.snapshots {
                validate_component_id(id)?;
                if let Some(snapshot) = snapshot {
                    validate_component_record(id, snapshot)?;
                }
            }
        }
        Ok(())
    }

    pub fn component(&self, id: &ComponentId) -> Option<&ComponentRecord> {
        self.components.get(id)
    }

    pub fn set_installed(&mut self, id: ComponentId, version: impl Into<String>, enabled: bool) {
        self.components.insert(
            id,
            ComponentRecord {
                installed_version: Some(version.into()),
                enabled,
                health: HealthState::Healthy,
                installed_artifact: None,
                provenance: InstallProvenance::Manager,
                restore_snapshot: None,
                failure: None,
                recovery: None,
                drift: None,
            },
        );
        self.bump_revision();
    }

    pub fn clear_activity(&mut self) {
        self.activity.clear();
        self.bump_revision();
    }

    pub fn update_settings(&mut self, settings: ManagerSettings) {
        self.settings = settings;
        self.bump_revision();
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn record(
        &mut self,
        kind: ActivityKind,
        component: Option<ComponentId>,
        operation: Option<DesiredOperation>,
        stage: Option<OperationStage>,
        evidence: Option<String>,
    ) {
        self.activity.push(ActivityRecord {
            sequence: self.activity.len() as u64 + 1,
            kind,
            component,
            operation,
            stage,
            evidence,
            recorded_at_unix_seconds: Some(catalog::now_unix_seconds()),
        });
    }
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|character| character.is_ascii_hexdigit() && !character.is_uppercase())
}

fn validate_component_id(id: &ComponentId) -> Result<(), StateValidationError> {
    ComponentId::new(id.as_str())
        .map_err(|_| StateValidationError::InvalidComponentId(id.to_string()))?;
    Ok(())
}

fn validate_optional_version(
    component: &ComponentId,
    version: Option<&str>,
) -> Result<(), StateValidationError> {
    if let Some(version) = version {
        Version::parse(version).map_err(|_| StateValidationError::InvalidVersion {
            component: component.clone(),
            version: version.to_string(),
        })?;
    }
    Ok(())
}

fn validate_component_record(
    id: &ComponentId,
    record: &ComponentRecord,
) -> Result<(), StateValidationError> {
    validate_optional_version(id, record.installed_version.as_deref())?;
    if let Some(snapshot) = &record.restore_snapshot {
        validate_optional_version(id, snapshot.installed_version.as_deref())?;
    }
    if let Some(failure) = &record.failure {
        validate_component_id(&failure.component)?;
        if failure.component != *id {
            return Err(StateValidationError::InvalidActivePlan(
                "component failure is attached to a different component".to_string(),
            ));
        }
    }
    Ok(())
}

/// A scripted result used to drive the deterministic mock lifecycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MockOutcome {
    Succeed,
    FailAt(OperationStage),
    RestorePartially,
    RestoreRequiresManualRecovery,
}

/// Why a stage failed.
///
/// The key is stable and machine-readable so presentation layers can localize
/// it; the detail is whatever the driver saw and is never branched on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FailureEvidence {
    pub key: String,
    pub detail: Option<String>,
}

impl FailureEvidence {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            detail: None,
        }
    }

    pub fn with_detail(key: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            detail: Some(detail.into()),
        }
    }
}

/// How the host disagrees with what the manager recorded.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum DriftKind {
    /// The record says installed; dpkg has never heard of it.
    MissingOnHost,
    /// Both agree it is installed, at different versions.
    VersionMismatch { host: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DriftFinding {
    pub component: ComponentId,
    pub recorded: Option<String>,
    pub drift: DriftKind,
}

/// What one component's record and dpkg's answer add up to.
///
/// Every reconciliation decision is made here and nowhere else, so the line
/// between "the machine moved forward" and "these two disagree" is one closed
/// set of cases rather than a chain of conditions spread through the loop.
#[derive(Clone, Debug, Eq, PartialEq)]
enum HostComparison {
    /// Neither side has it. Left alone.
    Absent,
    /// Nothing is recorded and dpkg holds a version `semver` cannot parse.
    /// Left alone like `Absent`, and reported by the doctor (ticket 69).
    Unorderable { host: String },
    /// Both agree on the version.
    Agreed,
    /// Nothing is recorded and dpkg holds an orderable version: adopt it.
    Adoptable { host: String },
    /// Both orderable, and the host is ahead: the machine was upgraded from
    /// outside the manager, which is a supported thing to do.
    HostAhead { host: String },
    /// The host is behind, gone, or unorderable. Blocking.
    Drifted(DriftKind),
}

impl HostComparison {
    fn of(recorded: Option<&str>, host: Option<&str>) -> Self {
        match (recorded, host) {
            (None, None) => Self::Absent,
            (None, Some(host)) => match Version::parse(upstream_version(host)) {
                Ok(_) => Self::Adoptable {
                    host: upstream_version(host).to_string(),
                },
                Err(_) => Self::Unorderable {
                    host: host.to_string(),
                },
            },
            (Some(_), None) => Self::Drifted(DriftKind::MissingOnHost),
            (Some(recorded), Some(host)) => {
                if upstream_version(host) == upstream_version(recorded) {
                    return Self::Agreed;
                }
                match (
                    Version::parse(upstream_version(host)),
                    Version::parse(upstream_version(recorded)),
                ) {
                    (Ok(host_version), Ok(recorded_version)) if host_version > recorded_version => {
                        Self::HostAhead {
                            host: upstream_version(host).to_string(),
                        }
                    }
                    // A host behind the record, or a version on either side
                    // that cannot be ordered. Both are reported, never applied.
                    _ => Self::Drifted(DriftKind::VersionMismatch {
                        host: host.to_string(),
                    }),
                }
            }
        }
    }

    fn drift(&self) -> Option<DriftKind> {
        match self {
            Self::Drifted(kind) => Some(kind.clone()),
            _ => None,
        }
    }
}

/// Writes dpkg's answer into a record as the whole truth about the component.
///
/// One function for both the self-healing path and the requested one, so the
/// two cannot end up meaning different things by "adopt". Everything the
/// manager believed and the host cannot confirm is dropped: the artifact and
/// the restore snapshot name a version this machine no longer has, and the
/// failure and its recovery status describe an install that has since been
/// replaced. `enabled` survives, because dpkg has no opinion on it.
fn adopt_host_version(record: &mut ComponentRecord, host: Option<&str>) {
    match host {
        Some(version) => record.installed_version = Some(version.to_string()),
        None => {
            record.installed_version = None;
            record.enabled = false;
        }
    }
    record.installed_artifact = None;
    record.provenance = InstallProvenance::Dpkg;
    record.restore_snapshot = None;
    record.failure = None;
    record.recovery = None;
    record.health = HealthState::Healthy;
    record.drift = None;
}

/// What [`Manager::adopt_host_state`] did, so the caller can say it out loud.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostAdoption {
    pub component: ComponentId,
    /// What the record said before, if anything.
    pub recorded: Option<String>,
    /// What dpkg reports now. `None` means the host does not have the package.
    pub adopted: Option<String>,
    /// Whether the record actually moved. An adoption of a record that already
    /// agreed with the host writes nothing and logs nothing.
    pub changed: bool,
}

/// What actually happened during a stage.
///
/// This replaces the caller-supplied [`MockOutcome`] at the lifecycle boundary.
/// A driver reports what it observed; the state machine decides what that means
/// for the transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StageOutcome {
    Completed,
    Failed(FailureEvidence),
    /// A restore that put some, but not all, of the component back. Only
    /// meaningful at the health check of a restore.
    RestoredPartially,
    /// A restore that could not put the component back at all.
    RestoreRequiresManualRecovery,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OperationProgress {
    InProgress { stage: OperationStage },
    Finished { operation: DesiredOperation },
    Failed { failure: FailureRecord },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoctorCheckKind {
    Catalog,
    Compatibility,
    ComponentHealth,
    RestoreData,
    /// Whether the host still agrees with what was recorded.
    HostReconciliation,
    /// dpkg holds this component, nothing records it, and its version cannot
    /// be ordered, so the manager does not manage it (ticket 69).
    UnorderableHostVersion,
    /// An installed component's companion package (ADR 0018, ADR 0028) that
    /// dpkg does not have at the component's version. `package` names it and
    /// `host_version` is what dpkg has, if anything.
    CompanionMissing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoctorCheckStatus {
    Passed,
    Warning,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoctorCheck {
    pub kind: DoctorCheckKind,
    pub status: DoctorCheckStatus,
    pub component: Option<ComponentId>,
    /// The version exactly as dpkg reports it, for a check about one.
    pub host_version: Option<String>,
    /// The package a check is about when it is not the component's own: a
    /// companion.
    pub package: Option<String>,
}

/// One gap as a Doctor finding.
fn companion_finding(gap: &CompanionGap) -> DoctorCheck {
    DoctorCheck {
        kind: DoctorCheckKind::CompanionMissing,
        status: DoctorCheckStatus::Failed,
        component: Some(gap.component.clone()),
        host_version: gap.host_version.clone(),
        package: Some(gap.package.clone()),
    }
}

/// Adds the companion findings to a Doctor report: first, so the reason is
/// above what passed, and with the component's own health check failed,
/// because a component missing a companion is not healthy whatever its
/// record says (ticket 124).
pub fn merge_companion_findings(checks: &mut Vec<DoctorCheck>, gaps: &[CompanionGap]) {
    for check in checks.iter_mut() {
        if check.kind == DoctorCheckKind::ComponentHealth
            && gaps
                .iter()
                .any(|gap| Some(&gap.component) == check.component.as_ref())
        {
            check.status = DoctorCheckStatus::Failed;
        }
    }
    checks.splice(0..0, gaps.iter().map(companion_finding));
}

/// A companion package an installed component needs and dpkg does not have
/// at the component's version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompanionGap {
    pub component: ComponentId,
    pub package: String,
    /// The component's installed version, which the companion has to match.
    pub wanted_version: String,
    /// What dpkg has, `None` when the package is not installed.
    pub host_version: Option<String>,
}

#[derive(Debug, Error)]
pub enum StateValidationError {
    #[error("manager.state.unsupported_schema:{0}")]
    UnsupportedSchemaVersion(u32),
    #[error("manager.state.invalid_component_id:{0}")]
    InvalidComponentId(String),
    #[error("manager.state.invalid_version:{component}:{version}")]
    InvalidVersion {
        component: ComponentId,
        version: String,
    },
    #[error("manager.state.invalid_activity_sequence:{expected}:{actual}")]
    InvalidActivitySequence { expected: u64, actual: u64 },
    #[error("manager.state.invalid_active_plan:{0}")]
    InvalidActivePlan(String),
}

#[derive(Debug, Error)]
pub enum ManagerError {
    #[error("manager.error.invalid_state")]
    InvalidState(#[from] StateValidationError),
    #[error("manager.error.invalid_manifest")]
    Manifest(#[from] ManifestError),
    #[error("manager.error.unknown_component:{0}")]
    UnknownComponent(ComponentId),
    #[error("manager.error.already_installed:{0}")]
    AlreadyInstalled(ComponentId),
    #[error("manager.error.not_installed:{0}")]
    NotInstalled(ComponentId),
    #[error("manager.error.no_update_available:{0}")]
    NoUpdateAvailable(ComponentId),
    #[error("manager.error.already_enabled:{0}")]
    AlreadyEnabled(ComponentId),
    #[error("manager.error.already_disabled:{0}")]
    AlreadyDisabled(ComponentId),
    #[error("manager.error.no_restore_available:{0}")]
    NoRestoreAvailable(ComponentId),
    /// The component is not installed at the catalog's version, or its
    /// artifact carries no companion package.
    #[error("manager.error.no_companions_to_add:{0}")]
    NoCompanionsToAdd(ComponentId),
    /// The manager was asked to remove itself.
    #[error("manager.error.cannot_remove_self:{0}")]
    CannotRemoveSelf(ComponentId),
    /// The component is either installed or removed (its manifest says
    /// `remove_to_turn_off`): turning it off would need root, which only its
    /// package's own scripts have, so only Remove turns it off.
    #[error("manager.error.remove_to_turn_off:{0}")]
    RemoveToTurnOff(ComponentId),
    #[error("manager.error.incompatible:{component}")]
    Incompatible { component: ComponentId },
    #[error("manager.error.conflict:{component}:{conflict}")]
    Conflict {
        component: ComponentId,
        conflict: ComponentId,
    },
    #[error("manager.error.invalid_dependency_requirement:{component}:{dependency}:{requirement}")]
    InvalidDependencyRequirement {
        component: ComponentId,
        dependency: ComponentId,
        requirement: String,
    },
    #[error("manager.error.dependency_unavailable:{component}:{dependency}")]
    DependencyUnavailable {
        component: ComponentId,
        dependency: ComponentId,
    },
    #[error("manager.error.required_by:{component}:{dependent}")]
    RequiredBy {
        component: ComponentId,
        dependent: ComponentId,
    },
    #[error("manager.error.insufficient_disk_space:{required_bytes}:{available_bytes}")]
    InsufficientDiskSpace {
        required_bytes: u64,
        available_bytes: u64,
    },
    #[error("manager.error.disk_space_requirement_overflow")]
    DiskSpaceRequirementOverflow,
    #[error("manager.error.active_operation")]
    ActiveOperation,
    #[error("manager.error.stale_plan")]
    StalePlan,
    #[error("manager.error.empty_plan")]
    EmptyPlan,
    #[error("manager.error.no_active_operation")]
    NoActiveOperation,
    /// A real restore has a version to name but no cached artifact to reinstall.
    /// Planning refuses rather than promising a restore that cannot happen.
    #[error("manager.error.restore_artifact_missing:{0}")]
    RestoreArtifactMissing(ComponentId),
    /// A recovery outcome arrived at a stage where it has no meaning.
    #[error("manager.error.unexpected_stage_outcome:{stage:?}")]
    UnexpectedStageOutcome { stage: OperationStage },
    /// A real transaction is past the point where cancelling could put the host
    /// back the way it was.
    #[error("manager.error.not_cancelable:{stage:?}")]
    NotCancelable { stage: OperationStage },
    /// Progress could not be persisted. Continuing would leave the durable
    /// state describing a transaction that has already moved on.
    #[error("manager.error.state_not_saved:{0}")]
    StateNotSaved(String),
    /// The host could not be asked what it has installed.
    #[error("manager.error.host_unreadable:{0}")]
    HostUnreadable(ComponentId),
    /// The host and the record disagree about this component. Planning is
    /// blocked until that is resolved, rather than overwriting a state nobody
    /// reviewed.
    #[error("manager.error.host_drift:{0}")]
    HostDrift(ComponentId),
    /// dpkg holds a version string this crate cannot order. Adopting it would
    /// put the record into the one state reconciliation refuses to create.
    #[error("manager.error.host_version_unreadable:{0}")]
    HostVersionUnreadable(ComponentId),
}

/// The shared non-privileged planning and mock lifecycle API.
#[derive(Clone)]
pub struct Manager {
    catalog: ComponentCatalog,
    profile: SystemProfile,
}

impl Manager {
    pub fn new(catalog: ComponentCatalog, profile: SystemProfile) -> Self {
        Self { catalog, profile }
    }

    /// Builds a manager from whatever the platform reports about the host.
    /// The manager never probes the system itself; capability reporting is the
    /// platform crate's boundary.
    pub fn probe(
        catalog: ComponentCatalog,
        capabilities: &dyn SystemCapabilities,
    ) -> Result<Self, PlatformError> {
        Ok(Self::new(catalog, capabilities.profile()?))
    }

    /// The catalog this manager plans from. A caller that refreshes the
    /// catalog needs it as the base its downgrade guard compares against.
    pub fn catalog(&self) -> &ComponentCatalog {
        &self.catalog
    }

    pub fn manifests(&self) -> impl Iterator<Item = &ComponentManifest> {
        let mut manifests = self.catalog.manifests().collect::<Vec<_>>();
        manifests.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        manifests.into_iter()
    }

    pub fn profile(&self) -> &SystemProfile {
        &self.profile
    }

    /// The artifact built for this host's Ubuntu release and architecture. A
    /// validated manifest declares one for every supported combination, so
    /// `None` means the host is not a target this component ships for.
    fn artifact_for_profile<'a>(&self, manifest: &'a ComponentManifest) -> Option<&'a Artifact> {
        manifest.artifacts.iter().find(|artifact| {
            artifact.release == self.profile.release
                && artifact
                    .architecture
                    .eq_ignore_ascii_case(&self.profile.architecture)
        })
    }

    pub fn validate_state(&self, state: &ManagerState) -> Result<(), ManagerError> {
        state.validate()?;
        for id in state.components.keys() {
            self.manifest(id)?;
        }
        if let Some(active) = &state.active_operation {
            let snapshot_state = ManagerState {
                revision: active.plan.state_revision,
                components: active
                    .snapshots
                    .iter()
                    .filter_map(|(id, snapshot)| {
                        snapshot.clone().map(|snapshot| (id.clone(), snapshot))
                    })
                    .collect(),
                ..ManagerState::default()
            };
            self.validate_plan_against_state(&snapshot_state, &active.plan)?;

            let mut expected = snapshot_state.clone();
            if matches!(
                active.stage,
                OperationStage::ApplyingSettings | OperationStage::CheckingHealth
            ) {
                self.apply_steps(&mut expected, active)?;
            }
            for step in active.plan.steps() {
                let actual = state.components.get(&step.component);
                let expected_record = expected.components.get(&step.component);
                let matches = match (actual, expected_record) {
                    (None, None) => true,
                    (Some(actual), Some(expected)) => {
                        actual.installed_version == expected.installed_version
                            && actual.enabled == expected.enabled
                            && actual.health == expected.health
                    }
                    _ => false,
                };
                if !matches {
                    return Err(ManagerError::InvalidState(
                        StateValidationError::InvalidActivePlan(
                            "active stage does not match its saved snapshot".to_string(),
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn status(
        &self,
        state: &ManagerState,
        id: &ComponentId,
    ) -> Result<ComponentStatus, ManagerError> {
        self.validate_state(state)?;
        let manifest = self.manifest(id)?;
        if !self.is_compatible(manifest) {
            return Ok(ComponentStatus::Incompatible);
        }

        if let Some(active) = &state.active_operation
            && active.plan.steps.iter().any(|step| &step.component == id)
        {
            return Ok(match active.stage {
                OperationStage::Downloading => ComponentStatus::Downloading,
                OperationStage::Installing | OperationStage::ApplyingSettings => {
                    ComponentStatus::Installing
                }
                OperationStage::CheckingHealth => ComponentStatus::Verifying,
            });
        }

        let Some(record) = state.component(id) else {
            return Ok(ComponentStatus::Available);
        };
        if record.failure.is_some() {
            return Ok(if record.restore_snapshot.is_some() {
                ComponentStatus::RestoreAvailable
            } else {
                ComponentStatus::Failed
            });
        }
        if record.installed_version.is_none() {
            return Ok(ComponentStatus::Available);
        }
        if !record.enabled {
            return Ok(ComponentStatus::Disabled);
        }
        match record.health {
            HealthState::Failed => Ok(ComponentStatus::Failed),
            HealthState::Degraded => Ok(ComponentStatus::Degraded),
            HealthState::Healthy if self.update_available(record, manifest) => {
                Ok(ComponentStatus::UpdateAvailable)
            }
            HealthState::Healthy => Ok(ComponentStatus::Healthy),
        }
    }

    /// Plans one operation as a simulation.
    pub fn plan(
        &self,
        state: &ManagerState,
        id: &ComponentId,
        operation: DesiredOperation,
    ) -> Result<TransactionPlan, ManagerError> {
        self.plan_in_mode(state, id, operation, ExecutionMode::Mock)
    }

    /// [`plan_in_mode`](Self::plan_in_mode), refused when dpkg holds a
    /// component the plan would change at a version nothing can order.
    ///
    /// Such a package has no record, so the planner on its own would offer to
    /// install it, and the privileged service would then refuse the plan as
    /// drift. Ticket 69 says it is not managed at all, so the refusal happens
    /// here, before a plan exists. Only components the record does not carry
    /// are checked: a recorded one with an unorderable host version is
    /// already blocked by its drift finding.
    pub fn plan_on_host(
        &self,
        state: &ManagerState,
        id: &ComponentId,
        operation: DesiredOperation,
        mode: ExecutionMode,
        probe: &dyn PackageStateProbe,
    ) -> Result<TransactionPlan, ManagerError> {
        let plan = self.plan_in_mode(state, id, operation, mode)?;
        for step in plan.steps() {
            let recorded = state
                .component(&step.component)
                .and_then(|record| record.installed_version.as_deref());
            let host = probe
                .installed_version(step.component.as_str())
                .map_err(|_| ManagerError::HostUnreadable(step.component.clone()))?;
            if matches!(
                HostComparison::of(recorded, host.as_deref()),
                HostComparison::Unorderable { .. }
            ) {
                return Err(ManagerError::HostVersionUnreadable(step.component.clone()));
            }
        }
        Ok(plan)
    }

    pub fn plan_in_mode(
        &self,
        state: &ManagerState,
        id: &ComponentId,
        operation: DesiredOperation,
        mode: ExecutionMode,
    ) -> Result<TransactionPlan, ManagerError> {
        self.validate_state(state)?;
        self.ensure_idle(state)?;
        self.ensure_no_drift(state, id)?;
        let mut steps = Vec::new();
        let mut scheduled = BTreeSet::new();
        self.resolve(
            state,
            id,
            operation,
            &mut BTreeSet::new(),
            &mut scheduled,
            &mut steps,
        )?;
        self.finish_plan(state, steps, vec![id.clone()], mode)
    }

    /// Plans every available update as a simulation.
    pub fn plan_all(&self, state: &ManagerState) -> Result<TransactionPlan, ManagerError> {
        self.plan_all_in_mode(state, ExecutionMode::Mock)
    }

    pub fn plan_all_in_mode(
        &self,
        state: &ManagerState,
        mode: ExecutionMode,
    ) -> Result<TransactionPlan, ManagerError> {
        self.validate_state(state)?;
        self.ensure_idle(state)?;
        let mut steps = Vec::new();
        let mut scheduled = BTreeSet::new();
        let mut roots = Vec::new();
        for manifest in self.manifests() {
            if self.status(state, &manifest.id)? != ComponentStatus::UpdateAvailable {
                continue;
            }
            self.ensure_no_drift(state, &manifest.id)?;
            roots.push(manifest.id.clone());
            self.resolve(
                state,
                &manifest.id,
                DesiredOperation::Update,
                &mut BTreeSet::new(),
                &mut scheduled,
                &mut steps,
            )?;
        }
        self.finish_plan(state, steps, roots, mode)
    }

    fn finish_plan(
        &self,
        state: &ManagerState,
        steps: Vec<PlanStep>,
        roots: Vec<ComponentId>,
        mode: ExecutionMode,
    ) -> Result<TransactionPlan, ManagerError> {
        // A simulation may plan a restore against a snapshot recorded before
        // artifacts were tracked. A real one may not: without the artifact
        // there is nothing to reinstall, and saying otherwise would promise a
        // restore that cannot happen.
        if mode == ExecutionMode::Real {
            for step in &steps {
                if step.operation.uses_artifact() && step.artifact.is_none() {
                    return Err(ManagerError::RestoreArtifactMissing(step.component.clone()));
                }
            }
        }
        let disk_space = self.disk_space_check(&steps)?;
        Ok(TransactionPlan {
            state_revision: state.revision,
            steps,
            dry_run: mode == ExecutionMode::Mock,
            roots,
            disk_space,
        })
    }

    pub fn begin(
        &self,
        state: &mut ManagerState,
        plan: TransactionPlan,
    ) -> Result<OperationProgress, ManagerError> {
        self.validate_state(state)?;
        self.ensure_idle(state)?;
        if plan.state_revision != state.revision {
            return Err(ManagerError::StalePlan);
        }
        self.validate_plan_against_state(state, &plan)?;

        // Capture the complete pre-operation state, not only changed records.
        // A plan can rely on an already installed dependency that is not one of
        // its steps, and cancellation must restore the exact pre-operation
        // component set rather than leave a partial mutation behind.
        let mut snapshots = state
            .components
            .iter()
            .map(|(id, record)| (id.clone(), Some(record.clone())))
            .collect::<BTreeMap<_, _>>();
        for step in &plan.steps {
            snapshots
                .entry(step.component.clone())
                .or_insert_with(|| state.components.get(&step.component).cloned());
        }
        state.active_operation = Some(ActiveOperation {
            plan: plan.clone(),
            stage: OperationStage::Downloading,
            snapshots,
        });
        state.record(
            ActivityKind::Information,
            plan.steps.first().map(|step| step.component.clone()),
            plan.steps.first().map(|step| step.operation),
            Some(OperationStage::Downloading),
            None,
        );
        state.bump_revision();
        Ok(OperationProgress::InProgress {
            stage: OperationStage::Downloading,
        })
    }

    /// Advances the lifecycle by one stage, given what actually happened during
    /// it.
    ///
    /// The outcome is produced by a driver — deterministic in a simulation,
    /// observed from the host in a real transaction — so the state machine
    /// never decides for itself that a stage succeeded.
    pub fn advance(
        &self,
        state: &mut ManagerState,
        outcome: StageOutcome,
    ) -> Result<OperationProgress, ManagerError> {
        self.validate_state(state)?;
        let active = state
            .active_operation
            .clone()
            .ok_or(ManagerError::NoActiveOperation)?;

        match outcome {
            StageOutcome::Failed(evidence) => return Ok(self.fail(state, active, evidence)),
            StageOutcome::RestoredPartially | StageOutcome::RestoreRequiresManualRecovery => {
                if active.stage != OperationStage::CheckingHealth || !active.restores() {
                    return Err(ManagerError::UnexpectedStageOutcome {
                        stage: active.stage,
                    });
                }
                let recovery = if outcome == StageOutcome::RestoredPartially {
                    RecoveryStatus::PartiallyRestored
                } else {
                    RecoveryStatus::ManualRecoveryRequired
                };
                return Ok(self.fail_restore(state, active, recovery));
            }
            StageOutcome::Completed => {}
        }

        match active.stage {
            OperationStage::Downloading | OperationStage::ApplyingSettings => {
                let next = active.stage.next().expect("these stages have a successor");
                state
                    .active_operation
                    .as_mut()
                    .expect("active operation checked above")
                    .stage = next;
                state.record(
                    ActivityKind::Information,
                    active.plan.steps.first().map(|step| step.component.clone()),
                    active.plan.steps.first().map(|step| step.operation),
                    Some(next),
                    None,
                );
                state.bump_revision();
                Ok(OperationProgress::InProgress { stage: next })
            }
            OperationStage::Installing => {
                self.apply_steps(state, &active)?;
                let next = OperationStage::ApplyingSettings;
                state
                    .active_operation
                    .as_mut()
                    .expect("active operation checked above")
                    .stage = next;
                state.record(
                    ActivityKind::Information,
                    active.plan.steps.first().map(|step| step.component.clone()),
                    active.plan.steps.first().map(|step| step.operation),
                    Some(next),
                    None,
                );
                state.bump_revision();
                Ok(OperationProgress::InProgress { stage: next })
            }
            OperationStage::CheckingHealth => Ok(self.finish(state, active)),
        }
    }

    /// Advances using a scripted mock result.
    ///
    /// This is the deterministic path the demo and the lifecycle suite drive.
    /// It translates a scripted intent into the same [`StageOutcome`] a real
    /// driver would report, so both paths exercise one state machine.
    pub fn advance_mock(
        &self,
        state: &mut ManagerState,
        outcome: MockOutcome,
    ) -> Result<OperationProgress, ManagerError> {
        let active = state.active_operation.as_ref();
        let stage = active.map(|active| active.stage);
        let restores = active.is_some_and(ActiveOperation::restores);

        let outcome = match outcome {
            MockOutcome::FailAt(failing) if Some(failing) == stage => {
                StageOutcome::Failed(FailureEvidence::new(failure_evidence(failing)))
            }
            MockOutcome::RestorePartially
                if restores && stage == Some(OperationStage::CheckingHealth) =>
            {
                StageOutcome::RestoredPartially
            }
            MockOutcome::RestoreRequiresManualRecovery
                if restores && stage == Some(OperationStage::CheckingHealth) =>
            {
                StageOutcome::RestoreRequiresManualRecovery
            }
            // A recovery outcome outside a restore's health check says nothing
            // about this stage, which is how the mock lifecycle has always
            // treated it.
            _ => StageOutcome::Completed,
        };
        self.advance(state, outcome)
    }

    /// Abandons the active transaction and puts the component set back the way
    /// it was.
    ///
    /// A real transaction can only be cancelled while it is still downloading.
    /// Once the privileged boundary has begun applying packages, restoring the
    /// recorded snapshot would claim the host was put back without anything
    /// having put it back.
    pub fn cancel(&self, state: &mut ManagerState) -> Result<(), ManagerError> {
        self.validate_state(state)?;
        if let Some(active) = &state.active_operation
            && active.plan.execution_mode() == ExecutionMode::Real
            && active.stage != OperationStage::Downloading
        {
            return Err(ManagerError::NotCancelable {
                stage: active.stage,
            });
        }
        let active = state
            .active_operation
            .take()
            .ok_or(ManagerError::NoActiveOperation)?;
        self.restore_active_snapshots(state, &active);
        state.record(
            ActivityKind::Warning,
            active.plan.steps.first().map(|step| step.component.clone()),
            active.plan.steps.first().map(|step| step.operation),
            Some(active.stage),
            Some("mock_operation_cancelled".to_string()),
        );
        state.bump_revision();
        Ok(())
    }

    /// Compares what the manager recorded against what dpkg reports.
    ///
    /// A disagreement about a component the manager installed is reported and
    /// never applied: rewriting `installed_version` from a probe would replace
    /// one unverified belief with another and lose the evidence that the two
    /// disagree. Planning for a drifted component is blocked until a person
    /// resolves it.
    ///
    /// A component the manager has no record of but dpkg holds is a different
    /// case, and the one the manager itself lands in: apt or the bootstrap
    /// installer put it on the machine, so there is nothing to disagree with.
    /// It is adopted at the version dpkg reports, marked
    /// [`InstallProvenance::Dpkg`], and given no artifact and no restore
    /// snapshot, because none was ever captured. Adoption is what lets an
    /// update the host actually needs be seen instead of counted as zero.
    ///
    /// A host that is *ahead* of the record is the third case, and it is not
    /// drift either. `install.sh` and `apt` are supported ways to upgrade a
    /// Better OS package — the manager cannot upgrade itself from the inside —
    /// so a newer version under dpkg's own ownership is the machine having
    /// moved forward, not two beliefs in conflict. It is adopted the same way
    /// a fresh package is, the record's failure and failed health are cleared
    /// because they describe a version that is no longer installed, and no
    /// finding is emitted, because a finding blocks planning and blocking
    /// planning here is what left an externally upgraded manager with nothing
    /// to offer on the Updates screen.
    ///
    /// The dangerous directions stay blocking, because each one means something
    /// the manager cannot explain: a host *behind* the record, a package the
    /// record claims and dpkg has never heard of, and a version on either side
    /// that `semver` cannot parse and therefore cannot order.
    pub fn reconcile(
        &self,
        state: &mut ManagerState,
        probe: &dyn PackageStateProbe,
    ) -> Result<Vec<DriftFinding>, ManagerError> {
        self.validate_state(state)?;
        let mut findings = Vec::new();
        let mut changed = 0_usize;

        for manifest in self.manifests().map(|manifest| manifest.id.clone()) {
            let recorded = state
                .component(&manifest)
                .and_then(|record| record.installed_version.clone());
            let host = probe
                .installed_version(manifest.as_str())
                .map_err(|_| ManagerError::HostUnreadable(manifest.clone()))?;

            let comparison = HostComparison::of(recorded.as_deref(), host.as_deref());
            let drift = comparison.drift();

            match &comparison {
                // A version this crate cannot parse cannot be recorded: every
                // other path — planning, validation, comparison — would then be
                // reasoning about a string it does not understand. Such a
                // package is left alone rather than adopted at a version nobody
                // can compare.
                HostComparison::Adoptable { host } => {
                    let record = state.components.entry(manifest.clone()).or_default();
                    record.installed_version = Some(host.clone());
                    record.installed_artifact = None;
                    record.provenance = InstallProvenance::Dpkg;
                    record.enabled = true;
                    // dpkg says the package is unpacked and configured, which
                    // is not a health check. An earlier failure stays visible
                    // rather than being cleared by an observation that says
                    // nothing about it.
                    if record.failure.is_none() {
                        record.health = HealthState::Healthy;
                    }
                    changed += 1;
                }
                HostComparison::HostAhead { host } => {
                    let previous = recorded.clone();
                    let record = state.components.entry(manifest.clone()).or_default();
                    adopt_host_version(record, Some(host));
                    state.record(
                        ActivityKind::Information,
                        Some(manifest.clone()),
                        None,
                        None,
                        Some(format!(
                            "host.externally_upgraded:{}->{host}",
                            previous.as_deref().unwrap_or("unknown")
                        )),
                    );
                    changed += 1;
                }
                HostComparison::Absent
                | HostComparison::Unorderable { .. }
                | HostComparison::Agreed
                | HostComparison::Drifted(_) => {}
            }

            if let Some(record) = state.components.get_mut(&manifest) {
                record.drift = drift.clone();
            }
            if let Some(drift) = drift {
                findings.push(DriftFinding {
                    component: manifest,
                    recorded,
                    drift,
                });
            }
        }

        if !findings.is_empty() || changed > 0 {
            state.bump_revision();
        }
        Ok(findings)
    }

    /// Takes dpkg's answer as the truth about one component, on request.
    ///
    /// This is the way out of a blocking drift finding, and the only one:
    /// [`reconcile`](Self::reconcile) self-heals the safe direction on its own
    /// and refuses to guess at the rest, so something has to be able to say
    /// "the machine is right, write it down". It is deliberately a manager-core
    /// operation rather than a presentation-layer edit of the state file: the
    /// same rules — what a record may hold after adoption, what is lost by it,
    /// what the activity log says happened — apply whether the request came
    /// from the window or the command line.
    ///
    /// What adoption costs is stated rather than hidden: the restore snapshot
    /// and the recorded artifact go, because they describe a version this
    /// machine no longer has, and a restore offered from them would fail at the
    /// point of use. `enabled` is kept, because whether a component should run
    /// is the user's decision and dpkg has no opinion about it.
    pub fn adopt_host_state(
        &self,
        state: &mut ManagerState,
        id: &ComponentId,
        probe: &dyn PackageStateProbe,
    ) -> Result<HostAdoption, ManagerError> {
        self.validate_state(state)?;
        self.manifest(id)?;
        if state.active_operation.is_some() {
            return Err(ManagerError::ActiveOperation);
        }

        let host = probe
            .installed_version(id.as_str())
            .map_err(|_| ManagerError::HostUnreadable(id.clone()))?;
        // Adopting a version nothing can order would put the record back into
        // exactly the state reconciliation refuses to create.
        if let Some(host) = host.as_deref()
            && Version::parse(upstream_version(host)).is_err()
        {
            return Err(ManagerError::HostVersionUnreadable(id.clone()));
        }
        let host = host.map(|host| upstream_version(&host).to_string());

        let previous = state
            .component(id)
            .and_then(|record| record.installed_version.clone());
        let before = state.component(id).cloned();

        let record = state.components.entry(id.clone()).or_default();
        adopt_host_version(record, host.as_deref());
        let changed = before.as_ref() != Some(&*record);

        if changed {
            state.record(
                ActivityKind::Information,
                Some(id.clone()),
                None,
                None,
                Some(format!(
                    "host.state_adopted:{}->{}",
                    previous.as_deref().unwrap_or("not installed"),
                    host.as_deref().unwrap_or("not installed")
                )),
            );
            state.bump_revision();
        }

        Ok(HostAdoption {
            component: id.clone(),
            recorded: previous,
            adopted: host,
            changed,
        })
    }

    /// The Better OS packages dpkg holds that nothing records and whose
    /// version `semver` cannot parse, as doctor findings.
    ///
    /// Reconciliation leaves such a package alone, because every path that
    /// plans or compares would be reasoning about a string it cannot order.
    /// This is where it is seen instead: one warning per package, carrying the
    /// version exactly as dpkg reports it. It reads the state and the host and
    /// changes neither. A package that *is* recorded is not listed here; its
    /// unorderable host version is already a blocking drift finding.
    pub fn unorderable_host_checks(
        &self,
        state: &ManagerState,
        probe: &dyn PackageStateProbe,
    ) -> Result<Vec<DoctorCheck>, ManagerError> {
        self.validate_state(state)?;
        let mut checks = Vec::new();
        for manifest in self.manifests() {
            let recorded = state
                .component(&manifest.id)
                .and_then(|record| record.installed_version.as_deref());
            let host = probe
                .installed_version(manifest.id.as_str())
                .map_err(|_| ManagerError::HostUnreadable(manifest.id.clone()))?;
            if let HostComparison::Unorderable { host } =
                HostComparison::of(recorded, host.as_deref())
            {
                checks.push(DoctorCheck {
                    kind: DoctorCheckKind::UnorderableHostVersion,
                    status: DoctorCheckStatus::Warning,
                    component: Some(manifest.id.clone()),
                    host_version: Some(host),
                    package: None,
                });
            }
        }
        Ok(checks)
    }

    /// Every companion an installed component is missing on this host.
    ///
    /// A companion travels with the artifact of the catalog's version, so a
    /// component installed at another version is an update away from its
    /// companions and is not reported here: its update carries them. A
    /// companion counts as present only at exactly the component's version,
    /// the version it is built and released with.
    pub fn companion_gaps(
        &self,
        state: &ManagerState,
        probe: &dyn PackageStateProbe,
    ) -> Result<Vec<CompanionGap>, ManagerError> {
        self.validate_state(state)?;
        let mut gaps = Vec::new();
        for manifest in self.manifests() {
            let Some(installed) = state
                .component(&manifest.id)
                .and_then(|record| record.installed_version.as_deref())
            else {
                continue;
            };
            if installed != manifest.version.to_string() {
                continue;
            }
            let Some(artifact) = self.artifact_for_profile(manifest) else {
                continue;
            };
            for companion in &artifact.companions {
                let host = probe
                    .installed_version(companion.package.as_str())
                    .map_err(|_| ManagerError::HostUnreadable(manifest.id.clone()))?;
                let present = host
                    .as_deref()
                    .is_some_and(|version| manager_ipc::strip_epoch(version) == installed);
                if !present {
                    gaps.push(CompanionGap {
                        component: manifest.id.clone(),
                        package: companion.package.to_string(),
                        wanted_version: installed.to_string(),
                        host_version: host,
                    });
                }
            }
        }
        Ok(gaps)
    }

    /// [`companion_gaps`](Self::companion_gaps) as Doctor findings.
    pub fn companion_checks(
        &self,
        state: &ManagerState,
        probe: &dyn PackageStateProbe,
    ) -> Result<Vec<DoctorCheck>, ManagerError> {
        Ok(self
            .companion_gaps(state, probe)?
            .iter()
            .map(companion_finding)
            .collect())
    }

    pub fn doctor(&self, state: &ManagerState) -> Result<Vec<DoctorCheck>, ManagerError> {
        self.validate_state(state)?;
        let mut checks = vec![DoctorCheck {
            kind: DoctorCheckKind::Catalog,
            status: DoctorCheckStatus::Passed,
            component: None,
            host_version: None,
            package: None,
        }];
        for manifest in self.manifests() {
            let compatibility = if self.is_compatible(manifest) {
                DoctorCheckStatus::Passed
            } else {
                DoctorCheckStatus::Warning
            };
            if let Some(record) = state.component(&manifest.id)
                && record.drift.is_some()
            {
                checks.push(DoctorCheck {
                    kind: DoctorCheckKind::HostReconciliation,
                    status: DoctorCheckStatus::Failed,
                    component: Some(manifest.id.clone()),
                    host_version: None,
                    package: None,
                });
            }
            checks.push(DoctorCheck {
                kind: DoctorCheckKind::Compatibility,
                status: compatibility,
                component: Some(manifest.id.clone()),
                host_version: None,
                package: None,
            });
            let health = match self.status(state, &manifest.id) {
                Ok(ComponentStatus::Failed) | Ok(ComponentStatus::RestoreAvailable) => {
                    DoctorCheckStatus::Failed
                }
                Ok(ComponentStatus::Degraded)
                | Ok(ComponentStatus::UpdateAvailable)
                | Ok(ComponentStatus::Incompatible) => DoctorCheckStatus::Warning,
                Ok(_) | Err(_) => DoctorCheckStatus::Passed,
            };
            checks.push(DoctorCheck {
                kind: DoctorCheckKind::ComponentHealth,
                status: health,
                component: Some(manifest.id.clone()),
                host_version: None,
                package: None,
            });
            if state
                .component(&manifest.id)
                .and_then(|record| record.restore_snapshot.as_ref())
                .is_some()
            {
                checks.push(DoctorCheck {
                    kind: DoctorCheckKind::RestoreData,
                    status: DoctorCheckStatus::Passed,
                    component: Some(manifest.id.clone()),
                    host_version: None,
                    package: None,
                });
            }
        }
        Ok(checks)
    }

    fn validate_plan_against_state(
        &self,
        state: &ManagerState,
        plan: &TransactionPlan,
    ) -> Result<(), ManagerError> {
        if plan.is_empty() {
            return Err(ManagerError::EmptyPlan);
        }
        if plan.state_revision != state.revision {
            return Err(ManagerError::StalePlan);
        }
        if plan.roots.is_empty() {
            return Err(ManagerError::InvalidState(
                StateValidationError::InvalidActivePlan(
                    "reviewed plan has no root operation".to_string(),
                ),
            ));
        }
        let mut expected_steps = Vec::new();
        let mut scheduled = BTreeSet::new();
        for root in &plan.roots {
            let root_step = plan
                .steps()
                .iter()
                .find(|step| step.component == *root)
                .ok_or_else(|| {
                    ManagerError::InvalidState(StateValidationError::InvalidActivePlan(
                        "reviewed plan root is not a step".to_string(),
                    ))
                })?;
            self.resolve(
                state,
                root,
                root_step.operation,
                &mut BTreeSet::new(),
                &mut scheduled,
                &mut expected_steps,
            )?;
        }
        if expected_steps != plan.steps {
            return Err(ManagerError::InvalidState(
                StateValidationError::InvalidActivePlan(
                    "reviewed plan no longer matches catalog resolution".to_string(),
                ),
            ));
        }
        Ok(())
    }

    fn resolve(
        &self,
        state: &ManagerState,
        id: &ComponentId,
        operation: DesiredOperation,
        visiting: &mut BTreeSet<ComponentId>,
        scheduled: &mut BTreeSet<ComponentId>,
        steps: &mut Vec<PlanStep>,
    ) -> Result<(), ManagerError> {
        if scheduled.contains(id) {
            return Ok(());
        }
        let manifest = self.manifest(id)?;
        if !self.is_compatible(manifest) {
            return Err(ManagerError::Incompatible {
                component: id.clone(),
            });
        }
        if !visiting.insert(id.clone()) {
            return Err(ManagerError::DependencyUnavailable {
                component: id.clone(),
                dependency: id.clone(),
            });
        }

        let record = state.component(id);
        match operation {
            DesiredOperation::Install => {
                if record
                    .and_then(|record| record.installed_version.as_ref())
                    .is_some()
                {
                    return Err(ManagerError::AlreadyInstalled(id.clone()));
                }
                self.resolve_dependencies(state, manifest, visiting, scheduled, steps)?;
                self.ensure_no_conflict(state, manifest, steps)?;
            }
            DesiredOperation::Update => {
                let Some(record) = record else {
                    return Err(ManagerError::NotInstalled(id.clone()));
                };
                if !self.update_available(record, manifest) {
                    return Err(ManagerError::NoUpdateAvailable(id.clone()));
                }
                self.resolve_dependencies(state, manifest, visiting, scheduled, steps)?;
                self.ensure_no_conflict(state, manifest, steps)?;
            }
            DesiredOperation::Enable => {
                let Some(record) = record else {
                    return Err(ManagerError::NotInstalled(id.clone()));
                };
                if record.enabled {
                    return Err(ManagerError::AlreadyEnabled(id.clone()));
                }
                self.ensure_no_conflict(state, manifest, steps)?;
            }
            DesiredOperation::Disable => {
                let Some(record) = record else {
                    return Err(ManagerError::NotInstalled(id.clone()));
                };
                if manifest.remove_to_turn_off {
                    return Err(ManagerError::RemoveToTurnOff(id.clone()));
                }
                if !record.enabled {
                    return Err(ManagerError::AlreadyDisabled(id.clone()));
                }
            }
            DesiredOperation::Verify => {
                if record
                    .and_then(|record| record.installed_version.as_ref())
                    .is_none()
                {
                    return Err(ManagerError::NotInstalled(id.clone()));
                }
            }
            DesiredOperation::Remove => {
                // Removing the manager means handing the privileged service a
                // transaction whose own package is the one being deleted, and
                // leaving the machine with no way to put any component back.
                // Refused here rather than in a screen, so the CLI cannot do it
                // either.
                if is_self_component(id) {
                    return Err(ManagerError::CannotRemoveSelf(id.clone()));
                }
                if record
                    .and_then(|record| record.installed_version.as_ref())
                    .is_none()
                {
                    return Err(ManagerError::NotInstalled(id.clone()));
                }
                self.ensure_no_installed_dependents(state, id, steps)?;
            }
            DesiredOperation::Restore => {
                if record
                    .and_then(|record| record.restore_snapshot.as_ref())
                    .is_none()
                {
                    return Err(ManagerError::NoRestoreAvailable(id.clone()));
                }
            }
            DesiredOperation::AddCompanions => {
                // Only for the version the catalog carries: an older one is an
                // update, which brings its companions with it.
                let Some(record) = record else {
                    return Err(ManagerError::NotInstalled(id.clone()));
                };
                let current =
                    record.installed_version.as_deref() == Some(&manifest.version.to_string());
                let has_companions = self
                    .artifact_for_profile(manifest)
                    .is_some_and(|artifact| !artifact.companions.is_empty());
                if !current || !has_companions {
                    return Err(ManagerError::NoCompanionsToAdd(id.clone()));
                }
            }
        }

        steps.push(self.plan_step(state, manifest, operation));
        scheduled.insert(id.clone());
        visiting.remove(id);
        Ok(())
    }

    fn resolve_dependencies(
        &self,
        state: &ManagerState,
        manifest: &ComponentManifest,
        visiting: &mut BTreeSet<ComponentId>,
        scheduled: &mut BTreeSet<ComponentId>,
        steps: &mut Vec<PlanStep>,
    ) -> Result<(), ManagerError> {
        let mut dependencies = manifest.dependencies.clone();
        dependencies.sort_by(|left, right| left.id.cmp(&right.id));
        for dependency in dependencies {
            let requirement = VersionReq::parse(&dependency.version).map_err(|_| {
                ManagerError::InvalidDependencyRequirement {
                    component: manifest.id.clone(),
                    dependency: dependency.id.clone(),
                    requirement: dependency.version.clone(),
                }
            })?;
            let dependency_manifest = self.manifest(&dependency.id)?;
            if !requirement.matches(&dependency_manifest.version) {
                return Err(ManagerError::DependencyUnavailable {
                    component: manifest.id.clone(),
                    dependency: dependency.id.clone(),
                });
            }
            let operation = match self.planned_version(state, &dependency.id, steps) {
                Some(version)
                    if Version::parse(version)
                        .is_ok_and(|version| requirement.matches(&version)) =>
                {
                    continue;
                }
                Some(_) => DesiredOperation::Update,
                None => DesiredOperation::Install,
            };
            self.resolve(state, &dependency.id, operation, visiting, scheduled, steps)
                .map_err(|error| match error {
                    ManagerError::NoUpdateAvailable(_) | ManagerError::NotInstalled(_) => {
                        ManagerError::DependencyUnavailable {
                            component: manifest.id.clone(),
                            dependency: dependency.id.clone(),
                        }
                    }
                    error => error,
                })?;
        }
        Ok(())
    }

    fn ensure_no_conflict(
        &self,
        state: &ManagerState,
        manifest: &ComponentManifest,
        steps: &[PlanStep],
    ) -> Result<(), ManagerError> {
        let mut conflicts = manifest.conflicts.clone();
        conflicts.extend(
            self.manifests()
                .filter(|other| {
                    other
                        .conflicts
                        .iter()
                        .any(|conflict| conflict == &manifest.id)
                })
                .map(|other| other.id.clone()),
        );
        conflicts.sort();
        conflicts.dedup();

        for conflict in conflicts {
            if self.planned_version(state, &conflict, steps).is_some() {
                return Err(ManagerError::Conflict {
                    component: manifest.id.clone(),
                    conflict,
                });
            }
        }
        Ok(())
    }

    fn ensure_no_installed_dependents(
        &self,
        state: &ManagerState,
        component: &ComponentId,
        steps: &[PlanStep],
    ) -> Result<(), ManagerError> {
        for manifest in self.manifests() {
            if manifest.id != *component
                && manifest
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.id == *component)
                && self.planned_version(state, &manifest.id, steps).is_some()
            {
                return Err(ManagerError::RequiredBy {
                    component: component.clone(),
                    dependent: manifest.id.clone(),
                });
            }
        }
        Ok(())
    }

    fn planned_version<'a>(
        &self,
        state: &'a ManagerState,
        component: &ComponentId,
        steps: &'a [PlanStep],
    ) -> Option<&'a str> {
        if let Some(step) = steps.iter().rev().find(|step| step.component == *component) {
            return step.after_version.as_deref();
        }
        state
            .component(component)
            .and_then(|record| record.installed_version.as_deref())
    }

    fn plan_step(
        &self,
        state: &ManagerState,
        manifest: &ComponentManifest,
        operation: DesiredOperation,
    ) -> PlanStep {
        let uses_artifact = matches!(
            operation,
            DesiredOperation::Install | DesiredOperation::Update | DesiredOperation::AddCompanions
        );
        let before_version = state
            .component(&manifest.id)
            .and_then(|record| record.installed_version.clone());
        let after_version = match operation {
            DesiredOperation::Install
            | DesiredOperation::Update
            | DesiredOperation::AddCompanions => Some(manifest.version.to_string()),
            DesiredOperation::Restore => state
                .component(&manifest.id)
                .and_then(|record| record.restore_snapshot.as_ref())
                .and_then(|snapshot| snapshot.installed_version.clone()),
            DesiredOperation::Remove => None,
            DesiredOperation::Enable | DesiredOperation::Disable | DesiredOperation::Verify => {
                before_version.clone()
            }
        };
        let mut dependencies = manifest
            .dependencies
            .iter()
            .map(|dependency| dependency.id.clone())
            .collect::<Vec<_>>();
        dependencies.sort();
        let mut conflicts = manifest.conflicts.clone();
        conflicts.sort();
        let artifact = self.artifact_for_profile(manifest);
        let leaves_enabled = match operation {
            DesiredOperation::Install | DesiredOperation::Update | DesiredOperation::Enable => true,
            DesiredOperation::Disable | DesiredOperation::Remove => false,
            DesiredOperation::Verify | DesiredOperation::AddCompanions => state
                .component(&manifest.id)
                .is_some_and(|record| record.enabled),
            DesiredOperation::Restore => state
                .component(&manifest.id)
                .and_then(|record| record.restore_snapshot.as_ref())
                .is_some_and(|snapshot| snapshot.enabled),
        };
        let plan_artifact = match operation {
            DesiredOperation::Install
            | DesiredOperation::Update
            | DesiredOperation::AddCompanions => artifact.map(|artifact| PlanArtifact {
                url: Some(artifact.url.clone()),
                sha256: artifact.sha256.clone(),
                release_asset: artifact.release_asset.clone(),
                expected_bytes: artifact.download_size_bytes,
                companions: artifact
                    .companions
                    .iter()
                    .map(|companion| PlanCompanion {
                        package: companion.package.to_string(),
                        url: Some(companion.url.clone()),
                        sha256: companion.sha256.clone(),
                        release_asset: companion.release_asset.clone(),
                        expected_bytes: companion.download_size_bytes,
                    })
                    .collect(),
            }),
            // A restore reinstalls what was already fetched once, so it names
            // the recorded artifact rather than a URL to fetch again.
            DesiredOperation::Restore => state
                .component(&manifest.id)
                .and_then(|record| record.restore_snapshot.as_ref())
                .and_then(|snapshot| snapshot.artifact.clone())
                .map(|artifact| PlanArtifact {
                    url: None,
                    companions: artifact
                        .companions
                        .into_iter()
                        .map(|companion| PlanCompanion {
                            url: None,
                            ..companion
                        })
                        .collect(),
                    ..artifact
                }),
            _ => None,
        };
        let verify_companions = match operation {
            DesiredOperation::Verify
                if before_version.as_deref() == Some(&manifest.version.to_string()) =>
            {
                artifact
                    .map(|artifact| {
                        artifact
                            .companions
                            .iter()
                            .map(|companion| companion.package.to_string())
                            .collect()
                    })
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        PlanStep {
            component: manifest.id.clone(),
            operation,
            before_version,
            after_version,
            dependencies,
            conflicts,
            replaces: if operation.mutates_component() {
                manifest.replaces.clone()
            } else {
                Vec::new()
            },
            enhances: if operation.mutates_component() {
                manifest.enhances.clone()
            } else {
                Vec::new()
            },
            paths: manifest.paths.clone(),
            // Adding companions leaves the component's own program as it
            // was, so its restart requirement does not apply; a companion
            // that needs a new session says so where it is used.
            restart_requirement: if operation.mutates_component()
                && operation != DesiredOperation::AddCompanions
            {
                RestartRequirement::from(manifest.restart)
            } else {
                RestartRequirement::NotRequired
            },
            artifact: plan_artifact,
            estimated_download_bytes: uses_artifact
                .then(|| artifact.and_then(|artifact| artifact.download_size_bytes))
                .flatten(),
            required_disk_bytes: uses_artifact
                .then(|| artifact.and_then(|artifact| artifact.required_disk_bytes))
                .flatten(),
            release_notes: if uses_artifact {
                manifest.release_notes.clone()
            } else {
                Vec::new()
            },
            rollback_available: matches!(
                operation,
                DesiredOperation::Install
                    | DesiredOperation::Update
                    | DesiredOperation::Enable
                    | DesiredOperation::Disable
                    | DesiredOperation::Remove
            ),
            leaves_enabled,
            verify_companions,
        }
    }

    fn disk_space_check(&self, steps: &[PlanStep]) -> Result<DiskSpaceCheck, ManagerError> {
        let mut required_bytes = 0_u64;
        let mut requires_artifact = false;
        for step in steps {
            if !matches!(
                step.operation,
                DesiredOperation::Install
                    | DesiredOperation::Update
                    | DesiredOperation::AddCompanions
            ) {
                continue;
            }
            requires_artifact = true;
            let Some(step_required_bytes) = step.required_disk_bytes else {
                return Ok(DiskSpaceCheck::NotDeclared);
            };
            required_bytes = required_bytes
                .checked_add(step_required_bytes)
                .ok_or(ManagerError::DiskSpaceRequirementOverflow)?;
        }
        if !requires_artifact {
            return Ok(DiskSpaceCheck::NotRequired);
        }
        let Some(available_bytes) = self.profile.free_disk_bytes else {
            return Ok(DiskSpaceCheck::NotDeclared);
        };
        if available_bytes < required_bytes {
            return Err(ManagerError::InsufficientDiskSpace {
                required_bytes,
                available_bytes,
            });
        }
        Ok(DiskSpaceCheck::Sufficient {
            required_bytes,
            available_bytes,
        })
    }

    fn apply_steps(
        &self,
        state: &mut ManagerState,
        active: &ActiveOperation,
    ) -> Result<(), ManagerError> {
        for step in &active.plan.steps {
            let record = state.components.entry(step.component.clone()).or_default();
            match step.operation {
                DesiredOperation::Install | DesiredOperation::Update => {
                    record.installed_version = step.after_version.clone();
                    record.installed_artifact = step.artifact.clone();
                    // A reviewed transaction now owns this component, whatever
                    // put the previous version there.
                    record.provenance = InstallProvenance::Manager;
                    record.enabled = true;
                    record.health = HealthState::Degraded;
                }
                DesiredOperation::Enable => {
                    record.enabled = true;
                    record.health = HealthState::Degraded;
                }
                DesiredOperation::Disable => {
                    record.enabled = false;
                    record.health = HealthState::Healthy;
                }
                DesiredOperation::Verify | DesiredOperation::AddCompanions => {
                    record.health = HealthState::Degraded;
                }
                DesiredOperation::Restore => {
                    let snapshot = record
                        .restore_snapshot
                        .clone()
                        .ok_or_else(|| ManagerError::NoRestoreAvailable(step.component.clone()))?;
                    record.installed_version = snapshot.installed_version;
                    record.installed_artifact = snapshot.artifact;
                    record.provenance = InstallProvenance::Manager;
                    record.enabled = snapshot.enabled;
                    record.health = HealthState::Degraded;
                }
                DesiredOperation::Remove => {
                    record.installed_version = None;
                    record.installed_artifact = None;
                    record.provenance = InstallProvenance::Manager;
                    record.enabled = false;
                    record.health = HealthState::Healthy;
                }
            }
        }
        Ok(())
    }

    fn finish(&self, state: &mut ManagerState, active: ActiveOperation) -> OperationProgress {
        let operation = active
            .plan
            .steps
            .last()
            .map(|step| step.operation)
            .expect("active plan is non-empty");

        for step in &active.plan.steps {
            let snapshot = active
                .snapshots
                .get(&step.component)
                .cloned()
                .unwrap_or(None);
            let record = state.components.entry(step.component.clone()).or_default();
            if record.installed_version.is_some() {
                record.health = HealthState::Healthy;
            }
            match step.operation {
                DesiredOperation::Restore => {
                    record.restore_snapshot = None;
                    record.failure = None;
                    record.recovery = Some(RecoveryStatus::Restored);
                    state.record(
                        ActivityKind::RecoverySuccess,
                        Some(step.component.clone()),
                        Some(step.operation),
                        Some(OperationStage::CheckingHealth),
                        Some("mock_restore_rechecked".to_string()),
                    );
                }
                DesiredOperation::Verify => {
                    record.failure = None;
                    record.recovery = None;
                    state.record(
                        ActivityKind::Success,
                        Some(step.component.clone()),
                        Some(step.operation),
                        Some(OperationStage::CheckingHealth),
                        Some("health_check_passed".to_string()),
                    );
                }
                _ => {
                    record.restore_snapshot =
                        Some(ComponentSnapshot::from_record(snapshot.as_ref()));
                    record.failure = None;
                    record.recovery = None;
                    state.record(
                        ActivityKind::Success,
                        Some(step.component.clone()),
                        Some(step.operation),
                        Some(OperationStage::CheckingHealth),
                        Some("mock_operation_finished".to_string()),
                    );
                }
            }
        }
        state.active_operation = None;
        state.bump_revision();
        OperationProgress::Finished { operation }
    }

    fn fail_restore(
        &self,
        state: &mut ManagerState,
        active: ActiveOperation,
        recovery: RecoveryStatus,
    ) -> OperationProgress {
        let step = active.plan.steps.last().expect("active plan is non-empty");
        let failure = FailureRecord {
            component: step.component.clone(),
            stage: OperationStage::CheckingHealth,
            evidence: "mock_restore_recheck_failed".to_string(),
            detail: None,
            recovery: Some(recovery),
        };
        let record = state.components.entry(step.component.clone()).or_default();
        record.failure = Some(failure.clone());
        record.recovery = Some(recovery);
        record.health = HealthState::Failed;
        state.active_operation = None;
        state.record(
            match recovery {
                RecoveryStatus::Restored => ActivityKind::RecoverySuccess,
                RecoveryStatus::PartiallyRestored => ActivityKind::RecoveryPartial,
                RecoveryStatus::ManualRecoveryRequired => ActivityKind::ManualRecovery,
            },
            Some(step.component.clone()),
            Some(DesiredOperation::Restore),
            Some(OperationStage::CheckingHealth),
            Some(failure.evidence.clone()),
        );
        state.bump_revision();
        OperationProgress::Failed { failure }
    }

    fn fail(
        &self,
        state: &mut ManagerState,
        active: ActiveOperation,
        evidence: FailureEvidence,
    ) -> OperationProgress {
        let step = active.plan.steps.last().expect("active plan is non-empty");
        let failure = FailureRecord {
            component: step.component.clone(),
            stage: active.stage,
            evidence: evidence.key,
            detail: evidence.detail,
            recovery: None,
        };
        let changes_applied = matches!(
            active.stage,
            OperationStage::ApplyingSettings | OperationStage::CheckingHealth
        );
        for planned_step in &active.plan.steps {
            let record = state
                .components
                .entry(planned_step.component.clone())
                .or_default();
            if changes_applied
                && !matches!(
                    planned_step.operation,
                    DesiredOperation::Verify | DesiredOperation::Restore
                )
            {
                let snapshot = active
                    .snapshots
                    .get(&planned_step.component)
                    .cloned()
                    .unwrap_or(None);
                record.restore_snapshot = Some(ComponentSnapshot::from_record(snapshot.as_ref()));
            }
            record.health = HealthState::Failed;
            record.failure = Some(FailureRecord {
                component: planned_step.component.clone(),
                ..failure.clone()
            });
        }
        state.active_operation = None;
        state.record(
            ActivityKind::Failure,
            Some(step.component.clone()),
            Some(step.operation),
            Some(active.stage),
            Some(failure.evidence.clone()),
        );
        state.bump_revision();
        OperationProgress::Failed { failure }
    }

    fn restore_active_snapshots(&self, state: &mut ManagerState, active: &ActiveOperation) {
        state.components = active
            .snapshots
            .iter()
            .filter_map(|(id, snapshot)| snapshot.clone().map(|snapshot| (id.clone(), snapshot)))
            .collect();
    }

    /// Refuses to plan for a component the host disagrees about.
    ///
    /// Applying a plan built from a record that no longer matches the machine
    /// would overwrite a change the user never reviewed.
    fn ensure_no_drift(&self, state: &ManagerState, id: &ComponentId) -> Result<(), ManagerError> {
        match state.component(id).and_then(|record| record.drift.as_ref()) {
            Some(_) => Err(ManagerError::HostDrift(id.clone())),
            None => Ok(()),
        }
    }

    fn ensure_idle(&self, state: &ManagerState) -> Result<(), ManagerError> {
        if state.active_operation.is_some() {
            Err(ManagerError::ActiveOperation)
        } else {
            Ok(())
        }
    }

    fn manifest(&self, id: &ComponentId) -> Result<&ComponentManifest, ManagerError> {
        self.catalog
            .get(id)
            .ok_or_else(|| ManagerError::UnknownComponent(id.clone()))
    }

    fn is_compatible(&self, manifest: &ComponentManifest) -> bool {
        let profile = &self.profile;
        manifest
            .targets
            .distributions
            .iter()
            .any(|value| value.eq_ignore_ascii_case(&profile.distribution))
            && manifest
                .targets
                .releases
                .iter()
                .any(|value| value == &profile.release)
            && manifest
                .targets
                .architectures
                .iter()
                .any(|value| value.eq_ignore_ascii_case(&profile.architecture))
    }

    fn update_available(&self, record: &ComponentRecord, manifest: &ComponentManifest) -> bool {
        let Some(installed) = record.installed_version.as_deref() else {
            return false;
        };
        match Version::parse(installed) {
            Ok(installed) => installed < manifest.version,
            Err(_) => installed != manifest.version.to_string(),
        }
    }

    pub fn component_type(&self, id: &ComponentId) -> Result<ComponentType, ManagerError> {
        Ok(self.manifest(id)?.component_type.clone())
    }
}

fn failure_evidence(stage: OperationStage) -> &'static str {
    match stage {
        OperationStage::Downloading => "mock_failure_at_downloading",
        OperationStage::Installing => "mock_failure_at_installing",
        OperationStage::ApplyingSettings => "mock_failure_at_applying_settings",
        OperationStage::CheckingHealth => "mock_failure_at_checking_health",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> ComponentCatalog {
        let manifests = [
            include_str!("../../../components/manifests/better-manager.yaml"),
            include_str!("../../../components/manifests/better-monitor.yaml"),
            include_str!("../../../components/manifests/better-files-example.yaml"),
        ]
        .into_iter()
        .map(|manifest| ComponentManifest::parse_yaml(manifest).unwrap())
        .collect::<Vec<_>>();
        ComponentCatalog::from_manifests(manifests).unwrap()
    }

    fn id(value: &str) -> ComponentId {
        ComponentId::new(value).unwrap()
    }

    #[test]
    fn incompatible_profile_is_reported_before_planning() {
        let manager = Manager::new(
            catalog(),
            SystemProfile {
                distribution: "ubuntu".to_string(),
                distribution_label: Some("Ubuntu 22.04".to_string()),
                release: "22.04".to_string(),
                architecture: "arm64".to_string(),
                free_disk_bytes: None,
            },
        );
        let state = ManagerState::default();
        assert_eq!(
            manager.status(&state, &id("better-files-example")).unwrap(),
            ComponentStatus::Incompatible
        );
        assert!(matches!(
            manager.plan(
                &state,
                &id("better-files-example"),
                DesiredOperation::Install
            ),
            Err(ManagerError::Incompatible { .. })
        ));
    }

    #[test]
    fn stale_reviewed_plan_cannot_start() {
        let manager = Manager::new(catalog(), SystemProfile::default());
        let mut state = ManagerState::default();
        let component = id("better-monitor");
        let plan = manager
            .plan(&state, &component, DesiredOperation::Install)
            .unwrap();
        state.set_installed(id("better-manager"), "0.0.1", true);
        assert!(matches!(
            manager.begin(&mut state, plan),
            Err(ManagerError::StalePlan)
        ));
    }

    #[test]
    fn lifecycle_descriptors_are_never_part_of_steps_or_activity() {
        let manager = Manager::new(catalog(), SystemProfile::default());
        let state = ManagerState::default();
        let plan = manager
            .plan(&state, &id("better-monitor"), DesiredOperation::Install)
            .unwrap();
        let serialized = format!("{plan:?}");
        assert!(!serialized.contains("plan-local-apt-install"));
    }

    #[test]
    fn manager_errors_expose_stable_keys_instead_of_english_prose() {
        assert_eq!(
            ManagerError::StalePlan.to_string(),
            "manager.error.stale_plan"
        );
        assert_eq!(
            StateValidationError::UnsupportedSchemaVersion(2).to_string(),
            "manager.state.unsupported_schema:2"
        );
    }

    /// Ticket 110: what a stored theme loads as.
    fn settings_with(theme_field: &str) -> ManagerSettings {
        let text = format!(
            r#"{{"release_channel":"stable","locale":"system"{theme_field},"check_updates":true,"auto_download":false,"diagnostic_logs":true,"onboarding_complete":true,"component_filter":"all"}}"#
        );
        serde_json::from_str(&text).expect("the settings stay readable")
    }

    #[test]
    fn the_theme_follows_the_system_unless_one_was_stored() {
        assert_eq!(StoredTheme::default(), StoredTheme::System);
        assert_eq!(ManagerSettings::default().theme, StoredTheme::System);
        assert_eq!(ManagerState::default().settings.theme, StoredTheme::System);
        assert_eq!(StoredTheme::ALL[0], StoredTheme::default());
        // A state file from before the setting existed.
        assert_eq!(settings_with("").theme, StoredTheme::System);
        // A word or a value this version cannot read: the default, and the
        // rest of the settings are kept.
        let unknown = settings_with(r#","theme":"sepia""#);
        assert_eq!(unknown.theme, StoredTheme::System);
        assert!(unknown.onboarding_complete);
        assert_eq!(settings_with(r#","theme":3"#).theme, StoredTheme::System);
        assert_eq!(settings_with(r#","theme":null"#).theme, StoredTheme::System);
        // A stored choice stays. A dark written as the old default cannot be
        // told from a chosen one, so it stays dark too.
        assert_eq!(settings_with(r#","theme":"dark""#).theme, StoredTheme::Dark);
        assert_eq!(
            settings_with(r#","theme":"light""#).theme,
            StoredTheme::Light
        );
        assert_eq!(
            settings_with(r#","theme":"system""#).theme,
            StoredTheme::System
        );
        // And it is written back as the same word.
        let json = serde_json::to_string(&settings_with(r#","theme":"light""#)).unwrap();
        assert!(json.contains(r#""theme":"light""#), "{json}");
    }

    #[test]
    fn a_state_file_without_settings_follows_the_system() {
        let state: ManagerState =
            serde_json::from_str(r#"{"schema_version":2,"revision":4}"#).unwrap();
        assert_eq!(state.settings.theme, StoredTheme::System);
    }
}

/// Reading dpkg's own record without privilege, by the same rule
/// `manager-daemon`'s `dpkg_state` applies before it offers a repair: a
/// numbered entry in dpkg's journal (`updates/`), or a package whose status
/// is one of dpkg's unfinished states. Both files are world-readable, so a
/// window can say "a package installation was interrupted" without starting
/// the privileged service; the repair itself still goes through it.
pub mod dpkg_record {
    use std::path::Path;

    use crate::repair::{
        DpkgPackageStatus, InterruptedPackage, PROTOCOL_VERSION, PackageSystemState,
    };

    /// Where dpkg keeps its record.
    pub const DPKG_ADMIN_DIR: &str = "/var/lib/dpkg";

    /// The most unfinished packages listed by name, as the service reports.
    const MAX_LISTED: usize = 64;

    /// What dpkg's record says, or `None` when its status file cannot be read
    /// (a machine without dpkg): nothing is claimed about a record that was
    /// not read.
    pub fn read(admin_dir: &Path) -> Option<PackageSystemState> {
        let status = std::fs::read(admin_dir.join("status")).ok()?;
        let (packages, omitted) = unfinished(&String::from_utf8_lossy(&status));
        Some(PackageSystemState {
            protocol_version: PROTOCOL_VERSION,
            journal_pending: journal_pending(&admin_dir.join("updates")),
            packages,
            omitted,
        })
    }

    fn unfinished(status: &str) -> (Vec<InterruptedPackage>, u32) {
        let mut packages = Vec::new();
        let mut omitted = 0_u32;
        for stanza in status.split("\n\n") {
            let mut name = None;
            let mut state = None;
            for line in stanza.lines() {
                if let Some(value) = line.strip_prefix("Package:") {
                    name = Some(value.trim());
                } else if let Some(value) = line.strip_prefix("Status:") {
                    state = value
                        .split_whitespace()
                        .nth(2)
                        .and_then(DpkgPackageStatus::from_dpkg);
                }
            }
            let (Some(name), Some(state)) = (name, state) else {
                continue;
            };
            if packages.len() < MAX_LISTED {
                packages.push(InterruptedPackage {
                    package: name.to_string(),
                    status: state,
                });
            } else {
                omitted = omitted.saturating_add(1);
            }
        }
        (packages, omitted)
    }

    /// A numbered file in `updates/` is a journal entry dpkg has not folded
    /// back into its status file. Anything else there (a `tmp.i`) is not.
    fn journal_pending(updates: &Path) -> bool {
        std::fs::read_dir(updates).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.is_empty() && name.chars().all(|c| c.is_ascii_digit())
            })
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn scratch(label: &str) -> std::path::PathBuf {
            let root = std::env::temp_dir().join(format!(
                "better-os-dpkg-record-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            root
        }

        fn admin(label: &str, status: &str, updates: &[&str]) -> std::path::PathBuf {
            let dir = scratch(label);
            std::fs::write(dir.join("status"), status).unwrap();
            std::fs::create_dir(dir.join("updates")).unwrap();
            for name in updates {
                std::fs::write(dir.join("updates").join(name), "").unwrap();
            }
            dir
        }

        const AT_REST: &str = "Package: libc6\nStatus: install ok installed\n\n\
            Package: old-thing\nStatus: deinstall ok config-files\n";

        #[test]
        fn a_record_at_rest_needs_no_repair() {
            let dir = admin("rest", AT_REST, &["tmp.i"]);
            let state = read(&dir).unwrap();
            assert!(!state.needs_repair(), "{state:?}");
        }

        #[test]
        fn a_numbered_journal_entry_needs_repair() {
            let dir = admin("journal", AT_REST, &["0001"]);
            let state = read(&dir).unwrap();
            assert!(state.journal_pending);
            assert!(state.needs_repair());
        }

        #[test]
        fn an_unfinished_package_needs_repair_and_is_named() {
            let dir = admin(
                "unfinished",
                "Package: better-monitor\nStatus: install ok half-configured\n\n\
                 Package: man-db\nStatus: install ok triggers-pending\n",
                &[],
            );
            let state = read(&dir).unwrap();
            assert!(state.needs_repair());
            let names: Vec<&str> = state.packages.iter().map(|p| p.package.as_str()).collect();
            assert_eq!(names, ["better-monitor", "man-db"]);
        }

        #[test]
        fn no_status_file_claims_nothing() {
            let dir = scratch("missing");
            assert!(read(&dir).is_none());
        }
    }
}
