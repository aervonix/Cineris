//! What is sent to the model, and how it is kept within the model's context
//! window (`docs/architecture/07-sessions-and-context.md`).
//!
//! One rule shapes everything here: **history that has been sent to a model
//! is never edited.** Prompt caches match on prefixes, and Anthropic's
//! current models tie each reasoning block to the system prompt, the tools
//! and every message before it. So a session is a sequence of **context
//! epochs**. Within one, the system prompt and the tools are frozen and the
//! history only grows; a notice, a changed instruction file or the date is
//! a new message at the end. Only a new epoch may change the prompt or the
//! tools, or drop old content, and it begins:
//!
//! - when a session first sends a request ([`EpochReason::Start`]);
//! - when a session read again would be built with another prompt or other
//!   tools, because the harness changed them ([`EpochReason::Resume`]);
//! - when the main role's model, provider or reasoning level changes: the
//!   prompt and the tools stay, so earlier reasoning stays valid
//!   ([`EpochReason::Model`]);
//! - at a compaction: a summary begins the history, the prompt is built
//!   again ([`EpochReason::Compaction`]).
//!
//! **An assistant message is replayed with its reasoning only in an epoch
//! whose prefix is the one it was produced under.** In any other it is sent
//! without its reasoning or the provider's own blocks ([`project`]), as a
//! message from another provider would be.
//!
//! The loop owns its [`Context`] and drives it: the reading of instruction
//! files, the summary requests and the records in the log are the loop's
//! (`crate::epochs`), because they need its store, its clock and its
//! models. What a session's context is made from is [`ContextParts`].

mod budget;
mod compact;
mod extensions;
mod history;
mod instructions;
mod map;
mod prefix;
mod profile;
mod prompt;

use std::collections::VecDeque;
use std::sync::Arc;

use cineris_base::{AbsPath, Classified, ErrorKind};
use cineris_llm::{CacheHints, ToolDefinition};
use cineris_protocol::item::{ArtifactRef, NoticeSource};
use cineris_protocol::{Item, Message, Part};
use cineris_tools::{PlanBoard, ToolSpec};
use serde_json::Value;

pub use budget::{DEFAULT_RATIO, OUTPUT_RESERVE_CAP, limit_of};
pub use compact::SUMMARY_INSTRUCTIONS;
pub use extensions::{
    EXTENSION_TEXT_CAP, EXTENSIONS_AGAIN, EXTENSIONS_CAP, ExtensionPrompt, ExtensionSections,
    ExtensionsSource, INDEX_CAP, INDEX_CHANGED, INDEX_EMPTY, SKILLS_CAP, TEXTS_REPLACED,
    withdrawn_text,
};
pub use history::{NOTICE_LEAD, append, project};
pub use instructions::{
    DEFAULT_CAP, DEFAULT_NAMES, FileText, InstructionFiles, MemoryInstructionFiles,
    NoInstructionFiles, is_instruction_name,
};
pub(crate) use map::Answered;
pub use map::{MapAnswer, MapPending, MapSource, RepoMap};
pub use prefix::{PrefixDifference, check_prefix};
pub use profile::{PROFILE_CHANGED, PROFILE_EMPTY, ProfileSource};
pub use prompt::{
    CORE_INSTRUCTIONS, Environment, GUIDED_NOTES, TEXTS_END, TEXTS_LEAD, render_index,
};

pub(crate) use budget::{Budget, Pressure, fraction_of, pressure, summary_room};
pub(crate) use compact::{ARTIFACT_ROUNDS, Carried, SUMMARY_CUT, Touched, instructions_message};
pub(crate) use extensions::{
    exposed_bytes, exposed_share_text, index_hash, index_notice, left_out_text, replaced_text,
    summary_leaves_out,
};
pub(crate) use history::{History, Source, message_bytes};
pub(crate) use instructions::{
    Change, Discovered, Found, Given, Place, cap_text, date_text, discover, nested_dirs,
    notice_text, places, read_one, shown as shown_in, told_date,
};
pub(crate) use prefix::{InFlight, Shape, difference, excerpt, hash_of};
pub(crate) use profile::{hash_of as profile_hash, notice_text as profile_notice};
pub(crate) use prompt::{Built, Sections, TextMark, build, text_marks};

use crate::store::{EpochReason, EpochStart, Opened};

/// The content of one request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Assembled {
    /// The system prompt.
    pub system: String,
    /// The tools the model may call, in the order they are declared.
    pub tools: Vec<ToolDefinition>,
    /// The conversation, oldest first: the context's own, shared.
    pub messages: Arc<Vec<Message>>,
    /// Where the cacheable parts end.
    pub cache: CacheHints,
}

/// The context could not be made to fit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ContextError {
    /// Why, for a person.
    pub message: String,
}

impl ContextError {
    /// An error with this message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl Classified for ContextError {
    fn kind(&self) -> ErrorKind {
        ErrorKind::ContextOverflow
    }
}

/// How a session keeps its context: the thresholds, the instruction files
/// and the summaries. Each is a key of `[context]`
/// (`docs/architecture/08-configuration.md`).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextSettings {
    /// Whether the loop compacts by itself when the trigger is reached.
    /// Off, it stops and asks.
    pub auto_compact: bool,
    /// Whether a summary is prepared in the background, from
    /// `prepare_at`.
    pub background: bool,
    /// The trigger: compact before a request estimated past this fraction
    /// of the limit.
    pub compact_at: f64,
    /// Prepare a summary in the background past this fraction.
    pub prepare_at: f64,
    /// How much of the most recent conversation a compaction replays after
    /// its summary, in tokens. 0 replays nothing.
    pub keep_recent_tokens: u64,
    /// The names of instruction files, in the order a directory's are read.
    pub instruction_names: Vec<String>,
    /// The most the instruction files may hold in all, in bytes.
    pub instructions_cap: usize,
    /// The most a summary may be, in tokens.
    pub summary_max_output: u64,
}

impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            auto_compact: true,
            background: true,
            compact_at: 0.85,
            prepare_at: 0.70,
            keep_recent_tokens: 0,
            instruction_names: DEFAULT_NAMES
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            instructions_cap: DEFAULT_CAP,
            summary_max_output: 16_384,
        }
    }
}

/// What a session's context is made from.
pub struct ContextParts {
    /// The facts of section 2 of the system prompt.
    pub environment: Environment,
    /// The user's text, appended last to the system prompt
    /// (`--system-append`).
    pub append: Option<String>,
    /// Where instruction files are read.
    pub instructions: Arc<dyn InstructionFiles>,
    /// The directory of the user's own instruction file: the configuration
    /// directory.
    pub user_dir: Option<AbsPath>,
    /// The thresholds and the names.
    pub settings: ContextSettings,
    /// The session's plan, which a compaction carries across.
    pub plan: Option<Arc<PlanBoard>>,
    /// A key that stays the same for the session, for providers that route
    /// requests with one key to one cache.
    pub cache_key: Option<String>,
    /// Where the repository map comes from. `None` gives no map.
    pub map: Option<RepoMap>,
    /// Where the project profile, section 5 of the system prompt, comes
    /// from. `None` gives no section.
    pub profile: Option<Arc<dyn ProfileSource>>,
    /// Where sections 6 and 7 of the system prompt come from: the index of
    /// skills and tool sources, and the extensions' own text. `None` gives
    /// neither.
    pub extensions: Option<Arc<dyn ExtensionsSource>>,
}

impl ContextParts {
    /// A context with no instruction files, no environment facts and the
    /// default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            environment: Environment::default(),
            append: None,
            instructions: Arc::new(NoInstructionFiles),
            user_dir: None,
            settings: ContextSettings::default(),
            plan: None,
            cache_key: None,
            map: None,
            profile: None,
            extensions: None,
        }
    }
}

impl Default for ContextParts {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ContextParts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextParts")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

/// The definition of a tool as a request declares it.
#[must_use]
pub fn definition(spec: &ToolSpec) -> ToolDefinition {
    ToolDefinition {
        name: spec.name.clone(),
        description: spec.description.clone(),
        schema: spec.parameters.clone(),
    }
}

/// The size of tool definitions as the budget counts them.
fn tools_bytes(tools: &[ToolDefinition]) -> u64 {
    tools
        .iter()
        .map(|tool| {
            (tool.name.len() + tool.description.len() + tool.schema.to_string().len()) as u64
        })
        .sum()
}

/// The size of a request's content in bytes, as the budget counts it: its
/// system prompt, its tools and its messages. A summary request's, for what
/// its refusal teaches the budget.
pub(crate) fn request_bytes(request: &cineris_llm::ModelRequest) -> u64 {
    request.system.len() as u64
        + tools_bytes(&request.tools)
        + request.messages.iter().map(message_bytes).sum::<u64>()
}

/// Whether two epochs send the same prefix: the same system prompt and
/// the same tools, in the same order.
pub(crate) fn same_prefix(one: &EpochStart, other: &EpochStart) -> bool {
    one.system == other.system && one.tools == other.tools
}

/// The log positions of the items of the history the last summary left,
/// the summary first: what the history before each summary held after the
/// item it covers through, as the live session replayed it. With no
/// summary, every item.
///
/// The item covered through is looked for from the end: what a summary
/// covers comes just before it, and a log written before every item had an
/// id of its own (the core's notice of a change from outside, before the
/// review of step 15) can hold an id twice.
fn held_after_summaries(items: &[Item]) -> Vec<usize> {
    let mut held: Vec<usize> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if let Item::Summary(summary) = item {
            let after = summary.covers_through.as_ref().and_then(|through| {
                held.iter()
                    .rposition(|&at| items[at].id() == Some(through.as_str()))
            });
            let kept: Vec<usize> = after.map_or_else(Vec::new, |after| {
                held[after + 1..]
                    .iter()
                    .copied()
                    .filter(|&at| !matches!(items[at], Item::Summary(_)))
                    .collect()
            });
            held = std::iter::once(index).chain(kept).collect();
        } else {
            held.push(index);
        }
    }
    held
}

/// A session's context, as the loop holds it.
pub(crate) struct Context {
    pub(crate) parts: ContextParts,
    /// The definitions of the session's tools now, for the next epoch: its
    /// own tools, then those exposed directly as the last epoch to begin
    /// found them.
    pub(crate) tools: Vec<ToolDefinition>,
    /// The definitions of the session's own tools, which every epoch
    /// declares first.
    pub(crate) base: Vec<ToolDefinition>,
    /// The names the epoch in force declares beyond `base`: tools exposed
    /// directly, which its rounds find by them.
    pub(crate) declared: crate::toolset::ExposedNames,
    /// The epoch in force, and its number on the branch.
    pub(crate) epoch: Option<EpochStart>,
    pub(crate) epoch_number: u64,
    /// Set when the context is read from the store: before the next turn
    /// the epoch is held against the prompt the harness would build now.
    pub(crate) unchecked: bool,
    pub(crate) history: History,
    /// What the model has of each instruction file.
    pub(crate) given: Given,
    /// The project profile the model has: the hash of the section its
    /// epoch's prompt holds, or of the last notice that replaced it.
    /// `None` when it has none.
    pub(crate) given_profile: Option<cineris_base::ContentHash>,
    /// The index of section 6 the model has: the hash of the one its
    /// epoch's prompt holds, or of the last notice that replaced it. `None`
    /// when it has none.
    pub(crate) given_index: Option<cineris_base::ContentHash>,
    /// The extensions' texts of section 7 the model has: those its epoch's
    /// prompt holds, less those withdrawn since. Empty after a load until
    /// the epoch is held against the prompt the harness would build now.
    pub(crate) given_texts: Vec<TextMark>,
    /// Whether the epoch's history withdrew an extension's text, as the
    /// session read again from its branch (`load`) finds it: such an epoch
    /// is not gone on with. The live session needs no such mark: a text it
    /// withdraws leaves `given_texts`, and an epoch is held against the
    /// prompt the harness would build only when the session is read again.
    pub(crate) withdrew: bool,
    /// The extensions whose text the history since the last summary
    /// withdrew or named as gone, each as the notice named it (as code),
    /// each once: the next summary is asked to leave out what that text
    /// asked for.
    pub(crate) withdrawn: Vec<String>,
    pub(crate) budget: Budget,
    /// The date the epoch's history tells the model.
    pub(crate) date: Option<String>,
    /// The user's last message on the branch.
    pub(crate) last_user: Option<Vec<Part>>,
    /// The artifacts of the last rounds, newest last.
    pub(crate) artifacts: VecDeque<Vec<ArtifactRef>>,
    /// The state the last summary on the branch carried.
    pub(crate) carried_before: Option<Value>,
    /// The files the tools' results say were read or changed since the
    /// last summary: what the next one carries with `carried_before`.
    pub(crate) touched: Touched,
    /// The request before this one, for where the next first differs.
    pub(crate) last_shape: Option<Shape>,
    /// The size of the request in flight, for the ratio of bytes to tokens.
    pub(crate) sent_bytes: u64,
    /// The stable prefix of the last request, with what it is compared
    /// under: a debug build's check.
    pub(crate) last_prefix: Option<(u64, Vec<u8>)>,
    /// The main request in flight, until the speed it was sent at is known.
    pub(crate) in_flight: Option<InFlight>,
}

impl Context {
    pub(crate) fn new(parts: ContextParts, tools: &[&ToolSpec]) -> Self {
        Self {
            parts,
            tools: tools.iter().map(|spec| definition(spec)).collect(),
            base: tools.iter().map(|spec| definition(spec)).collect(),
            declared: crate::toolset::ExposedNames::default(),
            epoch: None,
            epoch_number: 0,
            unchecked: false,
            history: History::default(),
            given: Given::default(),
            given_profile: None,
            given_index: None,
            given_texts: Vec::new(),
            withdrew: false,
            withdrawn: Vec::new(),
            budget: Budget::default(),
            date: None,
            last_user: None,
            artifacts: VecDeque::new(),
            carried_before: None,
            touched: Touched::default(),
            last_shape: None,
            sent_bytes: 0,
            last_prefix: None,
            in_flight: None,
        }
    }

    /// Fixes an epoch read without variants (a log written before step
    /// 16, or with a choice this build does not know) to `variants`, the
    /// main model's in force as it is read, so that its requests and an
    /// epoch begun from it carry them, and do not follow a model built again
    /// later (the open item `an-epoch-read-without-its-variants`,
    /// closed in step 24).
    pub(crate) fn fix_variants(&mut self, variants: &cineris_llm::Variants) {
        if let Some(epoch) = &mut self.epoch
            && epoch.variants.is_none()
        {
            epoch.variants = Some(variants.clone());
        }
    }

    /// Notes an extension whose text was withdrawn or named as gone, as
    /// the notice named it, once.
    pub(crate) fn note_withdrawn(&mut self, shown: String) {
        if !self.withdrawn.contains(&shown) {
            self.withdrawn.push(shown);
        }
    }

    /// Replaces what the context holds with the session as the store has
    /// it: the epoch in force on the branch, and the history from its last
    /// summary on.
    pub(crate) fn load(&mut self, opened: &Opened) {
        self.unchecked = true;
        // The count was of the history as it was; the ratio of bytes to
        // tokens is still the model's.
        self.budget.new_epoch();
        self.epoch = opened.epochs.last().map(|(_, epoch)| epoch.clone());
        self.epoch_number = opened.epochs.len() as u64;
        self.fix_declared();
        self.carried_before.clone_from(&opened.carried);
        self.history = History::default();

        let items = &opened.items;
        let summary = items
            .iter()
            .rposition(|item| matches!(item, Item::Summary(_)));
        // What was produced since the prompt and tools were last other than
        // the epoch's is replayed with its reasoning; anything older, as the
        // live session did when that epoch began, without it.
        let current = self.epoch.clone();
        let since = current.as_ref().map_or(usize::MAX, |now| {
            let mut since = usize::MAX;
            for (at, epoch) in opened.epochs.iter().rev() {
                if !same_prefix(epoch, now) {
                    break;
                }
                since = *at;
            }
            since
        });
        let held = held_after_summaries(items);
        if let (Some(at), Some((first, rest))) = (summary, held.split_first()) {
            self.history.push(&items[*first]);
            for &index in rest {
                // The old epoch's map is not replayed: the new epoch has its
                // own (`History::extend_projected`).
                // Nor is a notice of the old epoch's profile, or of what
                // its extensions gave: the new epoch's prompt holds them as
                // they were then.
                if index < at
                    && matches!(&items[index], Item::Notice(notice) if matches!(notice.source, NoticeSource::Map | NoticeSource::Profile | NoticeSource::Extensions))
                {
                    continue;
                }
                // The turns the summary did not cover are replayed after it,
                // without their reasoning.
                if index > at && index >= since {
                    self.history.push(&items[index]);
                } else {
                    self.history.push_projected(&items[index]);
                }
            }
        } else {
            for (index, item) in items.iter().enumerate() {
                if index >= since {
                    self.history.push(item);
                } else {
                    self.history.push_projected(item);
                }
            }
        }

        // What the model has of the instruction files: what the prompt
        // gave when the epoch began (a change of model goes on with it),
        // then the notices since, and none from before the last summary,
        // which the history no longer holds.
        let first = opened
            .epochs
            .iter()
            .rposition(|(_, epoch)| epoch.reason != Some(EpochReason::Model));
        let (epoch_from, marks) = first
            .and_then(|first| opened.epochs.get(first))
            .map_or((0, &[][..]), |(at, epoch)| (*at, &epoch.instructions[..]));
        self.given = Given::from_marks(marks);
        // And of the project profile, the same way: what the prompt held,
        // then the last notice that replaced it.
        self.given_profile = first
            .and_then(|first| opened.epochs.get(first))
            .and_then(|(_, epoch)| epoch.profile);
        // And of the index, the same way; and whether the epoch withdrew an
        // extension's text. The texts themselves are known once the epoch
        // is held against the prompt the harness would build now, which
        // goes on with it only when that prompt holds the epoch's.
        let epoch_index = first
            .and_then(|first| opened.epochs.get(first))
            .and_then(|(_, epoch)| epoch.index);
        self.given_index = epoch_index;
        self.given_texts.clear();
        self.withdrew = false;
        let notices_from = epoch_from.max(summary.map_or(0, |at| at + 1));
        for item in items.iter().skip(notices_from) {
            if let Item::Notice(notice) = item {
                if notice.source == NoticeSource::Instructions {
                    self.given.note(&notice.text);
                } else if notice.source == NoticeSource::Profile {
                    self.given_profile = profile::told(&notice.text);
                } else if notice.source == NoticeSource::Extensions {
                    match extensions::told(&notice.text) {
                        extensions::Told::Index(index) => self.given_index = index,
                        // It is the first of its epoch's notices of the
                        // source: what it says is what the epoch began with.
                        extensions::Told::Again | extensions::Told::Replaced => {}
                        extensions::Told::Withdrawn => self.withdrew = true,
                    }
                }
            }
        }
        // The texts withdrawn or named as gone since the last summary, in
        // every epoch since: what the next one is to leave out.
        self.withdrawn.clear();
        for item in items.iter().skip(summary.map_or(0, |at| at + 1)) {
            if let Item::Notice(notice) = item
                && notice.source == NoticeSource::Extensions
            {
                let names = extensions::withdrawn_name(&notice.text)
                    .map(|name| vec![name.to_owned()])
                    .unwrap_or_else(|| extensions::replaced_names(&notice.text));
                for name in names {
                    self.note_withdrawn(name);
                }
            }
        }
        // The date the history tells: its summary's, or its first user
        // message's, or a later notice's.
        self.date = None;
        for item in items.iter().skip(summary.unwrap_or(0)) {
            let told = match item {
                Item::Summary(summary) => told_date(&summary.text).map(str::to_owned),
                // Only the harness's own date notice: the text of an
                // instruction file, a plan, a check's output or the
                // repository map can say "Today's date is" too (the review
                // of step 18).
                Item::Notice(notice)
                    if notice.source == NoticeSource::Harness
                        && notice.text.starts_with("Today's date is ") =>
                {
                    told_date(&notice.text).map(str::to_owned)
                }
                Item::UserMessage(user) if self.date.is_none() => user
                    .created_at
                    .as_ref()
                    .and_then(|at| at.as_str().get(..10))
                    .map(str::to_owned),
                _ => None,
            };
            if told.is_some() {
                self.date = told;
            }
        }
        // Its user's last message, and the artifacts of the last rounds.
        self.last_user = None;
        self.artifacts.clear();
        for item in items {
            self.note(item);
        }
        // The files the tools touched since the last summary, which carried
        // those before it.
        self.touched = Touched::default();
        for item in items.iter().skip(summary.map_or(0, |at| at + 1)) {
            self.touched.note(item);
        }
    }

    /// Keeps what a compaction carries from an item: the user's last
    /// message, and the artifacts of the last rounds.
    fn note(&mut self, item: &Item) {
        match item {
            Item::UserMessage(user) => self.last_user = Some(user.parts.clone()),
            Item::AssistantMessage(_) => {
                self.artifacts.push_back(Vec::new());
                while self.artifacts.len() > ARTIFACT_ROUNDS {
                    self.artifacts.pop_front();
                }
            }
            Item::ToolResult(result) if !result.artifacts.is_empty() => {
                if self.artifacts.is_empty() {
                    self.artifacts.push_back(Vec::new());
                }
                if let Some(round) = self.artifacts.back_mut() {
                    round.extend(result.artifacts.iter().cloned());
                }
            }
            _ => {}
        }
    }

    /// An item was recorded. Items arrive in the order the log has them.
    pub(crate) fn push(&mut self, item: &Item) {
        self.history.push(item);
        self.note(item);
        self.touched.note(item);
    }

    /// The size of the next request's content, in bytes.
    pub(crate) fn content_bytes(&self) -> u64 {
        let (system, tools) = self.epoch.as_ref().map_or((0, 0), |epoch| {
            (epoch.system.len() as u64, tools_bytes(&epoch.tools))
        });
        system + tools + self.history.bytes()
    }

    /// The estimate by source, in tokens.
    pub(crate) fn sources(&self) -> crate::stats::ContextSources {
        let tokens = |bytes| self.budget.tokens(bytes);
        let (system, tools) = self.epoch.as_ref().map_or((0, 0), |epoch| {
            (epoch.system.len() as u64, tools_bytes(&epoch.tools))
        });
        let mut sources = crate::stats::ContextSources {
            system: tokens(system),
            tools: tokens(tools),
            ..crate::stats::ContextSources::default()
        };
        for (source, bytes) in self.history.bytes_by_source(0) {
            let tokens = tokens(bytes);
            match source {
                Source::Summary => sources.summary = tokens,
                Source::User => sources.user = tokens,
                Source::Assistant => sources.assistant = tokens,
                Source::ToolResults => sources.tool_results = tokens,
                Source::Notice => sources.notices = tokens,
            }
        }
        sources
    }

    /// The content of the next request.
    pub(crate) fn assemble(&self) -> Assembled {
        let (system, tools) = self
            .epoch
            .as_ref()
            .map(|epoch| (epoch.system.clone(), epoch.tools.clone()))
            .unwrap_or_default();
        Assembled {
            system,
            tools,
            messages: self.history.shared(),
            cache: CacheHints {
                stable_prefix: true,
                history: true,
                lifetime: None,
                key: self.parts.cache_key.clone(),
            },
        }
    }

    /// Begins an epoch. With `history`, it is the new epoch's (a
    /// compaction's); without, the history goes on, and when the new
    /// prefix is not the old one every reasoning block in it is dropped.
    pub(crate) fn begin(&mut self, epoch: EpochStart, history: Option<History>) {
        let keeps_prefix = self
            .epoch
            .as_ref()
            .is_some_and(|before| same_prefix(before, &epoch));
        match history {
            Some(history) => {
                // What the provider counted was the old history's.
                self.history = history;
                self.budget.new_epoch();
                // The summary left out what a withdrawn text asked for.
                self.withdrawn.clear();
            }
            None if !keeps_prefix => {
                self.history.project_all();
                self.budget.new_epoch();
            }
            None => {}
        }
        if epoch.reason != Some(EpochReason::Model) {
            self.given = Given::from_marks(&epoch.instructions);
            self.given_profile = epoch.profile;
            self.given_index = epoch.index;
            // The texts of the new prompt are its own, which the loop gives
            // as it begins the epoch (`EpochStart` does not record them).
            self.given_texts.clear();
            self.withdrew = false;
        }
        self.epoch = Some(epoch);
        self.epoch_number += 1;
        self.unchecked = false;
        self.fix_declared();
    }

    /// The tools the next epoch declares: the session's own, then `exposed`
    /// (`docs/architecture/13-mcp.md`, "How MCP tools reach the model").
    pub(crate) fn expose(&mut self, exposed: &[ToolSpec]) {
        self.tools.clone_from(&self.base);
        self.tools.extend(exposed.iter().map(definition));
    }

    /// Whether `tools`, an epoch's, begin with the session's own tools as
    /// they are now and add only names of their own: what a resume goes on
    /// under. What the epoch exposed directly is its own, fixed for it.
    pub(crate) fn same_base(&self, tools: &[ToolDefinition]) -> bool {
        tools.len() >= self.base.len()
            && tools[..self.base.len()] == self.base[..]
            && tools[self.base.len()..]
                .iter()
                .all(|tool| !self.base.iter().any(|own| own.name == tool.name))
    }

    /// Sets the names the epoch in force declares beyond the session's own
    /// tools, for its rounds to find.
    fn fix_declared(&self) {
        let names = self.epoch.as_ref().map_or_else(Default::default, |epoch| {
            epoch
                .tools
                .iter()
                .filter(|tool| !self.base.iter().any(|own| own.name == tool.name))
                .map(|tool| tool.name.clone())
                .collect()
        });
        *self
            .declared
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = names;
    }
}

#[cfg(test)]
mod tests;
