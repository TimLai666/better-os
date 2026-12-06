mod defaults;

use better_core::ComponentId;
use clap::{Parser, Subcommand, ValueEnum};
use manager_core::catalog::{CatalogStatus, now_unix_seconds, refresh as refresh_catalog};
use manager_core::exec::{
    MockDriver, MockRestoreOutcome, RealDriver, RunnerEvent, StageDriver, StageProgress,
    TransactionRunner,
};
use manager_core::repair::{self, PackageSystemState, RepairReport, RepairResult};
use manager_core::{
    DesiredOperation, DiskSpaceCheck, DoctorCheck, DoctorCheckKind, ExecutionMode,
    InstallProvenance, Manager, ManagerState, MockOutcome, OperationProgress, OperationStage,
    TransactionPlan,
};
use manager_platform::catalog_fetch::HttpManifestFetcher;
use manager_platform::download::{ArtifactCache, HttpDownloader};
use manager_platform::dpkg::{DpkgProbe, PackageStateProbe};
use manager_platform::host::ClientPlatform;
use manager_platform::privileged::DbusPrivilegedExecutor;
use manager_platform::user_units::{SystemdUserUnitController, UserUnitController};
use manager_store::{JsonCatalogStore, JsonStore, StateStore, cache_refresh, start_catalog};
use std::path::PathBuf;

#[derive(Debug, Parser)]
// `version` prints this crate's own `CARGO_PKG_VERSION`, which is the workspace
// version every Better OS crate inherits. Without it `--version` was an unknown
// argument and the manager had no way of saying which build it is.
//
// `/usr/bin/better-manager` is the window, so this binary is installed as
// `better-manager-cli`. `bin_name` fixes that name in the usage line and in
// clap's errors; left to itself clap would print whatever the process was
// started as, which is `manager-cli` from a build tree.
#[command(
    name = "better-manager-cli",
    bin_name = "better-manager-cli",
    version,
    about = "Inspect, plan, and apply Better OS component lifecycle changes"
)]
struct Cli {
    /// Use a disposable JSON state file instead of the local default.
    #[arg(long, global = true)]
    state_path: Option<PathBuf>,
    /// Use a disposable catalog cache file instead of the local default.
    #[arg(long, global = true)]
    catalog_path: Option<PathBuf>,
    /// Whether lifecycle commands simulate or actually change this machine.
    ///
    /// Real is the default: a manager that quietly simulated would report a
    /// change that never happened. Without the privileged service the command
    /// says so and stops.
    #[arg(long, global = true, value_enum, env = "BETTER_MANAGER_EXECUTION", default_value_t = ExecutionArg::Real)]
    execution: ExecutionArg,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    List,
    /// Compare recorded component versions against what dpkg reports.
    ///
    /// Without a flag this only reports. `--adopt <id>` is the way out of a
    /// drift finding: it writes what dpkg says about that one component into
    /// the record, which is what unblocks planning for it.
    Reconcile {
        /// Take dpkg's answer about this component as the truth.
        #[arg(long, value_name = "ID")]
        adopt: Option<String>,
    },
    Validate,
    Status {
        id: Option<String>,
    },
    Plan {
        id: String,
        #[arg(value_enum, default_value_t = OperationArg::Install)]
        operation: OperationArg,
    },
    UpdateAll,
    Run {
        id: String,
        #[arg(value_enum, default_value_t = OperationArg::Install)]
        operation: OperationArg,
        /// Deterministically fail the mock operation at this stage.
        #[arg(long, value_enum)]
        fail_at: Option<StageArg>,
        /// With `remove`: leave the component's settings and history in
        /// place for a reinstall. Without it they are moved to the trash once
        /// the removal succeeded.
        #[arg(long)]
        keep_data: bool,
    },
    Continue {
        #[arg(long, value_enum)]
        fail_at: Option<StageArg>,
        /// At the final health check, report a partial or manual restore result.
        #[arg(long, value_enum)]
        restore_outcome: Option<RestoreOutcomeArg>,
    },
    Restore {
        id: String,
        #[arg(long, value_enum)]
        fail_at: Option<StageArg>,
        /// At the final health check, report a partial or manual restore result.
        #[arg(long, value_enum)]
        restore_outcome: Option<RestoreOutcomeArg>,
    },
    Cancel,
    Doctor,
    /// Finish a package installation a crash or power loss interrupted.
    ///
    /// Asks the privileged service what dpkg's own record says and, when dpkg
    /// left packages unfinished, asks it to run `dpkg --configure -a`. polkit
    /// asks for an administrator's password first. This command runs nothing
    /// itself, takes no package name, and passes nothing to dpkg.
    Repair {
        /// Only report whether a repair is needed; change nothing.
        #[arg(long)]
        check: bool,
    },
    Activity {
        #[arg(long)]
        clear: bool,
    },
    /// Inspect and refresh the component catalog this manager plans from.
    Catalog {
        #[command(subcommand)]
        command: CatalogCommand,
    },
    /// Inspect and change which component owns each declared system default.
    Defaults {
        #[command(flatten)]
        options: defaults::DefaultsOptions,
        #[command(subcommand)]
        command: defaults::DefaultsCommand,
    },
}

#[derive(Debug, Subcommand)]
enum CatalogCommand {
    /// Report where the catalog came from, when, and whether it may be stale.
    Status,
    /// Fetch the published manifests, validate them, and cache what was
    /// adopted. Nothing on the host is changed: this updates the catalog, not
    /// the machine.
    Refresh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum ExecutionArg {
    /// Walk the lifecycle deterministically without touching the machine.
    Mock,
    /// Download, verify, and apply through the privileged service.
    Real,
}

/// The platform this run plans against.
///
/// `--execution mock` keeps the fixed mock profile, so a simulation produces
/// the same walkthrough on any machine. A real run reads the host: a plan
/// names a package built for exactly one Ubuntu release and one architecture,
/// and the privileged service checks that target against the machine.
fn platform_for(execution: ExecutionArg) -> ClientPlatform {
    match execution {
        ExecutionArg::Mock => ClientPlatform::demo(),
        ExecutionArg::Real => ClientPlatform::host(),
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum OperationArg {
    Install,
    Update,
    Enable,
    Disable,
    Verify,
    Restore,
    Remove,
    /// Installs the companion packages an installed component is missing.
    AddCompanions,
}

impl From<OperationArg> for DesiredOperation {
    fn from(value: OperationArg) -> Self {
        match value {
            OperationArg::Install => Self::Install,
            OperationArg::Update => Self::Update,
            OperationArg::Enable => Self::Enable,
            OperationArg::Disable => Self::Disable,
            OperationArg::Verify => Self::Verify,
            OperationArg::Restore => Self::Restore,
            OperationArg::Remove => Self::Remove,
            OperationArg::AddCompanions => Self::AddCompanions,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum StageArg {
    Downloading,
    Installing,
    ApplyingSettings,
    CheckingHealth,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum RestoreOutcomeArg {
    Success,
    Partial,
    Manual,
}

impl From<RestoreOutcomeArg> for MockOutcome {
    fn from(value: RestoreOutcomeArg) -> Self {
        match value {
            RestoreOutcomeArg::Success => Self::Succeed,
            RestoreOutcomeArg::Partial => Self::RestorePartially,
            RestoreOutcomeArg::Manual => Self::RestoreRequiresManualRecovery,
        }
    }
}

impl From<StageArg> for OperationStage {
    fn from(value: StageArg) -> Self {
        match value {
            StageArg::Downloading => Self::Downloading,
            StageArg::Installing => Self::Installing,
            StageArg::ApplyingSettings => Self::ApplyingSettings,
            StageArg::CheckingHealth => Self::CheckingHealth,
        }
    }
}

fn store_for(path: Option<PathBuf>) -> JsonStore {
    path.map(JsonStore::at_path)
        .unwrap_or_else(JsonStore::from_default_path)
}

fn catalog_store_for(path: Option<PathBuf>) -> JsonCatalogStore {
    path.map(JsonCatalogStore::at_path)
        .unwrap_or_else(JsonCatalogStore::from_default_path)
}

/// Prints where the catalog came from and whether it may be behind the
/// published one. Both `catalog status` and `catalog refresh` end here, so the
/// two commands cannot describe the same state differently.
fn print_catalog_status(status: &CatalogStatus) {
    println!("catalog source: {}", status.source);
    println!(
        "catalog origin: {}",
        status.source_url.as_deref().unwrap_or("compiled in")
    );
    println!(
        "catalog fetched: {}",
        status
            .fetched_at_unix_seconds
            .map(|seconds| format!("{seconds} (seconds since the Unix epoch)"))
            .unwrap_or_else(|| "never".to_string())
    );
    match status.degraded {
        None => println!("catalog state: refreshed in this session"),
        Some(degradation) => println!("catalog state: may be outdated ({degradation})"),
    }
    for rejection in &status.rejections {
        println!("  rejected {rejection}");
    }
}

/// Plans one operation. A real run asks dpkg first, so a package it holds at a
/// version nothing can order is refused before a plan exists (ticket 69); a
/// simulation plans from its own state and never reads the host.
fn plan_for(
    manager: &Manager,
    state: &ManagerState,
    id: &ComponentId,
    operation: DesiredOperation,
    mode: ExecutionMode,
    probe: &dyn PackageStateProbe,
) -> Result<TransactionPlan, manager_core::ManagerError> {
    match mode {
        ExecutionMode::Mock => manager.plan_in_mode(state, id, operation, mode),
        ExecutionMode::Real => manager.plan_on_host(state, id, operation, mode, probe),
    }
}

/// One doctor check: its kind, status, and component on one line, as the
/// command has always printed them, and for a package dpkg holds at a version
/// the manager cannot order, the version and what to do about it.
fn doctor_lines(check: &DoctorCheck) -> Vec<String> {
    let mut lines = vec![format!(
        "{:?} {:?} {:?}",
        check.kind, check.status, check.component
    )];
    if let (DoctorCheckKind::UnorderableHostVersion, Some(component), Some(version)) =
        (check.kind, &check.component, &check.host_version)
    {
        lines.push(format!(
            "  {component} is installed at {version}, a version Better Manager cannot compare, \
             so it is not managed: nothing is installed, updated, or removed for it"
        ));
        lines.push(format!(
            "  to manage it here: remove it with `sudo apt remove {component}`, \
             then install it from Better Manager"
        ));
    }
    if let (DoctorCheckKind::CompanionMissing, Some(component), Some(package)) =
        (check.kind, &check.component, &check.package)
    {
        lines.push(match &check.host_version {
            Some(version) => {
                format!("  {component} needs {package} at its own version; dpkg has {version}")
            }
            None => format!("  {component} needs {package}, which is not installed"),
        });
        lines.push(format!(
            "  to add it: better-manager-cli run add-companions {component}"
        ));
    }
    lines
}

/// The login screen watch (ADR 0033, ticket 140) as `doctor` prints it: the
/// setting, what this boot's watch found, and every kept record, newest
/// first, with what was recorded and where the whole record is. Times are on
/// `zone`'s wall clock, the way the window shows them (ticket 146).
fn login_watch_lines(
    report: &manager_core::login_watch::Report,
    zone: better_core::local_time::TimeZone,
) -> Vec<String> {
    use better_core::local_time::calendar_time;
    use manager_core::login_watch::{LastBootOutcome, RestartOutcome, Setting};
    let setting = match report.setting {
        Setting::OnByDefault | Setting::On => "on",
        Setting::Off => "off (turned off in Better Manager)",
        Setting::Unreadable => "setting unreadable, so it does nothing",
    };
    let mut lines = vec![format!("login screen watch: {setting}")];
    if let Some(last) = &report.last_boot {
        let what = match &last.outcome {
            LastBootOutcome::LoginScreenAppeared { after_seconds } => {
                format!("the login screen appeared {after_seconds} s after GDM started")
            }
            LastBootOutcome::PersonPresent => {
                "someone was already logged in, so nothing was checked".to_string()
            }
            LastBootOutcome::Restarted => {
                "the login screen did not appear; see the record below".to_string()
            }
            LastBootOutcome::AlreadyHandled => {
                "already handled once this boot; never restarted twice".to_string()
            }
            LastBootOutcome::TurnedOff => "turned off, nothing checked".to_string(),
            LastBootOutcome::AutomaticLogin => {
                "GDM logs in automatically, so it is never restarted".to_string()
            }
            LastBootOutcome::SettingUnreadable => {
                "the setting could not be read, nothing checked".to_string()
            }
            LastBootOutcome::NoGdm {
                display_manager: Some(unit),
            } => format!("the display manager is {unit}, not GDM; nothing to watch"),
            LastBootOutcome::NoGdm {
                display_manager: None,
            } => "no display manager is installed; nothing to watch".to_string(),
            LastBootOutcome::GdmNotStarted { state } => {
                format!("GDM did not start in time ({state}); left to systemd")
            }
            LastBootOutcome::CouldNotWatch { details } => {
                format!("could not watch: {details}")
            }
            LastBootOutcome::Unknown => {
                "an outcome this version does not know (update Better Manager)".to_string()
            }
        };
        lines.push(format!(
            "  last startup checked {}: {what}",
            calendar_time(last.checked_at_unix_seconds, zone)
        ));
    }
    if report.events.is_empty() {
        lines.push("  no startup without a login screen is recorded".to_string());
    }
    for event in &report.events {
        let outcome = match &event.restart {
            RestartOutcome::Pending if report.interrupted(event) => {
                "Better OS asked for a restart and was interrupted before it could record how it ended"
                    .to_string()
            }
            RestartOutcome::LoginInProgress => {
                "GDM was in the middle of a login, so it was not restarted".to_string()
            }
            RestartOutcome::Recovered { after_seconds } => {
                format!("Better OS restarted it, and it appeared {after_seconds} s later")
            }
            RestartOutcome::StillMissing { waited_seconds } => format!(
                "Better OS restarted it, and it still had not appeared {waited_seconds} s later"
            ),
            RestartOutcome::RestartFailed { details } => {
                format!("Better OS could not restart it: {details}")
            }
            RestartOutcome::PersonAppeared => {
                "someone logged in before the restart, so it was not restarted".to_string()
            }
            RestartOutcome::AppearedBeforeRestart => {
                "it appeared just before the restart, so it was not restarted".to_string()
            }
            RestartOutcome::Pending => {
                "Better OS asked for a restart and its outcome was never recorded".to_string()
            }
            RestartOutcome::TextLoginUsed { stage, tty, .. } => format!(
                "The login screen couldn't be shown last time you started up ({}), so a text sign-in was used ({tty})",
                stage.english()
            ),
            RestartOutcome::LoginScreenRestarted {
                stage, restarts, ..
            } => format!(
                "The login screen had to be restarted {} last time you started up ({})",
                if *restarts >= 2 { "twice" } else { "once" },
                stage.english()
            ),
            RestartOutcome::Unknown => {
                "an outcome this version does not know (update Better Manager)".to_string()
            }
        };
        lines.push(
            if event.display_manager == manager_core::login_watch::LOGIN_SUPERVISOR_UNIT {
                // The Better OS login supervisor's record: its own words.
                format!(
                    "  {}: {outcome}, {} s after the login supervisor started",
                    calendar_time(event.detected_at_unix_seconds, zone),
                    event.waited_seconds
                )
            } else {
                format!(
                    "  {}: the login screen didn't appear {} s after GDM started; {outcome}",
                    calendar_time(event.detected_at_unix_seconds, zone),
                    event.waited_seconds
                )
            },
        );
        if !report.evidence_readable {
            continue;
        }
        let evidence = &event.evidence;
        let graphical = match evidence.seat0_can_graphical {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        let devices = if evidence.drm_devices.is_empty() {
            "none".to_string()
        } else {
            evidence.drm_devices.join(", ")
        };
        let failed = evidence
            .failed_units
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count();
        lines.push(format!(
            "    seat0 ready for graphics: {graphical} · display devices: {devices} · failed units: {failed}"
        ));
        for problem in &evidence.problems {
            lines.push(format!("    not recorded: {problem}"));
        }
    }
    if !report.events.is_empty() {
        let dir = manager_core::login_watch::Records::system().evidence_dir();
        lines.push(if report.evidence_readable {
            format!(
                "  full records, journal excerpts included: {}",
                dir.display()
            )
        } else {
            format!(
                "  the details, journal excerpts included, are for administrators: sudo ls {}",
                dir.display()
            )
        });
    }
    lines
}

/// How dpkg's record reads to a person: one heading line, then each package
/// dpkg left unfinished in dpkg's own words, then what to do about it.
fn package_system_lines(state: &PackageSystemState) -> Vec<String> {
    if !state.needs_repair() {
        return vec!["package system: nothing unfinished".to_string()];
    }
    let mut lines = vec!["package system: interrupted".to_string()];
    if state.journal_pending {
        lines.push("  dpkg's journal holds changes it has not finished applying".to_string());
    }
    for package in &state.packages {
        lines.push(format!(
            "  {} {}",
            package.package,
            package.status.as_dpkg()
        ));
    }
    if state.omitted > 0 {
        lines.push(format!("  and {} more", state.omitted));
    }
    lines.push(
        "  until it is repaired, no package can be installed, updated, or removed".to_string(),
    );
    lines.push("  to finish it: better-manager-cli repair".to_string());
    lines
}

/// Lines of output kept from each stream of the command the repair ran.
const REPAIR_TAIL_LINES: usize = 20;

fn tail_lines(text: &str) -> impl Iterator<Item = &str> {
    let lines = text.lines().collect::<Vec<_>>();
    let start = lines.len().saturating_sub(REPAIR_TAIL_LINES);
    lines.into_iter().skip(start)
}

/// What a repair did: the verdict first, then the command and the tail of what
/// it printed, then anything dpkg still has unfinished.
fn repair_report_lines(report: &RepairReport) -> Vec<String> {
    let mut lines = vec![match &report.result {
        RepairResult::Repaired => {
            "repaired: dpkg finished every package it had left unfinished".to_string()
        }
        RepairResult::StillInterrupted => {
            "not fully repaired: dpkg finished and left some packages unfinished".to_string()
        }
        RepairResult::NothingToRepair => {
            "nothing to repair: dpkg has nothing unfinished".to_string()
        }
        RepairResult::Failed { evidence } => format!(
            "repair failed: {}{}",
            evidence.key,
            evidence
                .detail
                .as_deref()
                .map(|detail| format!(" ({detail})"))
                .unwrap_or_default()
        ),
    }];
    for entry in &report.log {
        lines.push(format!(
            "ran: {} (exit {})",
            entry.argv.join(" "),
            entry.exit_code
        ));
        for (label, text) in [
            ("stdout", &entry.stdout_tail),
            ("stderr", &entry.stderr_tail),
        ] {
            if text.trim().is_empty() {
                continue;
            }
            lines.push(format!("  {label}:"));
            lines.extend(tail_lines(text).map(|line| format!("    {line}")));
        }
    }
    if matches!(report.result, RepairResult::Failed { .. }) {
        // The service runs dpkg inside its systemd sandbox, and a kernel or
        // initramfs hook can fail there and nowhere else (ADR 0014).
        lines.push(
            "  if it keeps failing, run the same command from a terminal: sudo dpkg --configure -a"
                .to_string(),
        );
    }
    if let Some(remaining) = report
        .remaining
        .as_ref()
        .filter(|remaining| remaining.needs_repair())
    {
        lines.extend(package_system_lines(remaining));
    }
    lines
}

fn load_state(
    store: &JsonStore,
    manager: &Manager,
) -> Result<ManagerState, Box<dyn std::error::Error>> {
    let outcome = store.load()?;
    if let Some(backup) = outcome.recovered_corrupt_state {
        println!("recovered malformed state into {}", backup.display());
    }
    manager.validate_state(&outcome.state)?;
    Ok(outcome.state)
}

fn print_plan(plan: &TransactionPlan) {
    println!(
        "review state revision {}: {} action(s)",
        plan.state_revision(),
        plan.steps().len()
    );
    println!(
        "transaction restart requirement: {:?}",
        plan.restart_requirement()
    );
    for step in plan.steps() {
        let before = step.before_version.as_deref().unwrap_or("not installed");
        let after = step.after_version.as_deref().unwrap_or("removed");
        println!(
            "{} {:?}: {} -> {}",
            step.component, step.operation, before, after
        );
        println!(
            "  dependencies: {}",
            if step.dependencies.is_empty() {
                "none".to_string()
            } else {
                step.dependencies
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        );
        println!(
            "  conflicts: {}",
            if step.conflicts.is_empty() {
                "none".to_string()
            } else {
                step.conflicts
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        );
        println!(
            "  replaces: {}",
            if step.replaces.is_empty() {
                "none".to_string()
            } else {
                step.replaces.join(", ")
            }
        );
        println!(
            "  enhances: {}",
            if step.enhances.is_empty() {
                "none".to_string()
            } else {
                step.enhances.join(", ")
            }
        );
        println!(
            "  paths: {}",
            if step.paths.is_empty() {
                "none".to_string()
            } else {
                step.paths.join(", ")
            }
        );
        println!("  restart requirement: {:?}", step.restart_requirement);
        println!(
            "  download size: {}",
            step.estimated_download_bytes
                .map(|bytes| bytes.to_string())
                .unwrap_or_else(|| "not declared by catalog".to_string())
        );
        println!(
            "  required disk space: {}",
            step.required_disk_bytes
                .map(|bytes| bytes.to_string())
                .unwrap_or_else(|| "not declared by catalog".to_string())
        );
        println!(
            "  release notes: {}",
            if step.release_notes.is_empty() {
                "not declared by catalog".to_string()
            } else {
                step.release_notes.join("; ")
            }
        );
        println!(
            "  restore available after apply: {}",
            step.rollback_available
        );
    }
    match plan.disk_space() {
        DiskSpaceCheck::NotRequired => println!("disk space check: not required"),
        DiskSpaceCheck::NotDeclared => {
            println!("disk space check: not declared by catalog or mock profile")
        }
        DiskSpaceCheck::Sufficient {
            required_bytes,
            available_bytes,
        } => println!("disk space check: {required_bytes} required, {available_bytes} available"),
    }
}

/// Everything a real transaction needs to reach the host.
///
/// Built before anything is written, so a missing daemon is reported while the
/// state still says nothing is in progress. Discovering it after `begin` would
/// leave a transaction recorded as started that never was.
type RealContext = (HttpDownloader, DbusPrivilegedExecutor);

/// Makes the recorded intent true when the command starts.
///
/// A component the manager records as installed and enabled is one the person
/// asked to run. The packages install their user units without enabling them,
/// so a machine that predates this pass carries a correct record and a stopped
/// service. Nothing is asked, because the record already is the answer: each
/// component whose units are not enabled and running has them enabled and
/// started, and the activity log says so.
///
/// It is a side errand of whatever command was asked for, so nothing it meets
/// stops that command: a failure is a warning on `messages` (standard error in
/// the product, so a command's own output stays clean), and the command runs.
/// Finishes the touchpad restore a removal with no session left, or drops it
/// when Better Touchpad is installed again (ticket 88). A side errand like
/// the others: what it meets is a line on `messages`.
fn finish_touchpad_restore(
    state: &ManagerState,
    packages: &dyn PackageStateProbe,
    finish: &dyn Fn(bool) -> Result<bool, String>,
    messages: &mut dyn std::io::Write,
) {
    // Installed again, through Better Manager or apt: the pending restore is
    // dropped. Unknown (dpkg unreadable): it waits for the next start.
    let Some(installed_again) =
        state.installed_by_record_or_dpkg(touchpad_platform::removal::PACKAGE, packages)
    else {
        return;
    };
    let _ = match finish(installed_again) {
        Ok(true) => writeln!(
            messages,
            "better-touchpad: the touchpad settings it changed were put back"
        ),
        Ok(false) => Ok(()),
        Err(error) => writeln!(
            messages,
            "warning: better-touchpad: the touchpad settings could not be put back yet: {error}"
        ),
    };
}

/// Turns on the GNOME Shell extensions of enabled components that are off
/// (ticket 88), a side errand like [`heal_user_units`]: what it meets is a
/// line on `messages` and never stops the command.
fn heal_shell_extensions(
    manager: &Manager,
    state: &ManagerState,
    packages: &dyn PackageStateProbe,
    extensions: &dyn manager_platform::shell_extensions::ShellExtensionController,
    messages: &mut dyn std::io::Write,
) {
    let Ok(report) = manager.heal_shell_extensions(state, packages, extensions) else {
        return;
    };
    for healing in report {
        let _ = match healing.failure {
            Some(failure) => writeln!(
                messages,
                "warning: {}: its GNOME Shell extension could not be turned on: {}",
                healing.component, failure.message
            ),
            None => writeln!(
                messages,
                "{}: turned on {} (takes effect at the next login)",
                healing.component,
                healing.turned_on.join(", ")
            ),
        };
    }
}

fn heal_user_units(
    manager: &Manager,
    state: &mut ManagerState,
    store: &JsonStore,
    packages: &dyn PackageStateProbe,
    units: &dyn UserUnitController,
    messages: &mut dyn std::io::Write,
) {
    let healed = match manager.heal_user_units(state, packages, units) {
        Ok(healed) => healed,
        Err(error) => {
            let _ = writeln!(
                messages,
                "warning: background services were not checked: {error}"
            );
            return;
        }
    };
    for healing in &healed {
        let _ = match &healing.failure {
            Some(_) if healing.masked => writeln!(
                messages,
                "warning: {}: {} is masked, so it was not started",
                healing.component,
                healing.units.join(", ")
            ),
            Some(failure) => writeln!(
                messages,
                "warning: could not start {}: {}: {}",
                healing.component, failure.unit, failure.message
            ),
            None => writeln!(
                messages,
                "started {}: {} (enabled again because Better Manager records the component as enabled)",
                healing.component,
                healing.units.join(", ")
            ),
        };
    }
    // Only a pass that acted changed the state; the activity log is part of
    // that state and would otherwise be lost when the process exits.
    if !healed.is_empty()
        && let Err(error) = store.save(state)
    {
        let _ = writeln!(
            messages,
            "warning: what was started could not be saved: {error}"
        );
    }
}

fn real_context(mode: ExecutionMode) -> Result<Option<RealContext>, Box<dyn std::error::Error>> {
    match mode {
        ExecutionMode::Mock => Ok(None),
        ExecutionMode::Real => Ok(Some((
            HttpDownloader::new(ArtifactCache::from_default_path()),
            DbusPrivilegedExecutor::connect()?,
        ))),
    }
}

fn advance_until_done(
    manager: &Manager,
    state: &mut ManagerState,
    store: &JsonStore,
    fail_at: Option<OperationStage>,
    restore_outcome: Option<MockOutcome>,
    mode: ExecutionMode,
    real: Option<RealContext>,
) -> Result<(), Box<dyn std::error::Error>> {
    let restore_outcome = match restore_outcome {
        Some(MockOutcome::RestorePartially) => MockRestoreOutcome::Partial,
        Some(MockOutcome::RestoreRequiresManualRecovery) => MockRestoreOutcome::ManualRecovery,
        _ => MockRestoreOutcome::Succeed,
    };

    // The real driver owns the component's user units too: starting them needs
    // no privilege, so it never crosses the daemon. Declared outside the match
    // so the borrow outlives the boxed driver.
    let user_units = SystemdUserUnitController::new();
    let extensions =
        manager_platform::shell_extensions::GsettingsShellExtensions::from_environment();
    let removal_hooks = manager_platform::removal_hooks::ProcessHookRunner::from_environment();
    let driver: Box<dyn StageDriver> = match &real {
        None => Box::new(MockDriver::new(fail_at, restore_outcome)),
        Some((downloader, executor)) => Box::new(
            RealDriver::new(
                downloader,
                executor,
                &manager_platform::dpkg::DpkgProbe,
                &better_core::package_health::SystemHealthProbe,
                uuid::Uuid::new_v4().to_string(),
                manager.profile().clone(),
            )
            .with_user_units(&user_units)
            .with_shell_extensions(&extensions)
            .with_removal_hooks(&removal_hooks),
        ),
    };
    let mut runner = TransactionRunner::new(manager, driver, store);

    let progress = runner.run(state, &mut |event| match event {
        RunnerEvent::StageEntered(stage) => println!("stage: {stage:?}"),
        RunnerEvent::Progress(StageProgress::Downloading {
            component,
            received_bytes,
            total_bytes,
        }) => match total_bytes {
            Some(total) => println!("  downloading {component}: {received_bytes}/{total} bytes"),
            None => println!("  downloading {component}: {received_bytes} bytes"),
        },
        _ => {}
    })?;

    let label = match mode {
        ExecutionMode::Mock => "mock operation",
        ExecutionMode::Real => "operation",
    };
    match progress {
        OperationProgress::Finished { operation } => {
            println!("{label} finished: {operation:?}");
        }
        OperationProgress::Failed { failure } => {
            println!(
                "{label} failed at {:?}: {}{}",
                failure.stage,
                failure.evidence,
                failure
                    .detail
                    .map(|detail| format!(" ({detail})"))
                    .unwrap_or_default()
            );
        }
        OperationProgress::InProgress { stage } => {
            println!("{label} is still at {stage:?}");
        }
    }
    Ok(())
}

fn run_plan(
    manager: &Manager,
    state: &mut ManagerState,
    store: &JsonStore,
    plan: TransactionPlan,
    fail_at: Option<OperationStage>,
    restore_outcome: Option<MockOutcome>,
    mode: ExecutionMode,
) -> Result<(), Box<dyn std::error::Error>> {
    // Reaching the host is arranged first: if it cannot be reached, nothing
    // should have been recorded as started.
    let real = real_context(mode)?;
    print_plan(&plan);
    manager.begin(state, plan)?;
    store.save(state)?;
    advance_until_done(manager, state, store, fail_at, restore_outcome, mode, real)
}

/// Whether a removal left nothing installed and nothing failed.
fn removed(state: &ManagerState, id: &ComponentId) -> bool {
    state.active_operation.is_none()
        && state
            .component(id)
            .is_none_or(|record| record.installed_version.is_none() && record.failure.is_none())
}

/// Moves the removed component's personal data to the trash, by the rule
/// `manager_core::personal_data` decides. A simulation only says what it
/// would move: it changes nothing on this machine.
fn remove_personal_data(manager: &Manager, id: &ComponentId, mode: ExecutionMode) {
    let Some(manifest) = manager.manifests().find(|manifest| &manifest.id == id) else {
        return;
    };
    for refused in manager_core::personal_data::refused_manifest_paths(id.as_str(), &manifest.paths)
    {
        eprintln!("{}", refused.log_line(id.as_str()));
    }
    let paths = manager_core::personal_data::owned_by(id.as_str());
    if paths.is_empty() {
        return;
    }
    if mode == ExecutionMode::Mock {
        for path in &paths {
            println!("would move to the trash: ~/{}", path.path);
        }
        return;
    }
    let Some((home, trash)) = manager_platform::personal_data::home_and_trash() else {
        eprintln!("settings and history kept: no home directory");
        return;
    };
    let relative: Vec<&str> = paths.iter().map(|entry| entry.path).collect();
    let report =
        manager_platform::personal_data::move_personal_data_to_trash(&home, &relative, &trash);
    for path in &report.trashed {
        println!("moved to the trash: {}", path.display());
    }
    for (path, reason) in &report.failed {
        eprintln!("could not move to the trash: {} ({reason})", path.display());
    }
}

/// Resolves the requested execution mode, refusing combinations that would
/// misrepresent what is about to happen.
fn execution_mode(
    requested: ExecutionArg,
    has_fail_at: bool,
    has_restore_outcome: bool,
) -> Result<ExecutionMode, Box<dyn std::error::Error>> {
    match requested {
        ExecutionArg::Mock => Ok(ExecutionMode::Mock),
        ExecutionArg::Real if has_fail_at || has_restore_outcome => {
            // Scripting an outcome only means something for a simulation. A
            // real run reports what the machine did.
            Err(Box::new(std::io::Error::other(
                "manager.error.mock_flag_in_real_mode",
            )))
        }
        ExecutionArg::Real => Ok(ExecutionMode::Real),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let catalog_store = catalog_store_for(cli.catalog_path);
    // The cached catalog if a previous refresh left a usable one, and the
    // compiled-in manifests otherwise. Nothing is fetched here: a command that
    // was not asked to refresh does not go to the network.
    let (catalog, catalog_status) = start_catalog(&catalog_store);
    // An unsupported host stops the command here rather than letting it plan
    // for a release this machine is not running. `--execution mock` still
    // works everywhere, which is what a walkthrough on an unsupported machine
    // is for.
    let manager = Manager::probe(catalog.clone(), &platform_for(cli.execution))?;
    let store = store_for(cli.state_path);
    let mut state = load_state(&store, &manager)?;
    // A demo run reports a fabrication and touches nothing, so only a real
    // start heals.
    if cli.execution == ExecutionArg::Real {
        heal_user_units(
            &manager,
            &mut state,
            &store,
            &DpkgProbe,
            &SystemdUserUnitController::new(),
            &mut std::io::stderr(),
        );
        heal_shell_extensions(
            &manager,
            &state,
            &DpkgProbe,
            &manager_platform::shell_extensions::GsettingsShellExtensions::from_environment(),
            &mut std::io::stderr(),
        );
        if !better_core::test_guard::is_on() {
            finish_touchpad_restore(
                &state,
                &DpkgProbe,
                &touchpad_platform::removal::finish_pending_in_session,
                &mut std::io::stderr(),
            );
        }
    }

    match cli.command {
        Command::List => {
            for manifest in manager.manifests() {
                println!(
                    "{} {} {:?}",
                    manifest.id, manifest.display_name, manifest.component_type
                );
            }
        }
        Command::Validate => println!("valid: {} component manifests", manager.manifests().count()),
        Command::Status { id } => {
            let ids = id
                .into_iter()
                .map(ComponentId::new)
                .collect::<Result<Vec<_>, _>>()?;
            for manifest in manager
                .manifests()
                .filter(|manifest| ids.is_empty() || ids.contains(&manifest.id))
            {
                let record = state.component(&manifest.id);
                println!(
                    "{} {:?} version={} enabled={} health={:?}",
                    manifest.id,
                    manager.status(&state, &manifest.id)?,
                    record
                        .and_then(|record| record.installed_version.as_deref())
                        .unwrap_or("not installed"),
                    record.is_some_and(|record| record.enabled),
                    record.map(|record| record.health)
                );
            }
        }
        Command::Plan { id, operation } => {
            let plan = manager.plan(&state, &ComponentId::new(id)?, operation.into())?;
            print_plan(&plan);
        }
        Command::UpdateAll => {
            let plan = manager.plan_all(&state)?;
            print_plan(&plan);
        }
        Command::Run {
            id,
            operation,
            fail_at,
            keep_data,
        } => {
            let mode = execution_mode(cli.execution, fail_at.is_some(), false)?;
            let id = ComponentId::new(id)?;
            let operation: DesiredOperation = operation.into();
            if keep_data && operation != DesiredOperation::Remove {
                return Err(Box::new(std::io::Error::other(
                    "manager.error.keep_data_without_remove",
                )));
            }
            let plan = plan_for(&manager, &state, &id, operation, mode, &DpkgProbe)?;
            run_plan(
                &manager,
                &mut state,
                &store,
                plan,
                fail_at.map(Into::into),
                None,
                mode,
            )?;
            if operation == DesiredOperation::Remove && !keep_data && removed(&state, &id) {
                remove_personal_data(&manager, &id, mode);
            }
        }
        Command::Continue {
            fail_at,
            restore_outcome,
        } => {
            let mode = execution_mode(cli.execution, fail_at.is_some(), restore_outcome.is_some())?;
            let real = real_context(mode)?;
            advance_until_done(
                &manager,
                &mut state,
                &store,
                fail_at.map(Into::into),
                restore_outcome.map(Into::into),
                mode,
                real,
            )?;
        }
        Command::Restore {
            id,
            fail_at,
            restore_outcome,
        } => {
            let mode = execution_mode(cli.execution, fail_at.is_some(), restore_outcome.is_some())?;
            let plan = plan_for(
                &manager,
                &state,
                &ComponentId::new(id)?,
                DesiredOperation::Restore,
                mode,
                &DpkgProbe,
            )?;
            run_plan(
                &manager,
                &mut state,
                &store,
                plan,
                fail_at.map(Into::into),
                restore_outcome.map(Into::into),
                mode,
            )?;
        }
        Command::Reconcile { adopt: Some(id) } => {
            let component = ComponentId::new(id)?;
            let adoption = manager.adopt_host_state(&mut state, &component, &DpkgProbe)?;
            if adoption.changed {
                store.save(&state)?;
            }
            println!(
                "adopted host state for {}: {} -> {}",
                adoption.component,
                adoption.recorded.as_deref().unwrap_or("not installed"),
                adoption.adopted.as_deref().unwrap_or("not installed"),
            );
            if !adoption.changed {
                println!("the record already agreed with dpkg; nothing was written");
            }
        }
        Command::Reconcile { adopt: None } => {
            // Reconciling can adopt a package the host has and the record does
            // not, and can heal a component the host upgraded from outside the
            // manager; both change the state without producing a finding, so
            // the revision — not the finding list — decides whether to write.
            let revision_before = state.revision;
            let findings = manager.reconcile(&mut state, &DpkgProbe)?;
            if state.revision != revision_before {
                store.save(&state)?;
            }
            for (id, record) in &state.components {
                if record.provenance == InstallProvenance::Dpkg {
                    println!(
                        "installed outside better-manager: {id} {}",
                        record.installed_version.as_deref().unwrap_or("unknown")
                    );
                }
            }
            if findings.is_empty() {
                println!("no drift: dpkg agrees with every recorded component");
            }
            for finding in &findings {
                println!(
                    "drift {} recorded={} {:?}",
                    finding.component,
                    finding.recorded.as_deref().unwrap_or("not installed"),
                    finding.drift
                );
            }
            // A finding blocks planning for that component, so the report says
            // what to do about it rather than leaving a dead end.
            for finding in &findings {
                println!(
                    "  to accept what this machine has: better-manager-cli reconcile --adopt {}",
                    finding.component
                );
            }
        }
        Command::Cancel => {
            manager.cancel(&mut state)?;
            store.save(&state)?;
            println!("mock operation cancelled and snapshots restored");
        }
        Command::Repair { check } => {
            // A simulated repair would report that the machine changed when
            // nothing did, so a simulation has no repair to offer.
            if cli.execution == ExecutionArg::Mock {
                return Err(Box::new(std::io::Error::other(
                    "manager.error.repair_needs_real_execution",
                )));
            }
            let service = DbusPrivilegedExecutor::connect()?;
            let dpkg = repair::package_system_state(&service)?;
            for line in package_system_lines(&dpkg) {
                println!("{line}");
            }
            if !check && dpkg.needs_repair() {
                let report = repair::repair_package_system(&mut state, &service);
                store.save(&state)?;
                for line in repair_report_lines(&report) {
                    println!("{line}");
                }
            }
        }
        Command::Doctor => {
            let mut checks = manager.doctor(&state)?;
            // A simulation's state is a fabrication, so dpkg is not asked.
            if cli.execution == ExecutionArg::Real {
                checks.extend(manager.unorderable_host_checks(&state, &DpkgProbe)?);
                let gaps = manager.companion_gaps(&state, &DpkgProbe)?;
                manager_core::merge_companion_findings(&mut checks, &gaps);
            }
            for check in &checks {
                for line in doctor_lines(check) {
                    println!("{line}");
                }
            }
            // The machine's own record, read the same in either mode: it
            // is a file, not a fabricated state.
            let report = manager_core::login_watch::Report::read(
                &manager_core::login_watch::Records::system(),
            );
            for line in login_watch_lines(&report, better_core::local_time::TimeZone::System) {
                println!("{line}");
            }
        }
        Command::Catalog { command } => match command {
            CatalogCommand::Status => print_catalog_status(&catalog_status),
            CatalogCommand::Refresh => {
                let fetcher = HttpManifestFetcher::from_environment();
                let outcome =
                    refresh_catalog(&fetcher, &catalog, &catalog_status, now_unix_seconds());
                println!(
                    "refreshed {} of {} manifest(s)",
                    outcome.accepted,
                    manager_core::catalog::catalog_files().len()
                );
                // A cache that cannot be written is said out loud. The fetched
                // catalog is still correct for this run; only the next start
                // pays for it.
                if let Err(error) = cache_refresh(&catalog_store, &outcome) {
                    println!("catalog cache not written: {error}");
                }
                print_catalog_status(&outcome.status);
            }
        },
        Command::Defaults { options, command } => {
            let mode = execution_mode(cli.execution, false, false)?;
            defaults::run(
                command,
                options,
                mode,
                &manager.profile().distribution.clone(),
                &state,
                catalog,
            )?;
        }
        Command::Activity { clear } => {
            if clear {
                state.clear_activity();
                store.save(&state)?;
                println!("activity cleared");
            } else {
                for entry in &state.activity {
                    println!(
                        "{} {:?} component={:?} operation={:?} stage={:?} evidence={}",
                        entry.sequence,
                        entry.kind,
                        entry.component,
                        entry.operation,
                        entry.stage,
                        entry.evidence.as_deref().unwrap_or("none")
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_startup_pass_finishes_a_pending_touchpad_restore_or_drops_it_on_reinstall() {
        use std::cell::RefCell;
        let asked = RefCell::new(Vec::new());
        let finish = |installed_again: bool| {
            asked.borrow_mut().push(installed_again);
            Ok(!installed_again)
        };

        let nothing = manager_platform::dpkg::FixedPackageStateProbe::new(&[]);
        let mut said = Vec::new();
        finish_touchpad_restore(&ManagerState::default(), &nothing, &finish, &mut said);
        assert!(String::from_utf8(said).unwrap().contains("were put back"));

        // Installed again through apt, with no record of it in Better Manager.
        let apt = manager_platform::dpkg::FixedPackageStateProbe::new(&[(
            "better-touchpad",
            env!("CARGO_PKG_VERSION"),
        )]);
        let mut said = Vec::new();
        finish_touchpad_restore(&ManagerState::default(), &apt, &finish, &mut said);
        assert!(said.is_empty());

        let mut state = ManagerState::default();
        state.components.insert(
            better_core::ComponentId::new("better-touchpad").unwrap(),
            manager_core::ComponentRecord {
                installed_version: Some(env!("CARGO_PKG_VERSION").to_string()),
                enabled: true,
                health: manager_core::HealthState::Healthy,
                installed_artifact: None,
                provenance: manager_core::InstallProvenance::Manager,
                restore_snapshot: None,
                failure: None,
                recovery: None,
                drift: None,
            },
        );
        let mut said = Vec::new();
        finish_touchpad_restore(&state, &nothing, &finish, &mut said);
        assert!(said.is_empty());
        assert_eq!(*asked.borrow(), [false, true, true]);
    }

    /// The real start runs it, behind the same guard as the other repairs.
    #[test]
    fn the_real_start_runs_the_touchpad_restore() {
        let source = include_str!("main.rs");
        assert!(source.contains("&touchpad_platform::removal::finish_pending_in_session,"));
    }

    /// Every component the release publishes must be in the catalog the CLI
    /// ships, or Better Manager cannot offer a package that exists.
    /// `better-manager-daemon` is deliberately absent: it is a dependency of
    /// `better-manager`, not a component a user installs on its own.
    #[test]
    fn the_built_in_catalog_offers_every_released_component() {
        let catalog = manager_core::catalog::built_in_catalog();
        for component in [
            "better-manager",
            "better-monitor",
            "better-launcher",
            "better-files",
            "better-git",
            "better-touchpad",
            "better-awake",
            "better-storage",
            "better-boot-splash",
        ] {
            let id = ComponentId::new(component).expect("id must be valid");
            let manifest = catalog
                .get(&id)
                .unwrap_or_else(|| panic!("{component} is missing from the built-in catalog"));
            assert_eq!(
                manifest.artifacts.len(),
                4,
                "{component} must declare all four release/architecture variants"
            );
        }
    }

    /// The seam that replaced `MockPlatform::default()`. The mock answers
    /// Ubuntu 24.04 amd64 on every machine, so a real run on a 22.04 or arm64
    /// host used to plan for packages that host cannot use. Asserted through
    /// the seam so the test does not depend on the machine it runs on.
    #[test]
    fn a_real_run_plans_from_the_host_and_a_mock_run_keeps_the_fixed_profile() {
        assert!(matches!(
            platform_for(ExecutionArg::Real),
            ClientPlatform::Host(_)
        ));
        assert!(matches!(
            platform_for(ExecutionArg::Mock),
            ClientPlatform::Mock(_)
        ));

        let ClientPlatform::Host(host) = platform_for(ExecutionArg::Real) else {
            panic!("a real run must plan from the host");
        };
        assert_eq!(
            host.os_release_path(),
            Some(std::path::Path::new("/etc/os-release"))
        );
    }

    fn interrupted() -> manager_core::repair::PackageSystemState {
        manager_core::repair::PackageSystemState {
            protocol_version: manager_core::repair::PROTOCOL_VERSION,
            journal_pending: true,
            packages: vec![manager_core::repair::InterruptedPackage {
                package: "better-monitor".to_string(),
                status: manager_core::repair::DpkgPackageStatus::HalfConfigured,
            }],
            omitted: 2,
        }
    }

    /// Ticket 69: a real run asks dpkg before planning and refuses a package
    /// it holds at a version nothing can order; a simulation does not ask.
    #[test]
    fn a_real_run_refuses_to_plan_a_package_dpkg_holds_at_an_unorderable_version() {
        let manager = Manager::new(
            manager_core::catalog::built_in_catalog(),
            manager_platform::SystemProfile::default(),
        );
        let state = ManagerState::default();
        let monitor = ComponentId::new("better-monitor").unwrap();
        let probe =
            manager_platform::dpkg::FixedPackageStateProbe::new(&[("better-monitor", "0.2.8~rc1")]);

        let refused = plan_for(
            &manager,
            &state,
            &monitor,
            DesiredOperation::Install,
            ExecutionMode::Real,
            &probe,
        );
        assert!(
            matches!(
                refused,
                Err(manager_core::ManagerError::HostVersionUnreadable(_))
            ),
            "{refused:?}"
        );

        // The demo plans from its fabricated state and never reads the host.
        assert!(
            plan_for(
                &manager,
                &state,
                &monitor,
                DesiredOperation::Install,
                ExecutionMode::Mock,
                &probe,
            )
            .is_ok()
        );
    }

    /// Ticket 69: an unorderable package is listed with dpkg's own version and
    /// what to do about it, not only as a kind and a status.
    #[test]
    fn an_unorderable_package_is_listed_with_its_version_and_what_to_do() {
        let check = manager_core::DoctorCheck {
            kind: manager_core::DoctorCheckKind::UnorderableHostVersion,
            status: manager_core::DoctorCheckStatus::Warning,
            component: Some(ComponentId::new("better-monitor").unwrap()),
            host_version: Some("1:0.2.8~rc1-1".to_string()),
            package: None,
        };
        let lines = doctor_lines(&check);
        assert_eq!(
            lines[0],
            "UnorderableHostVersion Warning Some(ComponentId(\"better-monitor\"))"
        );
        let rest = lines[1..].join("\n");
        assert!(rest.contains("better-monitor"), "{rest}");
        assert!(rest.contains("1:0.2.8~rc1-1"), "{rest}");
        assert!(rest.contains("not managed"), "{rest}");
        assert!(rest.contains("apt remove better-monitor"), "{rest}");

        // Every other check keeps its one line.
        let other = manager_core::DoctorCheck {
            kind: manager_core::DoctorCheckKind::Catalog,
            status: manager_core::DoctorCheckStatus::Passed,
            component: None,
            host_version: None,
            package: None,
        };
        assert_eq!(
            doctor_lines(&other),
            vec!["Catalog Passed None".to_string()]
        );
    }

    #[test]
    fn the_package_system_report_names_each_unfinished_package_as_dpkg_does() {
        let lines = package_system_lines(&interrupted());
        assert_eq!(lines[0], "package system: interrupted");
        assert!(lines.iter().any(|line| line.contains("journal")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("better-monitor") && line.contains("half-configured"))
        );
        assert!(lines.iter().any(|line| line.contains("2 more")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("better-manager-cli repair")),
            "the report says what to do about it: {lines:?}"
        );

        let clean = package_system_lines(&manager_core::repair::PackageSystemState::clean());
        assert_eq!(
            clean,
            vec!["package system: nothing unfinished".to_string()]
        );
    }

    #[test]
    fn a_repair_report_carries_the_verdict_and_the_tail_of_dpkgs_output() {
        let report = manager_core::repair::RepairReport {
            result: manager_core::repair::RepairResult::Failed {
                evidence: manager_core::FailureEvidence::new("daemon.error.repair_failed"),
            },
            log: vec![manager_core::repair::LogEntry {
                argv: vec![
                    "dpkg".to_string(),
                    "--configure".to_string(),
                    "-a".to_string(),
                ],
                exit_code: 1,
                stdout_tail: (1..=30)
                    .map(|line| format!("line {line}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
                stderr_tail: "dpkg: error processing package better-monitor".to_string(),
                started_at_unix: 1,
                finished_at_unix: 2,
            }],
            remaining: Some(interrupted()),
        };
        let lines = repair_report_lines(&report);
        assert_eq!(lines[0], "repair failed: daemon.error.repair_failed");
        // The daemon's sandbox can be why dpkg failed (ADR 0014), so the way
        // to try without it is said.
        assert!(
            lines
                .iter()
                .any(|line| line.contains("sudo dpkg --configure -a")),
            "{lines:?}"
        );
        assert!(lines.contains(&"ran: dpkg --configure -a (exit 1)".to_string()));
        assert!(lines.iter().any(|line| line.contains("line 30")));
        assert!(
            !lines.iter().any(|line| line.ends_with("line 1")),
            "only the tail is printed: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("dpkg: error processing"))
        );
        // What is still unfinished is said, not left for the person to guess.
        assert!(lines.iter().any(|line| line.contains("half-configured")));

        let repaired = manager_core::repair::RepairReport {
            result: manager_core::repair::RepairResult::Repaired,
            log: Vec::new(),
            remaining: Some(manager_core::repair::PackageSystemState::clean()),
        };
        assert_eq!(
            repair_report_lines(&repaired)[0],
            "repaired: dpkg finished every package it had left unfinished"
        );
    }

    /// A host outside the release matrix stops the command instead of planning
    /// for a release it is not running.
    #[test]
    fn an_unidentifiable_host_refuses_rather_than_planning_for_a_guess() {
        let platform = manager_platform::host::HostPlatform::from_fixture(
            "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=41\n",
            "amd64",
        );
        let Err(error) = Manager::probe(manager_core::catalog::built_in_catalog(), &platform)
        else {
            panic!("a host outside the matrix must not resolve");
        };
        assert!(
            error
                .to_string()
                .starts_with("platform.error.unsupported_host:"),
            "{error}"
        );
    }

    /// Ticket 79: starting the command is where a record that says a component
    /// is enabled becomes true of the machine. The activity entry is part of
    /// that state, so a pass that acted has to be saved rather than reported
    /// once and lost when the process exits.
    fn monitor_enabled() -> (
        Manager,
        ManagerState,
        manager_platform::dpkg::FixedPackageStateProbe,
    ) {
        use better_core::package_health::InstalledFiles;
        use manager_core::{ComponentRecord, HealthState, InstallProvenance};
        use manager_platform::dpkg::FixedPackageStateProbe;

        let manager = Manager::new(
            manager_core::catalog::built_in_catalog(),
            manager_platform::SystemProfile::default(),
        );
        let monitor = ComponentId::new("better-monitor").unwrap();
        let mut state = ManagerState::default();
        state.components.insert(
            monitor,
            ComponentRecord {
                installed_version: Some("0.2.9".to_string()),
                enabled: true,
                health: HealthState::Healthy,
                installed_artifact: None,
                provenance: InstallProvenance::Manager,
                restore_snapshot: None,
                failure: None,
                recovery: None,
                drift: None,
            },
        );
        let files = InstalledFiles {
            paths: [
                "/usr/bin/better-monitor-service",
                "/usr/lib/systemd/user/better-monitor.service",
            ]
            .iter()
            .map(PathBuf::from)
            .collect(),
            ..InstalledFiles::default()
        };
        let packages = FixedPackageStateProbe::new(&[("better-monitor", "0.2.9")])
            .with_files("better-monitor", files);
        (manager, state, packages)
    }

    #[test]
    fn startup_healing_starts_an_enabled_components_units_and_saves_the_record() {
        use manager_platform::user_units::FakeUserUnitController;

        let (manager, mut state, packages) = monitor_enabled();
        let units = FakeUserUnitController::new(&[]);
        let directory = tempfile::tempdir().unwrap();
        let store = JsonStore::at_path(directory.path().join("state.json"));
        let mut messages = Vec::new();

        heal_user_units(
            &manager,
            &mut state,
            &store,
            &packages,
            &units,
            &mut messages,
        );

        let unit = units
            .state("better-monitor.service")
            .expect("the unit was started");
        assert!(unit.enabled && unit.is_active());
        let messages = String::from_utf8(messages).unwrap();
        assert!(
            messages.contains("because Better Manager records the component as enabled"),
            "{messages}"
        );
        let saved = store.load().expect("the healed state was saved").state;
        let activity = saved.activity.last().expect("the start is recorded");
        assert!(
            activity
                .evidence
                .as_deref()
                .is_some_and(|evidence| evidence.starts_with("user_units.started")),
            "{:?}",
            activity.evidence
        );
    }

    /// The startup pass is a side errand of `list`, `status`, `run`, and the
    /// rest. A unit that will not start, or a state file that cannot be
    /// written, is a warning; the command the person asked for still runs.
    #[test]
    fn a_startup_healing_failure_is_a_warning_and_never_stops_the_command() {
        use manager_platform::user_units::FakeUserUnitController;

        let (manager, mut state, packages) = monitor_enabled();
        let units = FakeUserUnitController::new(&[])
            .with_failing_enable("better-monitor.service", "Unit failed to start");
        let directory = tempfile::tempdir().unwrap();
        // A state path whose parent is a file cannot be written.
        let blocker = directory.path().join("not-a-directory");
        std::fs::write(&blocker, b"").unwrap();
        let store = JsonStore::at_path(blocker.join("state.json"));
        let mut messages = Vec::new();

        heal_user_units(
            &manager,
            &mut state,
            &store,
            &packages,
            &units,
            &mut messages,
        );

        let messages = String::from_utf8(messages).unwrap();
        assert!(
            messages.contains("warning: could not start better-monitor"),
            "{messages}"
        );
        assert!(
            messages.contains("warning: what was started could not be saved"),
            "{messages}"
        );
    }

    #[test]
    fn doctor_lists_the_login_screen_watch_and_every_record() {
        use manager_core::login_watch::{
            Event, Evidence, LastBoot, LastBootOutcome, Report, RestartOutcome, Setting,
        };
        let event = Event {
            version: 1,
            boot_id: "0123456789abcdef0123456789abcdef".to_string(),
            detected_at_unix_seconds: 1_794_832_980,
            display_manager: "gdm.service".to_string(),
            waited_seconds: 30,
            evidence: Evidence {
                seat0_can_graphical: Some(false),
                drm_devices: vec!["card1".to_string(), "renderD128".to_string()],
                failed_units: "gnome-remote-desktop.service loaded failed failed\n".to_string(),
                ..Evidence::default()
            },
            restart: RestartOutcome::Recovered { after_seconds: 5 },
        };
        let report = Report {
            setting: Setting::OnByDefault,
            last_boot: Some(LastBoot {
                version: 1,
                boot_id: "f".repeat(32),
                checked_at_unix_seconds: 1_794_900_000,
                outcome: LastBootOutcome::LoginScreenAppeared { after_seconds: 4 },
            }),
            events: vec![event],
            evidence_readable: true,
            current_boot: None,
        };
        let utc = better_core::local_time::TimeZone::UTC;
        let lines = login_watch_lines(&report, utc);
        assert_eq!(lines[0], "login screen watch: on");
        assert!(
            lines[1].contains("the login screen appeared 4 s after GDM started"),
            "{lines:?}"
        );
        assert_eq!(
            lines[2],
            "  2026-11-16 12:43: the login screen didn't appear 30 s after GDM started; \
             Better OS restarted it, and it appeared 5 s later"
        );
        // Local time, like the window: the same record read in Taipei.
        let taipei =
            login_watch_lines(&report, better_core::local_time::TimeZone::Fixed(8 * 3_600));
        assert!(taipei[2].starts_with("  2026-11-16 20:43: "), "{taipei:?}");
        assert_eq!(
            lines[3],
            "    seat0 ready for graphics: no · display devices: card1, renderD128 · failed units: 1"
        );
        assert!(
            lines[4].ends_with("/var/lib/better-os/boot-watch/evidence"),
            "{lines:?}"
        );

        // Someone outside adm: the summary, and where the details are.
        let mut pending = report.events[0].clone();
        pending.restart = RestartOutcome::Pending;
        pending.evidence = Evidence::default();
        let summary = Report {
            evidence_readable: false,
            current_boot: Some("f".repeat(32)),
            events: vec![pending],
            ..report
        };
        let lines = login_watch_lines(&summary, utc);
        assert!(
            lines[2].ends_with("was interrupted before it could record how it ended"),
            "{lines:?}"
        );
        assert!(lines[3].contains("are for administrators"), "{lines:?}");
        assert_eq!(lines.len(), 4, "{lines:?}");

        let off = Report {
            setting: Setting::Off,
            last_boot: None,
            events: Vec::new(),
            evidence_readable: true,
            current_boot: None,
        };
        assert_eq!(
            login_watch_lines(&off, utc),
            [
                "login screen watch: off (turned off in Better Manager)",
                "  no startup without a login screen is recorded"
            ]
        );
    }

    #[test]
    fn doctor_prints_the_login_supervisors_records_in_its_own_words() {
        use manager_core::login_watch::{
            Event, Evidence, LOGIN_SUPERVISOR_UNIT, LoginStage, Report, RestartOutcome, Setting,
        };
        let event = Event {
            version: 1,
            boot_id: "0123456789abcdef0123456789abcdef".to_string(),
            detected_at_unix_seconds: 1_794_832_980,
            display_manager: LOGIN_SUPERVISOR_UNIT.to_string(),
            waited_seconds: 74,
            evidence: Evidence::default(),
            restart: RestartOutcome::TextLoginUsed {
                stage: LoginStage::DisplayServer,
                tty: "tty1".to_string(),
                after_seconds: 74,
            },
        };
        let report = Report {
            setting: Setting::OnByDefault,
            last_boot: None,
            events: vec![event],
            evidence_readable: false,
            current_boot: None,
        };
        let lines = login_watch_lines(&report, better_core::local_time::TimeZone::UTC);
        assert_eq!(
            lines[1],
            "  2026-11-16 12:43: The login screen couldn't be shown last time you started up \
             (the display server didn't start), so a text sign-in was used (tty1), \
             74 s after the login supervisor started"
        );
    }
}
