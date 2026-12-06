use crate::app::ComponentTranslation;
use crate::i18n::{Locale, copy};
use better_core::{ComponentIcon, ComponentId, ComponentManifest, ComponentType};
use manager_core::catalog::{CatalogDegradation, CatalogStatus};
use manager_core::{
    ComponentRecord, ComponentStatus, DriftKind, FailureRecord, HealthState, InstallProvenance,
    RestartRequirement, SystemProfile,
};

/// The one line the Updates and Apps screens show about the version list:
/// when it was last checked, and what is wrong with it, if anything.
///
/// It is built here, with no GPUI in sight, because whether a list is
/// presented as current or as possibly outdated is a decision and not a
/// rendering detail. The screen draws what this says. Where the list came
/// from is not repeated beside its age (ticket 111): a list fetched just now
/// was "downloaded just now · updated moments ago", the same fact twice, and
/// a list that is not the published one already says so in its warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogLine {
    /// When the version list was last checked online, or that it never was.
    pub(crate) age: String,
    /// What is wrong with it, if anything. `None` means it was fetched in full
    /// during this session.
    pub(crate) warning: Option<&'static str>,
    /// How many manifests the last refresh refused.
    pub(crate) rejected: usize,
}

impl CatalogLine {
    pub(crate) fn present(locale: Locale, status: &CatalogStatus, now_unix_seconds: u64) -> Self {
        let c = copy(locale);
        Self {
            age: match status.fetched_at_unix_seconds {
                None => c.catalog_never_updated.to_string(),
                Some(fetched_at) => age_phrase(locale, now_unix_seconds.saturating_sub(fetched_at)),
            },
            warning: status.degraded.map(|degradation| match degradation {
                CatalogDegradation::NeverRefreshed => c.catalog_degraded_never,
                CatalogDegradation::RefreshFailedUsingCache => c.catalog_degraded_failed_cache,
                CatalogDegradation::RefreshFailedUsingBuiltIn => c.catalog_degraded_failed_built_in,
                CatalogDegradation::PartiallyRefreshed => c.catalog_degraded_partial,
            }),
            rejected: status.rejections.len(),
        }
    }

    /// The count of refused manifests, as a line, when there were any.
    pub(crate) fn rejected_line(&self, locale: Locale) -> Option<String> {
        let c = copy(locale);
        match self.rejected {
            0 => None,
            1 => Some(c.catalog_rejected_one.to_string()),
            n => Some(c.catalog_rejected.replace("{n}", &n.to_string())),
        }
    }
}

/// When the list was last checked, in the coarsest unit that still says
/// something. A clock that ran backwards produces "just now" rather than a
/// negative age.
fn age_phrase(locale: Locale, seconds: u64) -> String {
    let c = copy(locale);
    let (one, many, value) = match seconds {
        0..=59 => return c.catalog_updated_just_now.to_string(),
        60..=3599 => (
            c.catalog_updated_minute,
            c.catalog_updated_minutes,
            seconds / 60,
        ),
        3600..=86_399 => (
            c.catalog_updated_hour,
            c.catalog_updated_hours,
            seconds / 3600,
        ),
        _ => (
            c.catalog_updated_day,
            c.catalog_updated_days,
            seconds / 86_400,
        ),
    };
    if value == 1 {
        one.to_string()
    } else {
        many.replace("{n}", &value.to_string())
    }
}

/// "8 components have new versions": a count always says what it counts.
pub(crate) fn update_count(locale: Locale, count: usize) -> String {
    let c = copy(locale);
    if count == 1 {
        c.update_check_found_one.to_string()
    } else {
        c.update_check_found.replace("{n}", &count.to_string())
    }
}

/// The version of the manager this window is, taken from the package it was
/// built from. There is no second place to keep it in step with.
pub(crate) const MANAGER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where this build's own source lives. Shown as text rather than as a link:
/// nothing in this window opens a browser, and a line that looked clickable and
/// did nothing would be worse than one that does not pretend.
pub(crate) const PROJECT_REPOSITORY: &str = "https://github.com/TimLai666/better-os";

/// What the Updates page's summary card says.
///
/// The check is a catalog refresh followed by a recount, so its result can only
/// be one of four things: it is running, the refresh the person asked for did
/// not reach the published catalog, or the count is what it is. The refresh
/// the window runs at launch is a check too, so a count is shown as the answer
/// without waiting for a click; how old the list behind it is goes on the line
/// under it. A refresh that came back partly refused is not a failure — the
/// newer manifests were adopted — and the list's own warning says what was
/// refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UpdateCheck {
    Running,
    /// The refresh fell back to the cache or to the built-in catalog. Carries
    /// that state's own sentence, so the person is told which list they are
    /// looking at rather than only that something went wrong.
    Failed(&'static str),
    /// How many components have a newer version, as a sentence.
    Found(String),
    /// Nothing to update, according to a list fetched in full or in part.
    UpToDate,
    /// Nothing to update in the list on screen, which is not the published
    /// one (never fetched, or the fetch failed). "Up to date" would claim
    /// more than that list can say.
    NoneInCurrentList,
}

impl UpdateCheck {
    pub(crate) fn present(
        locale: Locale,
        requested: bool,
        running: bool,
        status: &CatalogStatus,
        updates: usize,
    ) -> Self {
        let c = copy(locale);
        if running {
            return Self::Running;
        }
        let failed = match status.degraded {
            Some(CatalogDegradation::NeverRefreshed) => Some(c.catalog_degraded_never),
            Some(CatalogDegradation::RefreshFailedUsingCache) => {
                Some(c.catalog_degraded_failed_cache)
            }
            Some(CatalogDegradation::RefreshFailedUsingBuiltIn) => {
                Some(c.catalog_degraded_failed_built_in)
            }
            Some(CatalogDegradation::PartiallyRefreshed) | None => None,
        };
        match failed {
            // Only a check the person asked for is reported as failed; at
            // launch the count stands, with the list's warning under it.
            Some(reason) if requested => Self::Failed(reason),
            _ if updates > 0 => Self::Found(update_count(locale, updates)),
            Some(_) => Self::NoneInCurrentList,
            None => Self::UpToDate,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    /// The page the control center opens on (spec section 3).
    Home,
    /// Pages later tickets build: System (86), Touchpad (88), Keep awake
    /// (87), and Fixes (90).
    System,
    /// What a window asking for attention does (ticket 106).
    WindowAttention,
    Touchpad,
    KeepAwake,
    Fixes,
    Components,
    ComponentDetail(ComponentId),
    Defaults,
    DefaultsComponent(ComponentId),
    DefaultsReview,
    DefaultsResults,
    /// Apps › Updates. A change starts at once from here and shows its
    /// progress and result on its rows; there is no review, installing, or
    /// result page (owner, 2026-11-15).
    Updates,
    Health,
    Activity,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailTab {
    Overview,
    Versions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivityFilter {
    All,
    Success,
    Warning,
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComponentKind {
    Replacement,
    Enhancement,
    Diagnostic,
}

impl From<ComponentType> for ComponentKind {
    fn from(value: ComponentType) -> Self {
        match value {
            ComponentType::Replacement => Self::Replacement,
            ComponentType::Enhancement => Self::Enhancement,
            ComponentType::Diagnostic => Self::Diagnostic,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComponentInfo {
    pub(crate) core_id: ComponentId,
    /// Shipped translation when this build carries one, otherwise the name the
    /// manifest declares.
    pub(crate) name: String,
    /// One line of purpose. Empty when neither a translation nor the manifest
    /// declares one, which the presentation layer shows as undeclared rather
    /// than guessing from the component ID.
    pub(crate) summary: String,
    pub(crate) detail: String,
    pub(crate) icon: ComponentIcon,
    /// What is actually installed on this machine, as far as the manager knows.
    /// `None` means nothing is — never "the version the catalog offers".
    pub(crate) installed_version: Option<String>,
    /// Who installed it. A component apt put there carries no artifact and no
    /// restore snapshot, and the screen says so instead of implying otherwise.
    pub(crate) provenance: InstallProvenance,
    /// The attempt that failed, when one did. Kept whole so the component page
    /// can show the stage, the evidence, and the service's own words rather
    /// than a bare tag.
    pub(crate) failure: Option<FailureRecord>,
    /// Set when this machine and the record disagree in a direction the manager
    /// will not resolve on its own. Reconciliation adopts a host that is ahead;
    /// everything else lands here and blocks planning until a person decides.
    pub(crate) drift: Option<DriftKind>,
    pub(crate) enabled: bool,
    pub(crate) available_version: String,
    pub(crate) state: ComponentStatus,
    pub(crate) health: HealthState,
    pub(crate) restart_requirement: RestartRequirement,
    pub(crate) restore_available: bool,
    pub(crate) kind: ComponentKind,
    pub(crate) replaces: Vec<String>,
    /// Installed or removed, never turned off (`remove_to_turn_off`).
    pub(crate) remove_to_turn_off: bool,
    pub(crate) enhances: Vec<String>,
    pub(crate) paths: Vec<String>,
    pub(crate) release_notes: Vec<String>,
    /// The health checks its manifest declares, by name.
    pub(crate) health_checks: Vec<String>,
    /// Whether it declares a default it can own, which is what puts the
    /// "Default apps" card on its page.
    pub(crate) declares_defaults: bool,
    /// Whether its manifest names personal data the uninstall check box
    /// would delete (`manager_core::personal_data`).
    pub(crate) has_personal_data: bool,
}

/// The drift card's words. Three sentences, in the order a person needs them:
/// what is wrong, which two things disagree, and what it costs until it is
/// resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DriftNotice {
    pub(crate) title: &'static str,
    pub(crate) detail: String,
    pub(crate) consequence: &'static str,
}

impl ComponentInfo {
    /// Builds the row a catalog component is presented as. Name and purpose
    /// come from the shipped translation when one exists and from the manifest
    /// otherwise, so a component this build has never heard of still renders
    /// with its own declared identity.
    pub(crate) fn present(
        manifest: &ComponentManifest,
        record: Option<&ComponentRecord>,
        state: ComponentStatus,
        translation: Option<ComponentTranslation>,
    ) -> Self {
        let summary = match (translation, manifest.summary.as_deref()) {
            (Some(translation), _) => translation.summary.to_string(),
            (None, Some(summary)) => summary.to_string(),
            (None, None) => String::new(),
        };
        Self {
            core_id: manifest.id.clone(),
            name: translation
                .map(|translation| translation.name.to_string())
                .unwrap_or_else(|| manifest.display_name.clone()),
            detail: translation
                .map(|translation| translation.detail.to_string())
                .unwrap_or_else(|| summary.clone()),
            summary,
            icon: manifest.icon,
            installed_version: record.and_then(|record| record.installed_version.clone()),
            provenance: record.map(|record| record.provenance).unwrap_or_default(),
            failure: record.and_then(|record| record.failure.clone()),
            drift: record.and_then(|record| record.drift.clone()),
            enabled: record.is_some_and(|record| record.enabled),
            available_version: manifest.version.to_string(),
            state,
            health: record.map(|record| record.health).unwrap_or_default(),
            restart_requirement: RestartRequirement::from(manifest.restart),
            restore_available: record
                .and_then(|record| record.restore_snapshot.as_ref())
                .is_some(),
            kind: manifest.component_type.clone().into(),
            replaces: manifest.replaces.clone(),
            remove_to_turn_off: manifest.remove_to_turn_off,
            enhances: manifest.enhances.clone(),
            paths: manifest.paths.clone(),
            release_notes: manifest.release_notes.clone(),
            health_checks: manifest.health_checks.clone(),
            declares_defaults: !manifest.default_integrations.is_empty(),
            has_personal_data: manager_core::personal_data::has_personal_data(manifest.id.as_str()),
        }
    }

    /// What is installed, in the user's words.
    ///
    /// The component page used to render [`Self::version_label`] under an
    /// "Installed version" heading, which meant a component that was never
    /// installed reported the catalog's version as its own. `not_installed` is
    /// the only honest answer there.
    pub(crate) fn installed_label(&self, not_installed: &'static str) -> String {
        self.installed_version
            .clone()
            .unwrap_or_else(|| not_installed.to_string())
    }

    /// What the window says about a component whose record and machine
    /// disagree: which two things disagree, and what that costs.
    ///
    /// Built here rather than in the render function because deciding that a
    /// component cannot be planned for, and saying which direction the
    /// disagreement runs in, is a decision and not a rendering detail.
    pub(crate) fn drift_notice(&self, locale: Locale) -> Option<DriftNotice> {
        let c = copy(locale);
        let recorded = self.installed_label(c.not_installed);
        let detail = match self.drift.as_ref()? {
            DriftKind::MissingOnHost => c.drift_missing_on_host.replace("{recorded}", &recorded),
            DriftKind::VersionMismatch { host } => c
                .drift_version_mismatch
                .replace("{host}", host)
                .replace("{recorded}", &recorded),
        };
        Some(DriftNotice {
            title: c.drift_title,
            detail,
            consequence: c.drift_blocks_planning,
        })
    }

    /// Whether something outside Better Manager put this component here.
    pub(crate) fn installed_outside_manager(&self) -> bool {
        self.installed_version.is_some() && self.provenance == InstallProvenance::Dpkg
    }

    /// The version line on a component card.
    ///
    /// A bare catalog version beside a red tag reads as "this installed version
    /// is broken", so a component with nothing installed says so first and
    /// offers the catalog version second.
    pub(crate) fn version_label(&self, not_installed: &'static str) -> String {
        match self.installed_version.as_deref() {
            Some(current) if current != self.available_version => {
                format!("{current} → {}", self.available_version)
            }
            Some(current) => current.to_string(),
            None => format!("{not_installed} · {}", self.available_version),
        }
    }
}

/// The release and distribution a profile carries when the host could not be
/// identified at all. `SystemProfile::unidentified` writes it.
#[cfg_attr(not(test), allow(dead_code))]
const UNKNOWN: &str = "unknown";

/// The one line the window footer shows about the machine.
///
/// A Zorin host is two facts, and the footer used to show them as one: it
/// printed the distribution ID beside the resolved Ubuntu release, so a Zorin
/// OS 18 machine read as "zorin 24.04" — a Zorin version that does not exist.
/// This keeps them apart. The host's own name and badge come first, the Ubuntu
/// base it is built on second, and a plain Ubuntu machine has only one fact to
/// show and shows it alone.
// System › About this PC shows this line (ticket 86).
pub(crate) fn host_line(profile: &SystemProfile, base_word: &str) -> String {
    let base_is_known = profile.release != UNKNOWN;
    match (&profile.distribution_label, base_is_known) {
        // A derivative: its own identity, then the base its packages come from.
        (Some(label), true) if profile.distribution != "ubuntu" => {
            format!("{label} · Ubuntu {} {base_word}", profile.release)
        }
        // Plain Ubuntu, or a derivative whose base was never resolved.
        (Some(label), _) => label.clone(),
        // The host named itself nothing. Whatever was resolved is all there is.
        (None, true) => format!("Ubuntu {}", profile.release),
        (None, false) => profile.distribution.clone(),
    }
}

/// The sentence under an unorderable-version doctor finding: which version
/// dpkg reports, that the component is therefore not managed, and how to
/// bring it under management. `None` for every other kind of check.
pub(crate) fn unorderable_detail(
    locale: Locale,
    check: &manager_core::DoctorCheck,
) -> Option<String> {
    if check.kind != manager_core::DoctorCheckKind::UnorderableHostVersion {
        return None;
    }
    let component = check.component.as_ref()?;
    let version = check.host_version.as_deref()?;
    Some(
        copy(locale)
            .unorderable_version_detail
            .replace("{component}", component.as_str())
            .replace("{version}", version),
    )
}

/// What the Health screen says about a dpkg run a crash interrupted: a title,
/// one line per thing dpkg left unfinished, and what it costs until repaired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackageSystemNotice {
    pub(crate) title: &'static str,
    pub(crate) lines: Vec<String>,
    pub(crate) consequence: &'static str,
}

/// Builds the notice, or `None` when dpkg has nothing unfinished.
///
/// Package names and statuses are dpkg's own words, untranslated: they are
/// what a person would search for, and what an administrator would type.
pub(crate) fn package_system_notice(
    locale: Locale,
    state: &manager_core::repair::PackageSystemState,
) -> Option<PackageSystemNotice> {
    if !state.needs_repair() {
        return None;
    }
    let c = copy(locale);
    let mut lines = Vec::new();
    if state.journal_pending {
        lines.push(c.package_system_journal.to_string());
    }
    lines.extend(
        state
            .packages
            .iter()
            .map(|package| format!("{} ({})", package.package, package.status.as_dpkg())),
    );
    if state.omitted > 0 {
        lines.push(
            c.package_system_more
                .replace("{count}", &state.omitted.to_string()),
        );
    }
    Some(PackageSystemNotice {
        title: c.package_system_title,
        lines,
        consequence: c.package_system_blocks,
    })
}

/// The sentence the Health screen shows after a repair.
pub(crate) fn repair_result_line(
    locale: Locale,
    result: &manager_core::repair::RepairResult,
) -> &'static str {
    use manager_core::repair::RepairResult;
    let c = copy(locale);
    match result {
        RepairResult::Repaired => c.repair_result_repaired,
        RepairResult::StillInterrupted => c.repair_result_still_interrupted,
        RepairResult::NothingToRepair => c.repair_result_nothing,
        RepairResult::Failed { .. } => c.repair_result_failed,
    }
}

/// What the Updates screen offers about the privileged service (ticket 124,
/// ADR 0028).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServiceNotice {
    pub(crate) title: &'static str,
    pub(crate) body: String,
    pub(crate) action: Option<ServiceAction>,
    /// The handoff recorded a failure.
    pub(crate) failed: bool,
}

/// The one button the notice carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ServiceAction {
    /// Better Manager's own update carries the service (and, for a service of
    /// 0.2.12 or older, the handoff).
    UpdateManager,
    /// Better Manager is current; the service goes as a missing companion.
    AddCompanions,
}

/// The notice, from what dpkg says about the service, what Better Manager is
/// missing, whether Better Manager itself has an update, and what the handoff
/// last wrote. `None` when the service needs nothing.
pub(crate) fn service_notice(
    locale: Locale,
    generation: manager_core::exec::ServiceGeneration,
    manager_gaps: &[manager_core::CompanionGap],
    manager_update: bool,
    waiting_companions: &[String],
    handoff: Option<&manager_core::exec::HandoffStatus>,
) -> Option<ServiceNotice> {
    use manager_core::exec::{HandoffStatus, SERVICE_PACKAGE, ServiceGeneration};
    let c = copy(locale);
    if let Some(status) = handoff
        && status.in_progress()
    {
        return Some(ServiceNotice {
            title: c.service_update_running_title,
            body: c.service_update_running_body.to_string(),
            action: None,
            failed: false,
        });
    }
    let service_gap = manager_gaps
        .iter()
        .any(|gap| gap.package == SERVICE_PACKAGE);
    // An update of Better Manager carries the service as its own step to any
    // service that takes it, and only an old one needs saying.
    let old_service = matches!(
        generation,
        ServiceGeneration::Legacy | ServiceGeneration::Stepwise
    );
    if !service_gap && !(manager_update && old_service) {
        return None;
    }
    let mut packages: Vec<String> = manager_gaps
        .iter()
        .map(|gap| gap.package.clone())
        .chain(waiting_companions.iter().cloned())
        .filter(|package| package != SERVICE_PACKAGE)
        .collect();
    packages.dedup();
    let packages = if packages.is_empty() {
        SERVICE_PACKAGE.to_string()
    } else {
        packages.join(", ")
    };
    let (body, action) = match (generation, manager_update) {
        (ServiceGeneration::Legacy, true) => (
            c.service_update_handoff_body,
            Some(ServiceAction::UpdateManager),
        ),
        // Better Manager is current: the missing adapter carries the handoff
        // again (ADR 0028). With nothing missing, nothing can.
        (ServiceGeneration::Legacy, false)
            if manager_gaps.iter().any(|gap| {
                gap.package == manager_core::exec::HANDOFF_CARRIER
                    && manager_core::exec::carries_handoff(&gap.wanted_version)
            }) =>
        {
            (
                c.service_update_retry_body,
                Some(ServiceAction::AddCompanions),
            )
        }
        (ServiceGeneration::Legacy, false) => (c.service_update_blocked_body, None),
        (_, true) => (c.service_update_body, Some(ServiceAction::UpdateManager)),
        (_, false) => (c.service_update_body, Some(ServiceAction::AddCompanions)),
    };
    let body = body.replace("{packages}", &packages);
    Some(match handoff {
        Some(HandoffStatus::Failed { reason }) => ServiceNotice {
            title: c.service_update_failed_title,
            body: format!("{reason}\n{body}"),
            action,
            failed: true,
        },
        _ => ServiceNotice {
            title: c.service_update_title,
            body,
            action,
            failed: false,
        },
    })
}

/// The sentence under a missing-companion doctor finding. `None` for every
/// other kind of check.
pub(crate) fn companion_detail(
    locale: Locale,
    check: &manager_core::DoctorCheck,
) -> Option<String> {
    if check.kind != manager_core::DoctorCheckKind::CompanionMissing {
        return None;
    }
    let c = copy(locale);
    let component = check.component.as_ref()?;
    let package = check.package.as_deref()?;
    Some(match &check.host_version {
        Some(version) => c
            .companion_older_detail
            .replace("{component}", component.as_str())
            .replace("{package}", package)
            .replace("{version}", version),
        None => c
            .companion_missing_detail
            .replace("{component}", component.as_str())
            .replace("{package}", package),
    })
}
