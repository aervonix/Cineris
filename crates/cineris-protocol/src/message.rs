//! The neutral conversation model: a message is a role and an ordered list
//! of parts (`docs/architecture/04-providers.md`, "The conversation model").
//!
//! Every part of an assistant message can carry `raw`: the provider's own
//! JSON for that block, exactly as it arrived. Replay to the same protocol
//! sends the raw block back unchanged, which is what keeps signatures and
//! encrypted reasoning valid. Anything else gets the neutral fields.

use std::borrow::Cow;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::{ArtifactId, CallId, ModelId, ProviderId, RawJson};
use crate::open::{open_enum, open_union};

open_enum! {
    /// Who a message is from.
    pub enum Role {
        /// The user, or the harness speaking for the user.
        User => "user",
        /// The model.
        Assistant => "assistant",
        /// The results of the tool calls in the assistant message before it,
        /// in call order.
        Tool => "tool",
    }
}

/// A piece of text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TextPart {
    /// The text.
    pub text: String,
    /// The provider's own block, on assistant messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<RawJson>,
}

/// An image. Input only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ImagePart {
    /// The media type, for example `image/png`.
    pub media_type: String,
    /// The image bytes in base64. Exactly one of `data` and `artifact` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// The stored artifact that holds the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<ArtifactId>,
}

/// A request by the model to run a tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolCallPart {
    /// The provider's id for the call. Its result names it.
    pub id: CallId,
    /// The tool's name.
    pub name: String,
    /// The arguments, as the JSON value the model wrote. When the model's
    /// text was not valid JSON this is that text as a JSON string, and the
    /// call's result is an error that says so.
    pub arguments: Value,
    /// The provider's own block. A protocol with a second id for the call
    /// keeps it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<RawJson>,
}

/// The result of one tool call, as the model sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolResultPart {
    /// The call this answers.
    pub call_id: CallId,
    /// What the model is shown: text and images.
    pub content: Vec<Part>,
    /// Whether the call failed. A failure is a result, written so the model
    /// can correct itself.
    #[serde(default)]
    pub is_error: bool,
}

/// Reasoning by the model.
///
/// Its text is held once (since the reasoning-once step). The provider's
/// block usually holds the same text (Anthropic's `thinking` member,
/// `openai-chat`'s `reasoning_content` and `reasoning_details`), so in
/// memory the block is kept as a frame: the block with each place its text
/// stood, as [`write_json_string_contents`] writes it, taken out, and where
/// those places were. [`raw`](Self::raw) puts the text back and gives the
/// block's own bytes. The text itself is shared by the part's clones, so
/// the copy of the conversation each request is built from does not copy
/// it. In the session log and over RPC the part is written and read as
/// `text` and the whole `raw` block, as before.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
// A client sees the part as it was before the step: its description is the
// first line above, and the frame is this build's own business.
#[cfg_attr(feature = "schema", schemars(description = "Reasoning by the model."))]
pub struct ReasoningPart {
    /// The visible reasoning or its summary. Often empty.
    #[cfg_attr(feature = "schema", schemars(with = "String", default = "String::new"))]
    text: Arc<str>,
    /// The provider's own block, which holds the opaque payload (a
    /// signature, encrypted content). It is replayed unchanged to a model
    /// that can read it and dropped for any other.
    #[cfg_attr(feature = "schema", schemars(with = "Option<RawJson>"))]
    raw: Option<Framed>,
}

/// The shortest text that is taken out of its block. A shorter one saves
/// too little to be worth the search, and could be found by chance inside
/// a signature: harmless, as the block is rebuilt from the same bytes, but
/// to no purpose.
const FRAMED_FROM: usize = 64;

/// A stored block, held without the part's text ([`ReasoningPart`]).
#[derive(Clone, PartialEq, Eq)]
struct Framed {
    /// The block, without the text's written form at each of `holes`.
    frame: Box<str>,
    /// Where the text stood, as offsets into `frame`, in order. Empty for a
    /// block held whole.
    holes: Box<[usize]>,
    /// Whether the block is one JSON object, white space around it allowed:
    /// what a request writer checks before it sends a stored block, asked
    /// once here and not at every request.
    object: bool,
    /// The white space before the block's first character and after its
    /// last, in bytes, which a request writer leaves out.
    lead: usize,
    tail: usize,
    /// The block's length, rebuilt.
    len: usize,
}

impl Framed {
    /// The block `raw` of a part whose text is `text`: framed where the
    /// text's written form is found in it, whole otherwise. Rebuilt with the
    /// same text, it is `raw`'s bytes exactly.
    fn new(text: &str, raw: RawJson) -> Self {
        let block = raw.as_str();
        // White space as `trim_start` and `trim_end` take it, through a
        // closure of this crate's own. They pass `char::is_whitespace`, and
        // at "s" and "z" a crate shares the generic instantiations it builds
        // with the crates built on it: this crate's, built for size, was the
        // index's and the provider protocols' too (decision 0036, "Functions
        // kept inline").
        let space = |c: char| c.is_whitespace();
        let start = block.trim_start_matches(space);
        let object =
            start.starts_with('{') && serde_json::from_str::<serde::de::IgnoredAny>(block).is_ok();
        let lead = block.len() - start.len();
        let tail = block.len() - block.trim_end_matches(space).len();
        let len = block.len();
        let whole = |raw: RawJson| Self {
            frame: raw.into_string().into_boxed_str(),
            holes: Box::new([]),
            object,
            lead,
            tail,
            len,
        };
        if text.len() < FRAMED_FROM {
            return whole(raw);
        }
        let mut written = String::new();
        write_json_string_contents(&mut written, text);
        let mut frame = String::new();
        let mut holes = Vec::new();
        let mut from = 0;
        for (at, _) in block.match_indices(written.as_str()) {
            if holes.is_empty() {
                frame.reserve_exact(block.len() - written.len());
            }
            frame.push_str(&block[from..at]);
            holes.push(frame.len());
            from = at + written.len();
        }
        if holes.is_empty() {
            return whole(raw);
        }
        frame.push_str(&block[from..]);
        Self {
            frame: frame.into_boxed_str(),
            holes: holes.into_boxed_slice(),
            object,
            lead,
            tail,
            len,
        }
    }

    /// Appends the block, `text` put back where it stood.
    #[inline]
    fn write(&self, text: &str, out: &mut String) {
        let mut from = 0;
        for &at in &self.holes {
            out.push_str(&self.frame[from..at]);
            write_json_string_contents(out, text);
            from = at;
        }
        out.push_str(&self.frame[from..]);
    }

    /// The block, `text` put back where it stood: borrowed when it is held
    /// whole.
    fn rebuilt<'a>(&'a self, text: &str) -> Cow<'a, str> {
        if self.holes.is_empty() {
            return Cow::Borrowed(&self.frame);
        }
        let mut out = String::with_capacity(self.len);
        self.write(text, &mut out);
        Cow::Owned(out)
    }
}

impl ReasoningPart {
    /// A part with its text and the provider's block, if there is one.
    #[must_use]
    pub fn new(text: impl Into<String>, raw: Option<RawJson>) -> Self {
        let text: String = text.into();
        let raw = raw.map(|raw| Framed::new(&text, raw));
        // Held at its length, whatever a streamed text had grown to.
        Self {
            text: Arc::from(text),
            raw,
        }
    }

    /// The visible reasoning or its summary. Often empty.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the part has the provider's block.
    #[must_use]
    pub fn has_raw(&self) -> bool {
        self.raw.is_some()
    }

    /// The provider's block, exactly as it was given: rebuilt with the text
    /// when it is held without it.
    #[must_use]
    pub fn raw(&self) -> Option<Cow<'_, str>> {
        self.raw.as_ref().map(|raw| raw.rebuilt(&self.text))
    }

    /// The provider's block, as [`raw`](Self::raw) gives it, as a
    /// [`RawJson`].
    #[must_use]
    pub fn raw_json(&self) -> Option<RawJson> {
        self.raw().map(|raw| RawJson::new(raw.into_owned()))
    }

    /// Appends the provider's block to `out`, exactly as it was given, with
    /// no copy of it on the way. Returns whether there was one.
    #[inline]
    pub fn write_raw(&self, out: &mut String) -> bool {
        match &self.raw {
            Some(raw) => {
                out.reserve(raw.len);
                raw.write(&self.text, out);
                true
            }
            None => false,
        }
    }

    /// Appends the provider's block to `out` as a request sends a stored
    /// block: without the white space around it, and only when it is one
    /// JSON object (a block that is anything else, a damaged log's or text
    /// made to close the request's array and open another message, is not
    /// sent). Written straight from the frame and the text, with no copy of
    /// the block on the way. Returns whether it was written.
    #[inline]
    pub fn write_raw_object(&self, out: &mut String) -> bool {
        let Some(raw) = self.raw.as_ref().filter(|raw| raw.object) else {
            return false;
        };
        let start = out.len();
        out.reserve(raw.len - raw.lead - raw.tail);
        raw.write(&self.text, out);
        out.truncate(out.len() - raw.tail);
        if raw.lead > 0 {
            out.drain(start..start + raw.lead);
        }
        true
    }

    /// How long what [`write_raw_object`](Self::write_raw_object) writes
    /// is, when it writes anything: for a writer that sizes its buffer
    /// first.
    #[must_use]
    pub fn raw_object_len(&self) -> Option<usize> {
        let raw = self.raw.as_ref().filter(|raw| raw.object)?;
        Some(raw.len - raw.lead - raw.tail)
    }

    /// The part without the provider's block: what a protocol that did not
    /// write it is sent.
    #[must_use]
    pub fn without_raw(mut self) -> Self {
        self.raw = None;
        self
    }

    /// A part of the same text and no block, sharing the text: what
    /// [`without_raw`](Self::without_raw) makes of a clone, without
    /// copying the block only to drop it.
    #[must_use]
    pub fn text_only(&self) -> Self {
        Self {
            text: Arc::clone(&self.text),
            raw: None,
        }
    }

    /// The bytes the part holds on the heap: its text's, which its clones
    /// share, and its block's. For the tests that count what a session
    /// holds.
    #[must_use]
    pub fn held_bytes(&self) -> usize {
        self.text.len()
            + self.raw.as_ref().map_or(0, |raw| {
                raw.frame.len() + std::mem::size_of_val::<[usize]>(&raw.holes)
            })
    }

    /// Whether `self` and `other` share one copy of their text: a clone
    /// does. For the tests that count what a session holds.
    #[must_use]
    pub fn shares_text_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.text, &other.text)
    }
}

impl std::fmt::Debug for ReasoningPart {
    // As the fields were printed before the text was held once: the whole
    // block.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReasoningPart")
            .field("text", &&*self.text)
            .field("raw", &self.raw_json())
            .finish()
    }
}

impl Serialize for ReasoningPart {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let raw = self.raw();
        let mut state =
            serializer.serialize_struct("ReasoningPart", 1 + usize::from(raw.is_some()))?;
        state.serialize_field("text", &*self.text)?;
        match &raw {
            Some(raw) => state.serialize_field("raw", raw.as_ref())?,
            None => state.skip_field("raw")?,
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for ReasoningPart {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The part as it is written.
        #[derive(Deserialize)]
        #[serde(rename = "ReasoningPart")]
        struct Wire {
            #[serde(default)]
            text: String,
            #[serde(default)]
            raw: Option<RawJson>,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(Self::new(wire.text, wire.raw))
    }
}

/// Appends `text` as the inside of a JSON string, without its quotes,
/// escaped the shortest way JSON allows: a quote and a backslash, a line
/// feed, a carriage return and a tab by their short escapes, the other
/// control characters as `\u00XX`, and nothing else. Text that is not ASCII
/// is written as it is. It is how the provider protocols write a string
/// into a request and into a stored block, and how a [`ReasoningPart`]
/// finds its text in its block.
#[inline]
pub fn write_json_string_contents(out: &mut String, text: &str) {
    out.reserve(text.len());
    let bytes = text.as_bytes();
    let mut plain_from = 0;
    let mut at = 0;
    while let Some(found) = next_to_escape(bytes, at) {
        let byte = bytes[found];
        // Every byte that is escaped is ASCII, so `found` is a character
        // boundary.
        out.push_str(&text[plain_from..found]);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push_str("\\u00");
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0xf)]));
            }
        }
        plain_from = found + 1;
        at = found + 1;
    }
    out.push_str(&text[plain_from..]);
}

/// Where the next byte from `from` on is that a JSON string escapes: a
/// quote, a backslash or a control character. Eight bytes are looked at
/// together where none of them is one, which is most of any text: a
/// request writes every replayed reasoning's text this way, each time.
#[inline]
fn next_to_escape(bytes: &[u8], from: usize) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    // Whether a byte of `word` may be zero: never wrong when there is one.
    let may_have_zero = |word: u64| word.wrapping_sub(ONES) & !word & HIGHS != 0;
    let needs = |byte: u8| byte < 0x20 || byte == b'"' || byte == b'\\';
    let mut at = from;
    while let Some(chunk) = bytes.get(at..at + 8) {
        let mut eight = [0; 8];
        eight.copy_from_slice(chunk);
        let word = u64::from_le_bytes(eight);
        // A byte below 0x20 is one whose value less 0x20 borrows into its
        // high bit while its own high bit is clear.
        let control = word.wrapping_sub(ONES * 0x20) & !word & HIGHS != 0;
        let quote = may_have_zero(word ^ (ONES * u64::from(b'"')));
        let backslash = may_have_zero(word ^ (ONES * u64::from(b'\\')));
        if (control || quote || backslash)
            && let Some(i) = chunk.iter().position(|&byte| needs(byte))
        {
            return Some(at + i);
        }
        at += 8;
    }
    bytes[at.min(bytes.len())..]
        .iter()
        .position(|&byte| needs(byte))
        .map(|i| at + i)
}

/// Something the provider produced that the neutral model does not name:
/// server-side tool use and its results, compaction blocks, fallback markers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProviderBlockPart {
    /// The provider's name for the block type, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_type: Option<String>,
    /// The provider's own block.
    pub raw: RawJson,
}

open_union! {
    /// One part of a message.
    pub enum Part [kind] {
        /// Text.
        Text(TextPart) => "text",
        /// An image.
        Image(ImagePart) => "image",
        /// A tool call by the model.
        ToolCall(ToolCallPart) => "tool_call",
        /// The result of a tool call.
        ToolResult(ToolResultPart) => "tool_result",
        /// Reasoning by the model.
        Reasoning(ReasoningPart) => "reasoning",
        /// A provider block with no neutral form.
        ProviderBlock(ProviderBlockPart) => "provider_block",
    }
}

impl Part {
    /// A text part with no raw block.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextPart {
            text: text.into(),
            raw: None,
        })
    }
}

/// What produced an assistant message. Raw blocks are valid only for replay
/// to the same protocol, and to a model that can read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Origin {
    /// The wire dialect, for example `anthropic-messages`.
    pub protocol: String,
    /// The provider.
    pub provider: ProviderId,
    /// The model.
    pub model: ModelId,
    /// The account or organisation the credential belonged to, where the
    /// provider ties opaque reasoning to it. Never the credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_scope: Option<String>,
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Message {
    /// Who it is from.
    pub role: Role,
    /// Its content, in order.
    pub parts: Vec<Part>,
    /// For an assistant message: what produced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}
