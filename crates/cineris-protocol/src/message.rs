//! The neutral conversation model: a message is a role and an ordered list
//! of parts (`docs/architecture/04-providers.md`, "The conversation model").
//!
//! Every part of an assistant message can carry `raw`: the provider's own
//! JSON for that block, exactly as it arrived. Replay to the same protocol
//! sends the raw block back unchanged, which is what keeps signatures and
//! encrypted reasoning valid. Anything else gets the neutral fields.

use std::borrow::Cow;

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
/// block's own bytes. In the session log and over RPC the part is written
/// and read as `text` and the whole `raw` block, as before.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
// A client sees the part as it was before the step: its description is the
// first line above, and the frame is this build's own business.
#[cfg_attr(feature = "schema", schemars(description = "Reasoning by the model."))]
pub struct ReasoningPart {
    /// The visible reasoning or its summary. Often empty.
    #[cfg_attr(feature = "schema", schemars(default))]
    text: String,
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
}

impl Framed {
    /// The block `raw` of a part whose text is `text`: framed where the
    /// text's written form is found in it, whole otherwise. Rebuilt with the
    /// same text, it is `raw`'s bytes exactly.
    fn new(text: &str, raw: RawJson) -> Self {
        let whole = |raw: RawJson| Self {
            frame: raw.into_string().into_boxed_str(),
            holes: Box::new([]),
        };
        if text.len() < FRAMED_FROM {
            return whole(raw);
        }
        let mut written = String::new();
        write_json_string_contents(&mut written, text);
        let block = raw.as_str();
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
        }
    }

    /// Appends the block, `text` put back where it stood.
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
        let mut out = String::with_capacity(self.len(text));
        self.write(text, &mut out);
        Cow::Owned(out)
    }

    /// The length of the block, rebuilt.
    fn len(&self, text: &str) -> usize {
        if self.holes.is_empty() {
            return self.frame.len();
        }
        self.frame.len() + self.holes.len() * json_string_contents_len(text)
    }
}

impl ReasoningPart {
    /// A part with its text and the provider's block, if there is one.
    #[must_use]
    pub fn new(text: impl Into<String>, raw: Option<RawJson>) -> Self {
        let mut text = text.into();
        // A streamed text has grown by doubling: up to twice its length.
        text.shrink_to_fit();
        let raw = raw.map(|raw| Framed::new(&text, raw));
        Self { text, raw }
    }

    /// The visible reasoning or its summary. Often empty.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text, moved out. The block, if any, goes with the rest.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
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
    pub fn write_raw(&self, out: &mut String) -> bool {
        match &self.raw {
            Some(raw) => {
                out.reserve(raw.len(&self.text));
                raw.write(&self.text, out);
                true
            }
            None => false,
        }
    }

    /// The part without the provider's block: what a protocol that did not
    /// write it is sent.
    #[must_use]
    pub fn without_raw(mut self) -> Self {
        self.raw = None;
        self
    }

    /// The bytes the part holds on the heap: its text's and its block's.
    /// For the tests that count what a session holds.
    #[must_use]
    pub fn held_bytes(&self) -> usize {
        self.text.capacity()
            + self.raw.as_ref().map_or(0, |raw| {
                raw.frame.len() + std::mem::size_of_val::<[usize]>(&raw.holes)
            })
    }
}

impl std::fmt::Debug for ReasoningPart {
    // As the fields were printed before the text was held once: the whole
    // block.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReasoningPart")
            .field("text", &self.text)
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
        state.serialize_field("text", &self.text)?;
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
pub fn write_json_string_contents(out: &mut String, text: &str) {
    out.reserve(text.len());
    let mut plain_from = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x00..=0x1f => "",
            _ => continue,
        };
        // Every byte matched above is ASCII, so `at` is a character boundary.
        out.push_str(&text[plain_from..at]);
        if escape.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.push_str("\\u00");
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        } else {
            out.push_str(escape);
        }
        plain_from = at + 1;
    }
    out.push_str(&text[plain_from..]);
}

/// The length [`write_json_string_contents`] writes `text` in.
fn json_string_contents_len(text: &str) -> usize {
    text.len()
        + text
            .bytes()
            .map(|byte| match byte {
                b'"' | b'\\' | b'\n' | b'\r' | b'\t' => 1,
                0x00..=0x1f => 5,
                _ => 0,
            })
            .sum::<usize>()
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
