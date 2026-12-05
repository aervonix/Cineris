//! `usage/report` and `usage/refresh` (`docs/architecture/18-usage.md`).
//!
//! **The report reads local files only:** the aggregates, brought up to
//! date from the tail of the monthly files, and the latest limits. It makes
//! no connection.
//!
//! **The refresh is the one request the usage view may make, and only when
//! the user asks for it** (`cineris usage --refresh`, or `usage/refresh` from
//! a `user` client). For each provider in the user's `usage.refresh` (a
//! setting a project's file cannot set), it asks that provider's documented
//! usage endpoint, with that provider's own credential, through the same
//! transport as model calls, which follows no redirect. The request is a
//! `GET` with no body: nothing of ours is in it. What the answer holds
//! besides its figures is dropped. A refresh that fails, in any way, leaves
//! what was kept as it was, and says why without the answer's text.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use cineris_base::{UtcTime, Zone, is_unsettled};
use cineris_config::{Loaded, StateDir};
use cineris_llm::openai_chat::account::{self, AccountUsage};
use cineris_llm::{HttpRequest, Transport};
use cineris_protocol::methods::{
    RefreshOutcome, UsageRefreshParams, UsageRefreshResult, UsageReportParams,
};
use cineris_protocol::usage::{
    Balance, LimitSource, ModelUsage, ProviderLimits, UsageGroup, UsageRange, UsageReport, UsageRow,
};
use cineris_protocol::{ErrorData, ErrorKind, ProviderId};
use cineris_stats::{Aggregates, Found, LimitsFile, Query, Recorder, RecorderOptions, StatsDir};

use crate::ClientId;
use crate::core::{Core, CoreOptions, OpError, error};

/// How long one refresh may take, from the request to the end of the
/// answer.
pub(crate) const REFRESH_LIMIT: Duration = Duration::from_secs(20);

/// The most of an answer that is read.
const ANSWER_LIMIT: usize = 256 * 1024;

/// The statistics directory, when there is a state directory.
pub(crate) fn stats_dir(loaded: &Loaded) -> Option<StatsDir> {
    StateDir::from_dirs(&loaded.dirs).map(|state| StatsDir::new(state.stats_dir()))
}

/// The core's recorder: none when statistics are off or there is no state
/// directory. Nothing is read or made here.
pub(crate) fn recorder(user: &Loaded, options: &CoreOptions) -> Option<Recorder> {
    if !user.settings.stats.enabled {
        return None;
    }
    let dir = stats_dir(user)?;
    let mut recorder_options = RecorderOptions::new(dir);
    recorder_options.zone.clone_from(&options.zone);
    recorder_options.retention = user.settings.stats.retention;
    Some(Recorder::new(recorder_options, Arc::clone(&options.clock)))
}

/// What tells one `aggregates.json` from another without reading it: the
/// file itself (`cineris_base::FileIdentity`: its device and inode on Unix,
/// its volume and file index on Windows, where a save is a new file put in
/// place and its creation time is not to be trusted), its length, and when
/// it was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileState {
    file: cineris_base::FileIdentity,
    len: u64,
    modified: Option<SystemTime>,
}

impl FileState {
    /// The state of the file at `path`, or `None` when there is none or it
    /// cannot be told. Blocks: called on the blocking pool, with the report.
    /// One open file, so that its identity, length and time are of one
    /// file.
    #[expect(
        clippy::disallowed_types,
        reason = "a file's metadata, read on the blocking pool beside the report's own reads"
    )]
    fn of(path: &Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        Some(Self {
            file: cineris_base::FileIdentity::of(&file).ok()?,
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// How long the aggregates a report read are kept unused: the usage
/// panel's reports, a key apart, come well within it; an application left
/// alone gives the memory back after it.
const KEEP_AGGREGATES: Duration = Duration::from_secs(60);

/// The aggregates the last report read, and the file they were read from
/// (step 24): a heavy year's `aggregates.json` is megabytes of JSON, most
/// of a report's time, so a report reads it again only when it is not the
/// file the aggregates were read from (the usage panel's year within one
/// frame, `docs/performance-budgets.md`).
///
/// The file's state is the one taken before the aggregates were read, so
/// it is never a newer file's than theirs: a file saved in between is
/// another state, and is read. A report that saved the aggregates keeps
/// nothing (the state of what it wrote is not known for certain), nor one
/// that did not read them whole from the file.
#[derive(Debug)]
pub(crate) struct AggregatesCache {
    path: PathBuf,
    state: FileState,
    aggregates: Aggregates,
    /// Which report kept it last, which the drop after [`KEEP_AGGREGATES`]
    /// checks.
    used: u64,
}

/// The reports that kept aggregates, counted: each keeps them under a
/// number of its own.
static KEPT_BY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The aggregates kept, when they were read from the file at `path` as it
/// is now.
fn kept(cache: Option<AggregatesCache>, path: &Path, now: Option<FileState>) -> Option<Aggregates> {
    let cache = cache?;
    (cache.path == path && Some(cache.state) == now).then_some(cache.aggregates)
}

/// Whether a report's aggregates are kept for the next: read whole from the
/// file, and not saved by it.
fn to_keep(found: &Found, saved: bool) -> bool {
    !saved && matches!(found, Found::Read)
}

/// The file's state, when it can tell a later file from the one read: not
/// when the file was modified within two seconds of `now`, when the report
/// began (`cineris_base::is_unsettled`). Then a rewrite of the same size in
/// place, in the same step of the file system's clock, would leave the
/// state as it was: nothing is kept under it, and the next report reads
/// the file again.
fn settled(state: Option<FileState>, now: UtcTime) -> Option<FileState> {
    state.filter(|state| !is_unsettled(state.modified, now))
}

/// Where a usage report has read the aggregates from the file and not yet
/// kept them: a point a test holds the report at, to replace the file in
/// between (`cineris_base::hook`).
pub const AGGREGATES_READ: &str = "usage: the aggregates read, not yet kept";

/// `usage/report`.
pub(crate) async fn report(
    core: &Core,
    client: ClientId,
    params: &UsageReportParams,
) -> Result<UsageReport, OpError> {
    let inner = &core.inner;
    // A newer client's range is not answered as some other one (the
    // independent review of step 16's note: it was answered as all time).
    if let UsageRange::Unknown(other) = &params.range {
        return Err(error(
            ErrorKind::Usage,
            cineris_protocol::error::code::UNKNOWN_VALUE,
            format!(
                "The range `{other}` is not one this build knows: `session`, `today`, `week`, \
                 `month` or `all`."
            ),
        ));
    }
    if params.range == UsageRange::Session {
        return session_report(core, client, params);
    }
    let user = inner.user();
    let settings = &user.settings;
    let recording = settings.stats.enabled;
    let query = Query {
        range: params.range.clone(),
        group_by: params.group_by.clone(),
        project: params.project.clone(),
        week_start: settings.usage.week_start.from_monday(),
        rolling: settings.usage.ranges == cineris_config::schema::UsageRanges::Rolling,
    };
    let dir = stats_dir(&inner.user());
    let zone = inner.options.zone.clone();
    let clock = Arc::clone(&inner.options.clock);
    let retention = settings.stats.retention;
    let home = user.dirs.home.clone();
    // The open sessions' limits are as fresh as any on disk, and may not
    // have reached it yet.
    let live: Vec<ProviderLimits> = core
        .open_sessions()
        .iter()
        .filter_map(|session| core.session_usage(session))
        .flat_map(|usage| usage.limits)
        .collect();
    let held = Arc::clone(inner);
    let made = Core::blocking(move || {
        let zone = zone.unwrap_or_else(Zone::system);
        let now = clock.now();
        let mut notes = Vec::new();
        let mut kept_at = None;
        let (part, mut limits) = match &dir {
            Some(dir) => {
                // One report at a time reads and keeps the aggregates.
                let mut cache = held
                    .aggregates_cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let path = dir.aggregates_file();
                // Taken before anything is read: what is kept is never of a
                // newer file than the state says.
                let before = FileState::of(&path);
                let mut aggregates = match kept(cache.take(), &path, before) {
                    Some(aggregates) => aggregates,
                    // With statistics on, what is read is saved: a file
                    // that cannot be read is moved aside first. With them
                    // off, nothing on the disk is changed.
                    None => {
                        let read = if recording {
                            Aggregates::load_for_saving(dir, clock.as_ref())
                        } else {
                            Aggregates::load(dir)
                        }
                        .map_err(read_failed)?;
                        cineris_base::hook::point(AGGREGATES_READ);
                        read
                    }
                };
                refuse_unread(aggregates.found(), dir)?;
                let changed = aggregates
                    .sync(
                        dir,
                        zone.date_of(now),
                        &cineris_stats::month_of(now),
                        // With statistics off nothing is written, so
                        // nothing is pruned either.
                        recording.then_some(retention),
                    )
                    .map_err(read_failed)?;
                let mut saved = false;
                if changed && recording {
                    // Kept for the next report; one that cannot be written
                    // is no reason to fail this one. With statistics off
                    // nothing is written.
                    saved = aggregates.save(dir, clock.as_ref()).is_ok();
                }
                // What `cineris stats` says of the files, the report says
                // too (step 24: the usage panel shows it).
                for path in dir.set_aside().unwrap_or_default() {
                    notes.push(format!(
                        "A statistics file that could not be read was set aside, at {}: the \
                         months it held are not counted here.",
                        shortened(&path, home.as_deref())
                    ));
                }
                let total = aggregates.total();
                if total.unreadable > 0 {
                    notes.push(format!(
                        "{} line{} of the statistics could not be read and {} not counted.",
                        total.unreadable,
                        if total.unreadable == 1 { "" } else { "s" },
                        if total.unreadable == 1 { "is" } else { "are" }
                    ));
                }
                // Kept for the next report, with the file's state before it
                // was read: a report that saved them keeps nothing, nor one
                // whose file's state cannot tell a later file from it.
                let before = settled(before, now);
                *cache = match before {
                    Some(state) if to_keep(aggregates.found(), saved) => Some(AggregatesCache {
                        path,
                        state,
                        aggregates,
                        used: KEPT_BY.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    }),
                    _ => None,
                };
                kept_at = cache.as_ref().map(|cache| cache.used);
                (total, LimitsFile::load(dir))
            }
            None => (cineris_stats::Part::default(), LimitsFile::default()),
        };
        limits.merge(live);
        let mut report =
            cineris_stats::report(&part, &query, &zone, now, &limits.providers, recording);
        report.notes = notes;
        Ok((report, kept_at))
    })
    .await;
    let (report, kept_at) = made?;
    if let Some(used) = kept_at {
        // Dropped once no report used them for a while: an application left
        // alone holds no year of statistics. A weak hold, so that the
        // core's end is not kept waiting for the time to pass.
        let weak = Arc::downgrade(&core.inner);
        let sleep = core.inner.options.timer.sleep(KEEP_AGGREGATES);
        tokio::spawn(async move {
            sleep.await;
            let Some(inner) = weak.upgrade() else {
                return;
            };
            // Never waited for on the core's thread: a report that holds
            // the lock is reading or saving a file, and puts a cache of its
            // own in place when it ends.
            let old = match inner.aggregates_cache.try_lock() {
                Ok(mut cache) if cache.as_ref().is_some_and(|cache| cache.used == used) => {
                    cache.take()
                }
                _ => None,
            };
            drop(inner);
            // A year of tables, given back off the core's thread too.
            if old.is_some() {
                let _ = Core::blocking(move || {
                    drop(old);
                    Ok(())
                })
                .await;
            }
        });
    }
    Ok(report)
}

fn read_failed(failure: std::io::Error) -> OpError {
    error(
        ErrorKind::Internal,
        "stats_unreadable",
        format!("The statistics could not be read: {failure}."),
    )
}

/// A report is not made from aggregates that did not read the file that is
/// there: its all-time figures would leave out every pruned month without
/// saying so. Nothing is guessed.
fn refuse_unread(found: &Found, dir: &StatsDir) -> Result<(), OpError> {
    match found {
        Found::Newer { version } => Err(error(
            ErrorKind::Usage,
            "stats_newer",
            format!(
                "The statistics' aggregates were written by a newer build of Cineris \
                 (version {version}), which this one does not read or change: the newer build \
                 shows them."
            ),
        )),
        Found::Unreadable => Err(error(
            ErrorKind::Internal,
            "stats_unreadable",
            format!(
                "The statistics' aggregates file `{}` could not be read, and is left as it is.",
                dir.aggregates_file().display()
            ),
        )),
        _ => Ok(()),
    }
}

/// The session range: the open session's own figures, for a client that
/// has it open, as `usage/get` answers (found by the independent review of
/// step 16).
fn session_report(
    core: &Core,
    client: ClientId,
    params: &UsageReportParams,
) -> Result<UsageReport, OpError> {
    let Some(session) = &params.session_id else {
        return Err(error(
            ErrorKind::Usage,
            "invalid_params",
            "The `session` range needs a `session_id`.",
        ));
    };
    let usage = core.open_for(client, session)?.handle.usage();
    let group_by = if params.group_by.is_empty() {
        vec![UsageGroup::Provider, UsageGroup::Model]
    } else {
        params.group_by.clone()
    };
    let rows = usage
        .by_model
        .iter()
        .map(|by: &ModelUsage| UsageRow {
            provider: group_by
                .contains(&UsageGroup::Provider)
                .then(|| by.provider.clone()),
            model: group_by
                .contains(&UsageGroup::Model)
                .then(|| by.model.clone()),
            project: None,
            project_label: None,
            source: group_by
                .contains(&UsageGroup::Source)
                .then(|| cineris_stats::query::SOURCE.to_owned()),
            speed: group_by
                .contains(&UsageGroup::Speed)
                .then(|| by.speed.clone()),
            totals: by.totals.clone(),
            time: None,
        })
        .collect();
    Ok(UsageReport {
        range: UsageRange::Session,
        from: None,
        to: None,
        group_by,
        rows,
        totals: usage.totals.clone(),
        limits: cineris_stats::current_limits(&usage.limits, core.inner.options.clock.now()),
        sources: vec![cineris_stats::query::SOURCE.to_owned()],
        recording: core.inner.stats.is_some(),
        time: None,
        tools: Vec::new(),
        notes: Vec::new(),
        zone: None,
    })
}

/// An amount in billionths as an exact decimal number, with at least two
/// places: `110.00`, `-0.5` as `-0.50`, `0.000000001`.
pub(crate) fn decimal(nanos: i64) -> String {
    let sign = if nanos < 0 { "-" } else { "" };
    let abs = nanos.unsigned_abs();
    let whole = abs / 1_000_000_000;
    let mut fraction = format!("{:09}", abs % 1_000_000_000);
    while fraction.len() > 2 && fraction.ends_with('0') {
        fraction.pop();
    }
    format!("{sign}{whole}.{fraction}")
}

/// What an endpoint reported, as the protocol carries it. Nothing but the
/// figures.
fn limits_of(
    provider: &ProviderId,
    usage: AccountUsage,
    seen: cineris_protocol::Timestamp,
) -> ProviderLimits {
    // A limit of one model cannot be told from another's in a limit
    // window, which names no model: only the key's own are kept (Venice.ai
    // reports each model's configured limits, which the provider's page
    // shows better).
    let windows = usage
        .limits
        .into_iter()
        .filter(|limit| limit.model.is_none())
        .map(|limit| limit.window)
        .collect();
    ProviderLimits {
        provider: provider.clone(),
        windows,
        seen_at: seen,
        source: LimitSource::Refresh,
        balances: usage
            .balances
            .into_iter()
            .map(|balance| Balance {
                currency: balance.currency,
                remaining: balance.remaining.map(decimal),
                limit: balance.limit.map(decimal),
                used: balance.used.map(decimal),
            })
            .collect(),
        available: usage.available,
        next_epoch: usage.next_epoch,
    }
}

fn refusal(provider: &ProviderId, code: &str, message: String) -> RefreshOutcome {
    RefreshOutcome {
        provider: provider.clone(),
        limits: None,
        error: Some(ErrorData::new(ErrorKind::Usage, code, message)),
    }
}

/// `usage/refresh`.
pub(crate) async fn refresh(core: &Core, params: &UsageRefreshParams) -> UsageRefreshResult {
    let inner = &core.inner;
    // The user's own configuration, with no project's layers: the setting
    // is the user's alone, and a project's value of it was never taken.
    let user = inner.user();
    let settings = &user.settings;
    let env = &inner.options.env;
    let mut allowed: Vec<ProviderId> = Vec::new();
    for name in &settings.usage.refresh {
        let provider = ProviderId::new(name.as_str());
        // One request a provider, however often it is listed.
        if !allowed.contains(&provider) {
            allowed.push(provider);
        }
    }
    let mut outcomes = Vec::new();
    for wanted in &params.providers {
        if !allowed.contains(wanted) {
            outcomes.push(refusal(
                wanted,
                "refresh_not_enabled",
                format!(
                    "The refresh is not turned on for `{wanted}`: add it to `usage.refresh` in \
                     your own configuration."
                ),
            ));
        }
    }
    let asked: Vec<ProviderId> = if params.providers.is_empty() {
        allowed.clone()
    } else {
        allowed
            .iter()
            .filter(|provider| params.providers.contains(provider))
            .cloned()
            .collect()
    };
    let mut kept = Vec::new();
    for provider in asked {
        let outcome = refresh_one(core, settings, env, &provider).await;
        if let Some(limits) = &outcome.limits {
            kept.push(limits.clone());
        }
        outcomes.push(outcome);
    }
    // With statistics off nothing is written: the figures are in the
    // result, and are not kept.
    if !kept.is_empty()
        && settings.stats.enabled
        && let Some(dir) = stats_dir(&inner.user())
    {
        let clock = Arc::clone(&inner.options.clock);
        let written = Core::blocking(move || {
            LimitsFile::update(&dir, kept, clock.as_ref()).map_err(read_failed)
        })
        .await;
        if let Err(failure) = written {
            tracing::warn!(error = %failure.message, "the refreshed limits could not be kept");
        }
    }
    UsageRefreshResult {
        providers: outcomes,
    }
}

async fn refresh_one(
    core: &Core,
    settings: &cineris_config::Settings,
    env: &cineris_config::Env,
    provider: &ProviderId,
) -> RefreshOutcome {
    let inner = &core.inner;
    let info = match crate::provider::provider_info(settings, env, provider.as_str()) {
        Ok(info) => info,
        Err(failure) => {
            return refusal(provider, &failure.code, failure.message.clone());
        }
    };
    let request = match account::request(&info) {
        Ok(Some(request)) => request,
        Ok(None) => {
            return refusal(
                provider,
                "no_usage_endpoint",
                format!(
                    "`{provider}` documents no usage endpoint that the key used for model calls \
                     can ask, so it has no refresh."
                ),
            );
        }
        Err(failure) => return refusal(provider, "no_usage_endpoint", failure.to_string()),
    };
    let auth = match inner.providers.auth(settings, env, &info) {
        Ok(auth) => auth,
        Err(failure) => {
            return RefreshOutcome {
                provider: provider.clone(),
                limits: None,
                error: Some(*failure),
            };
        }
    };
    let failed = |code: &str, message: String| RefreshOutcome {
        provider: provider.clone(),
        limits: None,
        error: Some(ErrorData::new(ErrorKind::Transient, code, message)),
    };
    let mut request: HttpRequest = request;
    request.headers.merge(&info.headers);
    // The credential goes on last, as for a model request.
    if let Err(failure) = auth.authorize(&mut request).await {
        return failed("auth_failed", failure.to_string());
    }
    // Ends with the core, as a session's requests do.
    let cancel = inner.options.cancel.child();
    let transport: Arc<dyn Transport> = Arc::clone(&inner.providers.transport);
    let exchange = async {
        let response = transport.send(request, cancel.clone()).await?;
        let mut body = Vec::new();
        let mut stream = response.body;
        while body.len() < ANSWER_LIMIT {
            match stream.next().await {
                Some(Ok(chunk)) => {
                    let room = ANSWER_LIMIT - body.len();
                    body.extend_from_slice(&chunk[..chunk.len().min(room)]);
                }
                Some(Err(failure)) => return Err(failure),
                None => break,
            }
        }
        Ok((response.status, response.headers, body))
    };
    let sleep = inner.providers.timer.sleep(REFRESH_LIMIT);
    let raced = {
        let mut exchange = std::pin::pin!(exchange);
        let mut sleep = std::pin::pin!(sleep);
        std::future::poll_fn(|context| {
            if let std::task::Poll::Ready(done) = exchange.as_mut().poll(context) {
                return std::task::Poll::Ready(Some(done));
            }
            if sleep.as_mut().poll(context).is_ready() {
                return std::task::Poll::Ready(None);
            }
            std::task::Poll::Pending
        })
        .await
    };
    let (status, headers, body) = match raced {
        None => {
            cancel.cancel();
            return failed(
                "refresh_timeout",
                format!(
                    "`{provider}`'s usage endpoint did not answer within {} seconds.",
                    REFRESH_LIMIT.as_secs()
                ),
            );
        }
        Some(Err(failure)) => {
            return failed(
                "refresh_failed",
                format!("`{provider}`'s usage endpoint could not be reached: {failure}."),
            );
        }
        Some(Ok(answer)) => answer,
    };
    let now = inner.options.clock.now();
    match account::read(&info, status, &headers, &body, now) {
        Ok(usage) => RefreshOutcome {
            provider: provider.clone(),
            limits: Some(limits_of(provider, usage, now.to_timestamp())),
            error: None,
        },
        Err(failure) => {
            // The classification names the status and the provider's code.
            // A code is the answer's own text, so it is kept only when it
            // looks like one, and the answer's request id not at all:
            // nothing else of the answer reaches the user, a client or a
            // log (found by the early review of the refresh).
            let mut data = failure.to_error_data_at(now);
            let known = inner
                .providers
                .filter
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .finds(&data.code);
            if known || !cineris_base::redact::is_plain_code(&data.code) {
                data.code = "refresh_refused".to_owned();
            }
            data.request_id = None;
            data.details = None;
            data.message = format!(
                "`{provider}`'s usage endpoint refused the refresh ({}, status {status}).",
                data.code
            );
            RefreshOutcome {
                provider: provider.clone(),
                limits: None,
                error: Some(data),
            }
        }
    }
}

/// What `cineris stats` shows: what is stored, where, and how large.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsSummary {
    /// Whether events are recorded (`stats.enabled`).
    pub enabled: bool,
    /// The directory, with `~` for the home directory.
    pub dir: Option<String>,
    /// How many months a monthly file stays after its own.
    pub retention: u32,
    /// The months that have a file.
    pub months: Vec<String>,
    /// The bytes it all takes.
    pub bytes: u64,
    /// Requests on record, all time.
    pub requests: u64,
    /// Turns on record, all time.
    pub turns: u64,
    /// Tool calls on record, all time.
    pub tool_calls: u64,
    /// Events and limits updates dropped because the writer's queue was
    /// full.
    pub dropped: u64,
    /// Lines that could not be read.
    pub unreadable: u64,
    /// What the aggregates file was found to be: a newer build's, or one
    /// that could not be read, is said.
    pub aggregates: Found,
    /// Aggregates files that could not be read and were moved aside, with
    /// `~` for the home directory: each holds the months pruned before it.
    pub set_aside: Vec<String>,
}

impl Core {
    /// What the statistics hold. It reads the aggregates, brought up to
    /// date.
    ///
    /// # Errors
    ///
    /// When the files cannot be read.
    pub async fn stats_summary(&self) -> Result<StatsSummary, OpError> {
        let user = self.inner.user();
        let zone = self.inner.options.zone.clone();
        let clock = Arc::clone(&self.inner.options.clock);
        let home = user.dirs.home.clone();
        Self::blocking(move || {
            let settings = &user.settings.stats;
            let mut summary = StatsSummary {
                enabled: settings.enabled,
                dir: None,
                retention: settings.retention,
                months: Vec::new(),
                bytes: 0,
                requests: 0,
                turns: 0,
                tool_calls: 0,
                dropped: 0,
                unreadable: 0,
                aggregates: Found::Missing,
                set_aside: Vec::new(),
            };
            let Some(dir) = stats_dir(&user) else {
                return Ok(summary);
            };
            summary.dir = Some(shortened(dir.root(), home.as_deref()));
            summary.months = dir.months().map_err(read_failed)?;
            summary.set_aside = dir
                .set_aside()
                .map_err(read_failed)?
                .iter()
                .map(|path| shortened(path, home.as_deref()))
                .collect();
            // Read only: `cineris stats` changes nothing on the disk.
            let mut aggregates = Aggregates::load(&dir).map_err(read_failed)?;
            summary.aggregates = aggregates.found().clone();
            let now = clock.now();
            let zone = zone.unwrap_or_else(Zone::system);
            aggregates
                // Read, and neither pruned nor saved: `cineris stats` only
                // shows (found by the review of step 16).
                .sync(&dir, zone.date_of(now), &cineris_stats::month_of(now), None)
                .map_err(read_failed)?;
            let total = aggregates.total();
            summary.requests = total.usage.values().map(|sum| sum.requests).sum();
            summary.turns = total.time.values().map(|time| time.turns).sum();
            summary.tool_calls = total.tools.values().map(|tool| tool.calls).sum();
            summary.dropped = total.dropped;
            summary.unreadable = total.unreadable;
            summary.bytes = dir.size();
            Ok(summary)
        })
        .await
    }

    /// Deletes every statistics file: `cineris stats reset`. Returns how
    /// many were removed.
    ///
    /// # Errors
    ///
    /// When a file cannot be removed.
    pub async fn stats_reset(&self) -> Result<u64, OpError> {
        let Some(dir) = stats_dir(&self.inner.user()) else {
            return Ok(0);
        };
        Self::blocking(move || dir.reset().map_err(read_failed)).await
    }
}

/// A path with the home directory written `~`.
fn shortened(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        return std::path::Path::new("~").join(rest).display().to_string();
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The aggregates kept are used only for the same file, unchanged in
    /// itself, its length and its time; and only those read whole from the
    /// file, by a report that did not save them, are kept.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "a test that writes the files it tells apart"
    )]
    fn the_aggregates_kept_are_used_only_for_the_same_file_unchanged() {
        let scratch =
            cineris_testkit::scratch::Scratch::outside("cineris-core-unit", "aggregates_kept");
        let path = scratch.path().join("aggregates.json");
        std::fs::write(&path, b"{}").unwrap();
        let state = FileState::of(&path).unwrap();
        let cache = |state| {
            Some(AggregatesCache {
                path: path.clone(),
                state,
                aggregates: Aggregates::default(),
                used: 0,
            })
        };
        assert!(kept(cache(state), &path, Some(state)).is_some());
        let another = |change: fn(&mut FileState)| {
            let mut now = state;
            change(&mut now);
            kept(cache(state), &path, Some(now))
        };
        assert!(another(|now| now.len += 1).is_none(), "a longer file");
        assert!(
            another(|now| now.modified = Some(SystemTime::UNIX_EPOCH)).is_none(),
            "a file written since"
        );
        assert!(kept(cache(state), &path, None).is_none(), "no file now");
        assert!(
            kept(
                cache(state),
                Path::new("other/aggregates.json"),
                Some(state)
            )
            .is_none(),
            "another folder's"
        );
        assert!(kept(None, &path, Some(state)).is_none());

        assert!(to_keep(&Found::Read, false));
        assert!(
            !to_keep(&Found::Read, true),
            "a report that saved keeps nothing"
        );
        assert!(!to_keep(&Found::Missing, false), "nothing read whole");
    }

    /// Aggregates read from a file modified within two seconds of when the
    /// report began are not kept: a rewrite of it in place, at its length
    /// and in the same step of the file system's clock, would leave its
    /// state as it was. Two seconds apart, they are. The times are given:
    /// nothing waits.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "a test that writes the file whose state it takes"
    )]
    fn aggregates_read_from_a_file_written_a_moment_before_are_not_kept() {
        let scratch =
            cineris_testkit::scratch::Scratch::outside("cineris-core-unit", "aggregates_unsettled");
        let path = scratch.path().join("aggregates.json");
        std::fs::write(&path, b"{}").unwrap();
        let mut state = FileState::of(&path).unwrap();
        state.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000));
        let at = |secs: i64| UtcTime::from_unix(secs, 0).unwrap();
        let kept = |now: UtcTime| settled(Some(state), now);
        assert_eq!(kept(at(1_000_001)), None, "written a second before");
        assert_eq!(kept(at(999_999)), None, "by a clock a second behind");
        assert_eq!(kept(at(1_000_002)), Some(state), "two seconds before");
        assert_eq!(settled(None, at(1_000_002)), None);
    }

    /// A file saved again in its place, at the same length, is another
    /// file: a save writes a new one and puts it in place.
    #[test]
    #[expect(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "a test that writes and replaces a file of its own directory"
    )]
    fn a_file_saved_again_at_the_same_length_is_another() {
        let scratch = cineris_testkit::scratch::Scratch::outside("cineris-core-unit", "file_state");
        let path = scratch.path().join("aggregates.json");
        std::fs::write(&path, b"{\"a\":1}").unwrap();
        let first = FileState::of(&path).unwrap();
        assert_eq!(FileState::of(&path), Some(first));
        // The same length and the same time: only the file itself tells
        // them apart.
        let next = scratch.path().join("aggregates.json.new");
        std::fs::write(&next, b"{\"a\":2}").unwrap();
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&next)
            .unwrap()
            .set_modified(written)
            .unwrap();
        std::fs::rename(&next, &path).unwrap();
        assert_ne!(FileState::of(&path), Some(first));
    }

    #[test]
    fn an_amount_is_written_exactly() {
        assert_eq!(decimal(110_000_000_000), "110.00");
        assert_eq!(decimal(-500_000_000), "-0.50");
        assert_eq!(decimal(1), "0.000000001");
        assert_eq!(decimal(50_230_000_000), "50.23");
        assert_eq!(decimal(0), "0.00");
    }
}
