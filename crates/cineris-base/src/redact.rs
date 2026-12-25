//! The secret filter: masks what looks like a credential in text that is
//! about to be stored (`docs/security.md`, section 4).
//!
//! A [`SecretFilter`] knows two things:
//!
//! - **The harness's own credentials, by value.** Wherever the exact text of
//!   one appears, it is masked, whatever stands around it.
//! - **Well-known key formats.** A token that begins as the keys of a known
//!   service do and goes on as they do is masked: the list is
//!   [`FORMATS`], with a private-key block, a JSON web token, a bearer token
//!   and the password of a web address beside it.
//!
//! **It is best-effort, and says so.** A secret with no recognisable shape
//! (a database password, a key in a format of its own) passes through. So
//! does one that is encoded (base64, URL escapes), or split across two
//! pieces of text. The formats are kept narrow on purpose: what the filter
//! masks in a session log is what a resumed session then shows the model,
//! so a filter that masked ordinary source text would damage the
//! conversation.
//!
//! **It runs once per line of every text artifact,** so it is one pass over
//! the bytes with a table lookup per byte, and allocates only when it finds
//! something. A text with a backslash in it, whose escapes are undone to look
//! behind them ([`SecretFilter::redact_escaped`], what a session's log uses),
//! costs a copy and a pass more for each layer. The cost is measured by an
//! ignored test of this module and recorded in `docs/performance-budgets.md`.
//!
//! The filter is used through `cineris-session`'s `Redactor` hook, which
//! `cineris-core` fills with it, and by the log subscriber of this crate
//! (`cineris_base::log`).

use std::borrow::Cow;
use std::ops::Range;

use crate::secret::{REDACTED, Secret};

/// What takes a secret's place.
pub const MASK: &str = REDACTED;

/// The shortest credential that is masked by value. A shorter one would
/// mask ordinary text: a three-letter password is in every other word.
pub const MIN_VALUE_LEN: usize = 8;

/// The most layers of escapes undone in one text: JSON written in a string
/// of a block's JSON is two.
const MAX_LAYERS: usize = 8;

/// The most times one text is masked. Once is enough but where a credential
/// stands right after another, with nothing between them: only when the
/// first is masked is the second a word of its own.
const MAX_ROUNDS: usize = 8;

/// A credential given by value can begin with this byte.
const VALUE: u8 = 1;
/// A key format, or one of the other shapes, can begin with this byte.
const SHAPE: u8 = 2;

/// Which characters a key's body is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Letters and digits.
    Alnum,
    /// Letters, digits, `_` and `-`.
    Token,
    /// Capital letters and digits.
    UpperDigit,
}

const ALNUM: u8 = 1;
const TOKEN: u8 = 2;
const UPPER_DIGIT: u8 = 4;
/// What a bearer token is made of: letters, digits and `-._~+/=`.
const BEARER: u8 = 8;
/// What the user part of a web address is made of: anything printable but
/// the characters that end it.
const USERINFO: u8 = 16;

/// The classes of each byte.
const CLASSES: [u8; 256] = classes();

const fn classes() -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut byte = 0usize;
    while byte < 256 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the loop stops at 256, so the value fits a byte"
        )]
        let b = byte as u8;
        let mut class = 0u8;
        if b.is_ascii_alphanumeric() {
            class |= ALNUM | TOKEN | BEARER;
        }
        if b == b'_' || b == b'-' {
            class |= TOKEN | BEARER;
        }
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            class |= UPPER_DIGIT;
        }
        if matches!(b, b'.' | b'~' | b'+' | b'/' | b'=') {
            class |= BEARER;
        }
        if b.is_ascii_graphic() && !matches!(b, b'/' | b'@' | b'"' | b'\'' | b'<' | b'>' | b'\\') {
            class |= USERINFO;
        }
        table[byte] = class;
        byte += 1;
    }
    table
}

impl Class {
    const fn bit(self) -> u8 {
        match self {
            Self::Alnum => ALNUM,
            Self::Token => TOKEN,
            Self::UpperDigit => UPPER_DIGIT,
        }
    }
}

fn is(byte: u8, class: u8) -> bool {
    CLASSES[usize::from(byte)] & class != 0
}

/// One well-known key format: a fixed beginning, and a body of one class of
/// characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Whose key it is, for a person reading the list.
    pub name: &'static str,
    /// What every such key begins with.
    pub prefix: &'static str,
    class: Class,
    /// The fewest characters after the prefix.
    min: usize,
    /// The most characters after the prefix, for a key of a fixed length.
    /// A longer run is not this key.
    max: Option<usize>,
    /// Whether the body must hold a digit. For a prefix short enough to
    /// begin an ordinary hyphenated name.
    digit: bool,
}

const fn format(
    name: &'static str,
    prefix: &'static str,
    class: Class,
    min: usize,
    max: Option<usize>,
    digit: bool,
) -> Format {
    Format {
        name,
        prefix,
        class,
        min,
        max,
        digit,
    }
}

/// The key formats the filter knows, each from its service's own
/// documentation of what its keys look like. A prefix that begins another
/// comes after it.
pub const FORMATS: &[Format] = &[
    format("Anthropic", "sk-ant-", Class::Token, 20, None, false),
    format("Stripe", "sk_live_", Class::Alnum, 16, None, false),
    format("Stripe", "sk_test_", Class::Alnum, 16, None, false),
    format("Stripe", "rk_live_", Class::Alnum, 16, None, false),
    format("Stripe", "rk_test_", Class::Alnum, 16, None, false),
    // OpenAI and the many services that copied its `sk-`. Short enough to
    // begin a class name in a stylesheet, so the body must hold a digit.
    format("OpenAI and others", "sk-", Class::Token, 20, None, true),
    format("GitHub", "ghp_", Class::Alnum, 36, None, false),
    format("GitHub", "gho_", Class::Alnum, 36, None, false),
    format("GitHub", "ghu_", Class::Alnum, 36, None, false),
    format("GitHub", "ghs_", Class::Alnum, 36, None, false),
    format("GitHub", "ghr_", Class::Alnum, 36, None, false),
    format("GitHub", "github_pat_", Class::Token, 22, None, false),
    format("GitLab", "glpat-", Class::Token, 20, None, false),
    format("AWS", "AKIA", Class::UpperDigit, 16, Some(16), false),
    format("AWS", "ASIA", Class::UpperDigit, 16, Some(16), false),
    format("Google", "AIza", Class::Token, 35, Some(35), false),
    format("Slack", "xoxb-", Class::Token, 10, None, true),
    format("Slack", "xoxp-", Class::Token, 10, None, true),
    format("Slack", "xoxa-", Class::Token, 10, None, true),
    format("Slack", "xoxr-", Class::Token, 10, None, true),
    format("Slack", "xoxs-", Class::Token, 10, None, true),
    format("Slack", "xoxe-", Class::Token, 10, None, true),
    format("npm", "npm_", Class::Alnum, 36, None, false),
    format("Hugging Face", "hf_", Class::Alnum, 30, None, false),
    format("PyPI", "pypi-", Class::Token, 50, None, false),
];

/// For every pair of bytes, whether a format's prefix begins with it: one
/// bit each.
const FORMAT_PAIRS: [u64; 1024] = format_pairs();

const fn format_pairs() -> [u64; 1024] {
    let mut table = [0u64; 1024];
    let mut n = 0;
    while n < FORMATS.len() {
        let prefix = FORMATS[n].prefix.as_bytes();
        let code = (prefix[0] as usize) << 8 | prefix[1] as usize;
        table[code >> 6] |= 1 << (code & 63);
        n += 1;
    }
    table
}

/// The beginning of a private key in PEM form, up to the kind of key.
const PEM_BEGIN: &str = "-----BEGIN ";
/// The kind of key that is a private one.
const PEM_PRIVATE: &str = "PRIVATE KEY";
/// What ends the first line of a private key: the second is PGP's.
const PEM_LINE_ENDS: [&str; 2] = ["-----", " BLOCK-----"];
/// The beginning of the line that ends a key in PEM form.
const PEM_END: &str = "-----END ";
/// The longest name between `BEGIN` and `PRIVATE KEY`: `ENCRYPTED `,
/// `OPENSSH `, `RSA `, `EC `, `DSA `, `PGP `.
const PEM_KIND_MAX: usize = 16;
/// What begins each of the first two parts of a JSON web token: `{"` in
/// base64.
const JWT_BEGIN: &str = "eyJ";
/// The fewest characters of one part of a JSON web token.
const JWT_PART_MIN: usize = 10;
/// What stands before a bearer token.
const BEARER_WORD: &str = "Bearer ";
/// The fewest characters of a bearer token.
const BEARER_MIN: usize = 20;
/// What separates a web address's scheme from the rest.
const SCHEME_END: &str = "://";

/// Masks credentials in text: the harness's own by value, and anything in a
/// well-known key format.
///
/// It keeps the values it was given, so it prints none of them.
#[derive(Clone)]
pub struct SecretFilter {
    /// The credentials masked by value, longest first, so that a key that
    /// begins as another one does is masked whole.
    values: Vec<Box<[u8]>>,
    /// For each byte, what the filter masks that can begin with it:
    /// [`VALUE`], [`SHAPE`], both or neither.
    starts: [u8; 256],
}

impl Default for SecretFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SecretFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretFilter")
            .field("values", &self.values.len())
            .field("formats", &FORMATS.len())
            .finish()
    }
}

impl SecretFilter {
    /// A filter that knows the key formats and no credential by value.
    #[must_use]
    pub fn new() -> Self {
        let mut starts = [0u8; 256];
        for format in FORMATS {
            starts[usize::from(format.prefix.as_bytes()[0])] = SHAPE;
        }
        for other in [PEM_BEGIN, JWT_BEGIN, BEARER_WORD, SCHEME_END] {
            starts[usize::from(other.as_bytes()[0])] = SHAPE;
        }
        Self {
            values: Vec::new(),
            starts,
        }
    }

    /// Also masks `secret` wherever its exact text appears.
    ///
    /// A credential shorter than [`MIN_VALUE_LEN`] bytes is not added: it
    /// would mask ordinary text. Whether it was added is the answer of
    /// [`knows`](Self::knows).
    #[must_use]
    pub fn with_value(mut self, secret: &Secret) -> Self {
        self.add_value(secret);
        self
    }

    /// As [`with_value`](Self::with_value), on a filter that exists.
    pub fn add_value(&mut self, secret: &Secret) {
        let value = secret.expose().trim().as_bytes();
        if value.len() < MIN_VALUE_LEN || self.values.iter().any(|known| &**known == value) {
            return;
        }
        self.starts[usize::from(value[0])] |= VALUE;
        self.values.push(value.into());
        self.values
            .sort_by_key(|value| std::cmp::Reverse(value.len()));
    }

    /// How many credentials are masked by value.
    #[must_use]
    pub fn values(&self) -> usize {
        self.values.len()
    }

    /// Whether `secret` is one of the credentials masked by value.
    #[must_use]
    pub fn knows(&self, secret: &Secret) -> bool {
        let value = secret.expose().trim().as_bytes();
        self.values.iter().any(|known| &**known == value)
    }

    /// The text with every credential in it replaced by [`MASK`]. Text with
    /// nothing to mask comes back borrowed, at the cost of one pass.
    #[must_use]
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let bytes = text.as_bytes();
        let Some(first) = self.next(bytes, 0) else {
            return Cow::Borrowed(text);
        };
        let mut masked = String::with_capacity(text.len());
        let mut copied = 0;
        let mut found = Some(first);
        while let Some(range) = found {
            // A match begins and ends between characters: every byte the
            // filter matches on is ASCII, or is a whole credential the
            // caller gave as text.
            masked.push_str(&text[copied..range.start]);
            masked.push_str(MASK);
            copied = range.end;
            found = self.next(bytes, copied);
        }
        masked.push_str(&text[copied..]);
        Cow::Owned(masked)
    }

    /// Whether [`redact`](Self::redact) would change `text`. It stops at
    /// the first credential.
    #[must_use]
    pub fn finds(&self, text: &str) -> bool {
        self.next(text.as_bytes(), 0).is_some()
    }

    /// [`redact`](Self::redact), with what stands behind the escapes of JSON
    /// in `text` masked too: a credential may be spelled with `\u` escapes all
    /// through or in part, in a string of JSON or of JSON inside that. Each is
    /// masked where it is written, escapes and all, and the rest of the text
    /// stays as it was. `text` need not be JSON, nor whole.
    ///
    /// A text with more layers of escapes than are undone, and `\u` escapes
    /// still in the last, is masked whole: what is behind them was not seen.
    #[must_use]
    pub fn redact_escaped<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut masked = Cow::Borrowed(text);
        for _ in 0..MAX_ROUNDS {
            match self.credentials(&masked) {
                Found::Nothing => return masked,
                Found::Credentials(spans) => masked = Cow::Owned(replaced(&masked, &spans)),
                Found::Unseen => break,
            }
        }
        Cow::Owned(MASK.to_owned())
    }

    /// Whether [`redact_escaped`](Self::redact_escaped) would change `text`.
    #[must_use]
    pub fn finds_escaped(&self, text: &str) -> bool {
        !matches!(self.credentials(text), Found::Nothing)
    }

    /// The credentials in `text` and behind every layer of its escapes, by
    /// where they are written in `text`. All of them are found before any is
    /// masked: the part of a key that stands in plain sight may have the
    /// shape of a whole one, and masked first would hide the rest of it.
    fn credentials(&self, text: &str) -> Found {
        // What each layer holds, by where it is in that layer: the text's own
        // first.
        let mut layers = vec![self.spans(text)];
        let mut last = Cow::Borrowed(text);
        while let Some(next) = undone(&last, |_, _| {}) {
            if layers.len() > MAX_LAYERS {
                if last.split('\\').skip(1).any(|rest| unit(rest).is_some()) {
                    return Found::Unseen;
                }
                break;
            }
            layers.push(self.spans(&next));
            last = Cow::Owned(next);
        }
        while layers.last().is_some_and(Vec::is_empty) {
            layers.pop();
        }
        // Where each escape was is only asked for here: next to no text has
        // a credential, and the list is many times as long as the text.
        let mut escapes = Vec::with_capacity(layers.len());
        let mut last = Cow::Borrowed(text);
        for _ in 1..layers.len() {
            let mut of_layer = Escapes(Vec::new());
            let Some(next) = undone(&last, |stands, written| of_layer.0.push((stands, written)))
            else {
                break;
            };
            escapes.push(of_layer);
            last = Cow::Owned(next);
        }
        let Some(mut spans) = layers.pop() else {
            return Found::Nothing;
        };
        while let (Some(outer), Some(escapes)) = (layers.pop(), escapes.pop()) {
            for span in &mut spans {
                *span = escapes.written(span);
            }
            spans.extend(outer);
        }
        Found::Credentials(joined(spans))
    }

    /// Where each credential in plain sight in `text` is, in order.
    fn spans(&self, text: &str) -> Vec<Range<usize>> {
        let mut spans = Vec::new();
        let mut from = 0;
        while let Some(span) = self.next(text.as_bytes(), from) {
            from = span.end;
            spans.push(span);
        }
        spans
    }

    /// Where the first credential at or after byte `from` of `text` is: the
    /// span [`redact`](Self::redact) would replace, which begins and ends
    /// between characters. For a caller that judges a span before masking
    /// it (`cineris-config`'s trust question, since the review of the step
    /// 25 fixes); what this filter masks is unchanged.
    #[must_use]
    pub fn find_from(&self, text: &str, from: usize) -> Option<Range<usize>> {
        self.next(text.as_bytes(), from)
    }

    /// The first credential at or after `from`.
    fn next(&self, bytes: &[u8], from: usize) -> Option<Range<usize>> {
        let mut at = from;
        while at < bytes.len() {
            let starts = self.starts[usize::from(bytes[at])];
            if starts != 0
                && let Some(found) = self.matches_at(bytes, at, starts)
            {
                return Some(self.with_values(bytes, at, found));
            }
            at += 1;
        }
        None
    }

    /// `found`, whose match begins at `at`, and every credential given by
    /// value that begins in it: a known shape may end in the middle of one, a
    /// bearer token at a character that only this key has.
    fn with_values(&self, bytes: &[u8], mut at: usize, mut found: Range<usize>) -> Range<usize> {
        while at < found.end {
            if self.starts[usize::from(bytes[at])] & VALUE != 0
                && let Some(value) = self
                    .values
                    .iter()
                    .find(|value| bytes[at..].starts_with(value))
            {
                found = found.start.min(at)..found.end.max(at + value.len());
            }
            at += 1;
        }
        found
    }

    /// The credential that `at` is the beginning of, if it is one. What is
    /// masked can begin after `at`: the word before a bearer token stays,
    /// and so does the colon before a password.
    fn matches_at(&self, bytes: &[u8], at: usize, starts: u8) -> Option<Range<usize>> {
        let rest = &bytes[at..];
        if starts & VALUE != 0 {
            for value in &self.values {
                if rest.starts_with(value) {
                    return Some(at..at + value.len());
                }
            }
        }
        if starts & SHAPE == 0 {
            return None;
        }
        match rest[0] {
            b':' => return userinfo(bytes, at),
            b'-' => return pem(rest).map(|len| at..at + len),
            _ => {}
        }
        // A key is a word of its own: `task-…` does not hold an `sk-` key.
        if at > 0 && is(bytes[at - 1], TOKEN) && !after_escape(bytes, at) {
            return None;
        }
        match rest[0] {
            b'e' => jwt(rest).map(|len| at..at + len),
            b'B' => bearer(rest).map(|len| at + BEARER_WORD.len()..at + len),
            first => {
                // Most words that begin as a key does are not one, and the
                // second byte says so before any format is tried.
                let code = usize::from(first) << 8 | usize::from(*rest.get(1)?);
                if FORMAT_PAIRS[code >> 6] & (1 << (code & 63)) == 0 {
                    return None;
                }
                FORMATS
                    .iter()
                    .find_map(|format| format.matches(rest))
                    .map(|len| at..at + len)
            }
        }
    }
}

/// What a text holds, behind its escapes too.
enum Found {
    /// No credential.
    Nothing,
    /// These, by where they are written, in order and apart.
    Credentials(Vec<Range<usize>>),
    /// More layers than were undone.
    Unseen,
}

/// `text` with every JSON escape in it undone once. `None` when it has none.
/// Half of a character written as two escapes, alone, is a replacement
/// character, and a backslash that begins no escape stays. `each` is told of
/// every escape, in order: where what it stands for is in the answer, and
/// where it was written.
fn undone(text: &str, mut each: impl FnMut(Range<usize>, Range<usize>)) -> Option<String> {
    let mut next = text.find('\\')?;
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let mut any = false;
    loop {
        out.push_str(&text[from..next]);
        let (character, taken) = escape(&text[next + 1..]).unwrap_or(('\\', 0));
        let begin = out.len();
        out.push(character);
        from = next + 1 + taken;
        if taken > 0 {
            any = true;
            each(begin..out.len(), next..from);
        }
        match text[from..].find('\\') {
            Some(at) => next = from + at,
            None => break,
        }
    }
    out.push_str(&text[from..]);
    any.then_some(out)
}

/// The escapes [`undone`] told of in one layer.
struct Escapes(Vec<(Range<usize>, Range<usize>)>);

impl Escapes {
    /// Where `span` of the text with the escapes undone, which begins and
    /// ends between characters, was written.
    fn written(&self, span: &Range<usize>) -> Range<usize> {
        let place = |at: usize, end: bool| {
            // The escapes that begin before `at`; for a beginning, at it too.
            let before = self
                .0
                .partition_point(|(stands, _)| stands.start < at || (!end && stands.start == at));
            match before.checked_sub(1).map(|last| &self.0[last]) {
                None => at,
                Some((stands, written)) if !end && at < stands.end => written.start,
                Some((stands, written)) => written.end + (at - stands.end),
            }
        };
        place(span.start, false)..place(span.end, true)
    }
}

/// `spans` in order, those that overlap made one.
fn joined(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    spans.sort_unstable_by_key(|span| (span.start, span.end));
    let mut apart: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        match apart.last_mut() {
            Some(last) if span.start < last.end => last.end = last.end.max(span.end),
            _ => apart.push(span),
        }
    }
    apart
}

/// The character the escape stands for whose text after the backslash
/// `rest` begins with, and how much of `rest` it takes.
fn escape(rest: &str) -> Option<(char, usize)> {
    let one = match rest.as_bytes().first()? {
        b'"' => '"',
        b'\\' => '\\',
        b'/' => '/',
        b'b' => '\u{8}',
        b'f' => '\u{c}',
        b'n' => '\n',
        b'r' => '\r',
        b't' => '\t',
        _ => {
            let high = unit(rest)?;
            if (0xd800..=0xdbff).contains(&high)
                && let Some(low @ 0xdc00..=0xdfff) = rest[5..].strip_prefix('\\').and_then(unit)
            {
                let code = 0x1_0000 + ((high - 0xd800) << 10) + (low - 0xdc00);
                return char::from_u32(code).map(|character| (character, 11));
            }
            return Some((char::from_u32(high).unwrap_or('\u{fffd}'), 5));
        }
    };
    Some((one, 1))
}

/// The number in `u` and four hexadecimal digits, at the start of `text`.
fn unit(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('u')?.get(..4)?;
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// `text` with [`MASK`] in place of each of `spans`, which are in order.
fn replaced(text: &str, spans: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for span in spans {
        out.push_str(&text[from..span.start]);
        out.push_str(MASK);
        from = span.end;
    }
    out.push_str(&text[from..]);
    out
}

/// Whether what stands before `at` is a written-out line break or tab
/// (`\n`, `\r`, `\t`), as text is when it is JSON, or a string printed for
/// debugging. The letter is then no part of a word, and a key that follows
/// it is a word of its own. Where the backslash was itself escaped and the
/// letter is a letter, a key is masked from one letter in: nothing is lost.
fn after_escape(bytes: &[u8], at: usize) -> bool {
    at >= 2 && bytes[at - 2] == b'\\' && matches!(bytes[at - 1], b'n' | b'r' | b't')
}

impl Format {
    /// How long the key at the start of `rest` is, if `rest` starts with one.
    fn matches(&self, rest: &[u8]) -> Option<usize> {
        let body = rest.strip_prefix(self.prefix.as_bytes())?;
        let class = self.class.bit();
        let run = body.iter().take_while(|byte| is(**byte, class)).count();
        if run < self.min || self.max.is_some_and(|max| run > max) {
            return None;
        }
        if self.digit && !body[..run].iter().any(u8::is_ascii_digit) {
            return None;
        }
        Some(self.prefix.len() + run)
    }
}

/// A JSON web token at the start of `rest`: three runs of base64 with dots
/// between them, the first two beginning as a JSON object does.
fn jwt(rest: &[u8]) -> Option<usize> {
    let part = |from: usize, object: bool| -> Option<usize> {
        let part = rest.get(from..)?;
        if object && !part.starts_with(JWT_BEGIN.as_bytes()) {
            return None;
        }
        let run = part.iter().take_while(|byte| is(**byte, TOKEN)).count();
        (run >= JWT_PART_MIN).then_some(from + run)
    };
    let header = part(0, true)?;
    if rest.get(header) != Some(&b'.') {
        return None;
    }
    let claims = part(header + 1, true)?;
    if rest.get(claims) != Some(&b'.') {
        return None;
    }
    part(claims + 1, false)
}

/// A bearer token after `Bearer ` at the start of `rest`. The answer is
/// where the token ends, counted from the word, which stays.
fn bearer(rest: &[u8]) -> Option<usize> {
    let token = rest.strip_prefix(BEARER_WORD.as_bytes())?;
    let run = token.iter().take_while(|byte| is(**byte, BEARER)).count();
    if run < BEARER_MIN || !token[..run].iter().any(u8::is_ascii_digit) {
        return None;
    }
    Some(BEARER_WORD.len() + run)
}

/// A private key in PEM form at the start of `rest`: from its first line to
/// the line that ends it, or to the end of the text when that line is not
/// there (a key cut short, or a text that is one line of a longer one).
fn pem(rest: &[u8]) -> Option<usize> {
    let after = rest.strip_prefix(PEM_BEGIN.as_bytes())?;
    let window = &after[..after.len().min(PEM_KIND_MAX + PEM_PRIVATE.len())];
    let kind = find(window, PEM_PRIVATE.as_bytes())?;
    if !after[..kind]
        .iter()
        .all(|byte| byte.is_ascii_uppercase() || *byte == b' ')
    {
        return None;
    }
    let line = &after[kind + PEM_PRIVATE.len()..];
    let ends = PEM_LINE_ENDS
        .iter()
        .find(|ends| line.starts_with(ends.as_bytes()))?;
    let body = PEM_BEGIN.len() + kind + PEM_PRIVATE.len() + ends.len();
    let Some(end) = find(&rest[body..], PEM_END.as_bytes()) else {
        return Some(rest.len());
    };
    let last = body + end + PEM_END.len();
    // To the end of the closing line's own dashes.
    let closing = find(&rest[last..], b"-----").map_or(rest.len(), |at| last + at + 5);
    Some(closing)
}

/// The password of a web address: `scheme://user:password@host`. `at` is a
/// colon. This is called for the `:` that begins `://`, finds nothing
/// there, and is called again for the `:` between the user and the
/// password, which is the one it answers for. Only the password is masked.
/// A password that is the mask already is no credential: masking it again
/// would hand back the same text as a change, which a log takes for an
/// entry altered and an export counts.
fn userinfo(bytes: &[u8], at: usize) -> Option<Range<usize>> {
    // Is this the colon between a user and a password? Look back for the
    // `://` that the user part follows.
    let before = &bytes[..at];
    let user = before
        .iter()
        .rev()
        .take_while(|byte| is(**byte, USERINFO) && **byte != b':')
        .count();
    if user == 0 || !before[..at - user].ends_with(SCHEME_END.as_bytes()) {
        return None;
    }
    let after = &bytes[at + 1..];
    let password = after.iter().take_while(|byte| is(**byte, USERINFO)).count();
    if password == 0 || after.get(password) != Some(&b'@') || &after[..password] == MASK.as_bytes()
    {
        return None;
    }
    Some(at + 1..at + 1 + password)
}

/// Where `needle` first is in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Whether a provider's code may be kept, shown or logged: a plain one
/// (`cineris_protocol::error::code::is_plain`: lower-case letters, digits,
/// `_`, `.` and `-`, at most 64), in which the filter finds no credential
/// of a known format. A code is the text of a provider's answer, and an
/// endpoint that echoes a key there (`sk-…` is plain in its shape) must not
/// have it kept (the review of step 16's fixes). The refresh's errors and
/// the statistics both hold codes to this one rule.
#[must_use]
pub fn is_plain_code(code: &str) -> bool {
    if !cineris_protocol::error::code::is_plain(code) {
        return false;
    }
    // The filter finds a key that stands as a word; in a code, `_`, `-` and
    // `.` join words, so a key glued on by them is looked for after each.
    let filter = SecretFilter::new();
    let after_each = code
        .char_indices()
        .filter(|(_, at)| matches!(at, '_' | '-' | '.'))
        .map(|(index, _)| &code[index + 1..]);
    !std::iter::once(code)
        .chain(after_each)
        .any(|part| filter.finds(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cases::{self, ensure};
    use crate::rng::Rng;

    const OWN: &str = "cineris-test-key-7f3a9c";

    fn filter() -> SecretFilter {
        SecretFilter::new().with_value(&Secret::new(OWN))
    }

    /// Each character of `text` as a `\u` escape.
    fn spelled(text: &str) -> String {
        text.chars()
            .map(|c| format!("\\u{:04x}", c as u32))
            .collect()
    }

    /// `text` as a string of JSON, without its quotes.
    fn in_json(text: &str) -> String {
        text.replace('\\', "\\\\").replace('"', "\\\"")
    }

    /// One of the harness's own credentials is masked whole where a known
    /// shape begins before it and ends in it, and two that overlap are.
    #[test]
    fn the_harnesss_own_key_is_masked_past_the_end_of_a_shape() {
        let token = "abcdefghij0123456789KLMN:opqrstuvwxyz98765";
        let password = "p4ss@word-of-the-proxy";
        let filter = filter()
            .with_value(&Secret::new(token))
            .with_value(&Secret::new(password))
            .with_value(&Secret::new("98765-and-on"));
        for (text, masked) in [
            (
                format!("Authorization: Bearer {token}\n"),
                "Authorization: Bearer [redacted]\n",
            ),
            (
                format!("http://user:{password}@proxy:3128/"),
                "http://user:[redacted]@proxy:3128/",
            ),
            (
                format!("ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8{OWN}."),
                "[redacted].",
            ),
            (format!("<{token}-and-on>"), "<[redacted]>"),
        ] {
            assert_eq!(filter.redact(&text), masked, "{text}");
            assert_eq!(filter.redact_escaped(&text), masked, "{text}");
            let escaped = in_json(&text).replace("76", "\\u0037\\u0036");
            assert_eq!(
                filter.redact_escaped(&escaped),
                in_json(masked),
                "{escaped}"
            );
        }
    }

    /// PGP's private keys say that a block begins; its public ones are none.
    #[test]
    fn a_pgp_private_key_is_masked_and_a_public_one_is_not() {
        let filter = filter();
        let block = |kind: &str| {
            format!(
                "a\n-----BEGIN PGP {kind} KEY BLOCK-----\n\nlQOYBGabc\n=x1Yz\n-----END PGP {kind} KEY BLOCK-----\nb"
            )
        };
        assert_eq!(filter.redact(&block("PRIVATE")), "a\n[redacted]\nb");
        assert_eq!(
            filter.redact_escaped(&block("PRIVATE").replace('\n', r"\n")),
            r"a\n[redacted]\nb"
        );
        assert!(!filter.finds(&block("PUBLIC")));
    }

    /// A credential behind escapes is masked where it is written, in every
    /// layer, and the text round it stays to the byte.
    #[test]
    fn a_credential_behind_escapes_is_masked_where_it_is_written() {
        let filter = filter();
        let own = spelled(OWN);
        for (text, masked) in [
            (
                format!("a\\n{own}\\u00e9 z"),
                "a\\n[redacted]\\u00e9 z".to_owned(),
            ),
            // Half of it spelled, and one after another.
            (
                format!("{}{} {own}", &OWN[..4], spelled(&OWN[4..])),
                "[redacted] [redacted]".to_owned(),
            ),
            // Cut in the middle of the JSON it is in.
            (format!("{{\"k\":\"{own}"), "{\"k\":\"[redacted]".to_owned()),
            // Two layers down, beside one in plain sight and one a layer down.
            (
                format!(
                    "{{\"in\":\"{}\",\"{own}\":\"{OWN}\"}}",
                    in_json(&format!("{{\"k\":\"{own}\"}}"))
                ),
                format!(
                    "{{\"in\":\"{}\",\"[redacted]\":\"[redacted]\"}}",
                    in_json("{\"k\":\"[redacted]\"}")
                ),
            ),
        ] {
            assert_eq!(filter.redact_escaped(&text), masked, "{text}");
            assert!(filter.finds_escaped(&text), "{text}");
            assert!(!filter.finds_escaped(&masked), "{masked}");
        }
    }

    /// A key of a known shape that begins in plain sight and goes on in
    /// escapes, in the same layer or one further down, is masked to its end,
    /// and so is a bearer token with an escape in it, as an encoder writes
    /// `/` and `+`. One right after another, in every layer, is masked too.
    #[test]
    fn a_credential_partly_behind_escapes_is_masked_to_its_end() {
        let long = "sk-ant-api03-a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0u1V2w3X4y5Z6a7B8";
        let filter = SecretFilter::new()
            .with_value(&Secret::new(OWN))
            .with_value(&Secret::new(long));
        for at in 1..long.len() {
            let (plain, rest) = long.split_at(at);
            for text in [
                format!("{{\"k\":\"{plain}{}\"}}", spelled(rest)),
                format!("{{\"k\":\"{plain}{}\"}}", in_json(&spelled(rest))),
                format!("{{\"k\":\"{}{rest}\"}}", spelled(plain)),
            ] {
                assert_eq!(
                    filter.redact_escaped(&text),
                    "{\"k\":\"[redacted]\"}",
                    "{text}"
                );
            }
        }
        for escaped in [r"\/", r"\u002B", r"\u003d"] {
            let text = format!("\"Bearer abcdefghij0123456789KLMN{escaped}opqrstuvwxyz98765\"");
            assert_eq!(
                filter.redact_escaped(&text),
                "\"Bearer [redacted]\"",
                "{text}"
            );
        }
        let pair = format!(
            "{}{}",
            spelled(OWN),
            spelled("ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8")
        );
        let text = (0..MAX_LAYERS)
            .map(|layer| (0..layer).fold(pair.clone(), |inner, _| in_json(&inner)))
            .collect::<Vec<_>>()
            .join(" ");
        let masked = filter.redact_escaped(&text).into_owned();
        assert_eq!(masked, ["[redacted][redacted]"; MAX_LAYERS].join(" "));
    }

    /// Any text of keys, escapes and pieces of them: nothing is found again in
    /// what is masked, and what stands round a key is kept.
    #[test]
    fn whatever_is_masked_holds_nothing_and_loses_nothing_else() {
        let filter = filter();
        cases::check("redact-escaped", 2_000, escaped, |(text, marks)| {
            let masked = filter.redact_escaped(text);
            ensure!(!filter.finds_escaped(&masked), "still found in {masked}");
            for mark in marks {
                ensure!(masked.contains(mark), "{mark} is lost: {masked}");
            }
            Ok(())
        });
    }

    /// A text of the key, plain and in escapes, and of pieces of escapes,
    /// some of it in further layers; and the marks put between them.
    fn escaped(rng: &mut crate::rng::SeededRng) -> (String, Vec<String>) {
        let mut text = String::new();
        let mut marks = Vec::new();
        for n in 0..=rng.below(7) {
            let at = 1 + usize::try_from(rng.below(OWN.len() as u64 - 1)).unwrap_or(0);
            let (first, rest) = OWN.split_at(at);
            match rng.below(12) {
                0 => text.push_str(OWN),
                1 => text.push_str(&spelled(OWN)),
                2 => text.extend([first, &spelled(rest)]),
                3 => text.extend([&spelled(first), rest]),
                4 => text.push_str(&"\\".repeat(at % 6)),
                5 => text.push_str(r"\ud83d\ude00\n"),
                6 => text.push_str(r"\ud83d"),
                7 => text.push_str("\u{1f600}é"),
                8 => text.push_str(r"\u00"),
                9 => text.push_str(r"\u005c"),
                10 => text = in_json(&text),
                _ => {
                    let mark = format!("<{n}>");
                    text.push_str(&mark);
                    marks.push(mark);
                }
            }
        }
        (text, marks)
    }

    /// Text with escapes and no credential comes back as it was, a long run
    /// of backslashes and a Windows path among it.
    #[test]
    fn escapes_with_nothing_behind_them_are_left_alone() {
        let filter = filter();
        for text in [
            r"line one\nline two \u00e9 \ud83d\ude00 \ud83d",
            r"D:\work\new\table\\server\u",
            &"\\".repeat(4096),
            &format!(r"{} D:\units\u12", "\\".repeat(4096)),
            "nothing here",
        ] {
            assert!(
                matches!(filter.redact_escaped(text), Cow::Borrowed(_)),
                "{text}"
            );
            assert!(!filter.finds_escaped(text), "{text}");
        }
    }

    /// Past the layers that are undone nothing was seen: with `\u` escapes
    /// still there the text is masked whole.
    #[test]
    fn a_text_in_too_many_layers_of_escapes_is_masked_whole() {
        let filter = filter();
        let within = |layers: usize| (0..layers).fold(spelled(OWN), |inner, _| in_json(&inner));
        let seen = format!("before {}", within(MAX_LAYERS - 1));
        assert_eq!(filter.redact_escaped(&seen), "before [redacted]");
        let unseen = format!("before {}", within(MAX_LAYERS));
        assert_eq!(filter.redact_escaped(&unseen), MASK);
        assert!(filter.finds_escaped(&unseen));
    }

    #[test]
    fn a_layer_of_escapes_is_undone_whole_and_what_is_no_escape_stays() {
        for (text, undone) in [
            (r#"a\"b\\c\/d\n\t\r\b\f"#, Some("a\"b\\c/d\n\t\r\u{8}\u{c}")),
            (r"\u0041\u00e9\ud83d\ude00", Some("A\u{e9}\u{1f600}")),
            (
                r"\ud83d\u0041 \ude00 \ud83d",
                Some("\u{fffd}A \u{fffd} \u{fffd}"),
            ),
            (r"\\u0041", Some(r"\u0041")),
            (r"D:\Work \u12 \uzzzz \", None),
            ("plain", None),
        ] {
            let found = super::undone(text, |_, _| {});
            assert_eq!(found.as_deref(), undone, "{text}");
        }
    }

    #[test]
    fn the_harnesss_own_key_is_masked_wherever_it_stands() {
        let filter = filter();
        for text in [
            OWN.to_owned(),
            format!("KEY={OWN}"),
            format!("x{OWN}y"),
            format!("{{\"key\":\"{OWN}\"}}"),
            format!("first {OWN} and again {OWN}."),
        ] {
            let masked = filter.redact(&text);
            assert!(!masked.contains(OWN), "{masked}");
            assert!(masked.contains(MASK), "{masked}");
            assert!(filter.finds(&text));
        }
        assert_eq!(filter.redact(&format!("a {OWN} b")), "a [redacted] b");
    }

    #[test]
    fn a_short_value_is_not_added() {
        let filter = SecretFilter::new().with_value(&Secret::new("abc"));
        assert_eq!(filter.values(), 0);
        assert!(!filter.knows(&Secret::new("abc")));
        assert!(matches!(filter.redact("abc abc"), Cow::Borrowed(_)));
        // The same key twice is one value.
        let filter = self::filter().with_value(&Secret::new(OWN));
        assert_eq!(filter.values(), 1);
        assert!(filter.knows(&Secret::new(OWN)));
    }

    #[test]
    fn the_longer_of_two_keys_that_begin_alike_is_masked_whole() {
        let filter = SecretFilter::new()
            .with_value(&Secret::new("abcdefgh"))
            .with_value(&Secret::new("abcdefghijkl"));
        assert_eq!(filter.redact("abcdefghijkl"), MASK);
        assert_eq!(filter.redact("abcdefghXY"), "[redacted]XY");
    }

    /// One key of each format, made up: none of them is anybody's.
    fn samples() -> Vec<(&'static str, String)> {
        let alnum = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0";
        vec![
            ("Anthropic", format!("sk-ant-api03-{alnum}")),
            ("Stripe", format!("sk_live_{}", &alnum[..24])),
            ("OpenAI", format!("sk-proj-{alnum}")),
            ("GitHub", format!("ghp_{}", &alnum[..36])),
            ("GitHub", format!("github_pat_{}_{alnum}", &alnum[..22])),
            ("GitLab", format!("glpat-{}", &alnum[..20])),
            ("AWS", "AKIAIOSFODNN7EXAMPLE".to_owned()),
            ("Google", format!("AIza{}", &alnum[..35])),
            ("Slack", "xoxb-123456789012-abcdefABCDEF".to_owned()),
            ("npm", format!("npm_{}", &alnum[..36])),
            ("Hugging Face", format!("hf_{}", &alnum[..34])),
            ("PyPI", format!("pypi-{alnum}{alnum}")),
            (
                "JWT",
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk"
                    .to_owned(),
            ),
        ]
    }

    #[test]
    fn every_known_format_is_masked() {
        let filter = SecretFilter::new();
        for (name, key) in samples() {
            for text in [
                key.clone(),
                format!("TOKEN={key}"),
                format!("token: \"{key}\","),
                format!("export X='{key}'\n"),
            ] {
                let masked = filter.redact(&text);
                assert!(!masked.contains(&key), "{name}: {masked}");
                assert!(filter.finds(&text), "{name}");
            }
            assert_eq!(
                filter.redact(&format!("a {key} b")),
                "a [redacted] b",
                "{name}"
            );
        }
    }

    /// Text inside JSON, or printed for debugging, has its line breaks
    /// written out, and the letter of one is not the start of a word.
    #[test]
    fn a_key_after_a_written_out_line_break_is_masked() {
        let filter = SecretFilter::new();
        for (name, key) in samples() {
            for escape in ["\\n", "\\r", "\\t", "\\r\\n"] {
                let text = format!("{{\"thinking\":\"Found in .env:{escape}{key}\"}}");
                assert!(filter.finds(&text), "{name} after {escape}: {text}");
                let masked = filter.redact(&text);
                assert!(!masked.contains(&key), "{name} after {escape}: {masked}");
            }
            // As a string is printed for debugging, which is how the log
            // writes a field given with `?`.
            let debugged = format!("{:?}", format!("first line\n{key}"));
            assert!(!filter.redact(&debugged).contains(&key), "{name}");
        }
        let bearer = "Authorization:\\tBearer abcdefghijklmnopqrstuvwxyz012345";
        assert!(!filter.redact(bearer).contains("abcdefghijklmnop"));
        // A word that merely ends in one of those letters is a word.
        assert_eq!(filter.redact("C:\\dir\\task-notes"), "C:\\dir\\task-notes");
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        let filter = filter();
        for text in [
            "",
            "fn main() { println!(\"hello\"); }",
            // A prefix inside a word is not a key.
            "the task-runner-configuration-0123456789 is fine",
            "disk-usage-report-2026-11-13-final-version",
            // A stylesheet's class names begin `sk-` and hold no digit.
            ".sk-folding-cube-container-wrapper-element { }",
            // Too short to be a key.
            "sk-12345 ghp_short AKIA123 hf_abc npm_x",
            // A fixed-length key that goes on is something else.
            "AKIAIOSFODNN7EXAMPLEANDMORE",
            // A public key and a certificate are not secrets.
            "-----BEGIN PUBLIC KEY-----\nMIIB\n-----END PUBLIC KEY-----",
            "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----",
            "https://example.com/path:with@colon",
            "https://user@example.com/",
            "see http://localhost:8080/ and ssh://git@host:22/repo",
            "Bearer of bad news, the long-winded-explanation follows",
            "eyJ is how base64 of a JSON object begins",
            "a line of dashes ----- and more -----",
        ] {
            assert!(
                matches!(filter.redact(text), Cow::Borrowed(_)),
                "masked: {text}"
            );
            assert!(!filter.finds(text), "{text}");
        }
    }

    #[test]
    fn a_private_key_is_masked_from_its_first_line_to_its_last() {
        let filter = SecretFilter::new();
        for kind in ["", "RSA ", "EC ", "OPENSSH ", "ENCRYPTED "] {
            let key = format!(
                "-----BEGIN {kind}PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nBKcwggSjAgEAAoIBAQC7\n-----END {kind}PRIVATE KEY-----"
            );
            assert_eq!(
                filter.redact(&format!("before\n{key}\nafter")),
                "before\n[redacted]\nafter",
                "{kind}"
            );
        }
        // Cut short, or one line of a longer text: to the end.
        assert_eq!(
            filter.redact("x -----BEGIN PRIVATE KEY-----\nMIIEvQ"),
            "x [redacted]"
        );
        assert_eq!(filter.redact("-----BEGIN RSA PRIVATE KEY-----"), MASK);
    }

    #[test]
    fn a_bearer_token_and_a_password_in_an_address_are_masked() {
        let filter = SecretFilter::new();
        assert_eq!(
            filter.redact("Authorization: Bearer abcDEF123456ghiJKL7890.-_~+/="),
            "Authorization: Bearer [redacted]"
        );
        assert_eq!(
            filter.redact("proxy = http://alice:hunter2@proxy.example:3128/"),
            "proxy = http://alice:[redacted]@proxy.example:3128/"
        );
        assert_eq!(
            filter.redact("git clone https://x-access-token:s3cr3t@github.com/a/b.git"),
            "git clone https://x-access-token:[redacted]@github.com/a/b.git"
        );
    }

    /// An address whose password is the mask already is left as it is,
    /// borrowed: masking it again would be a change of nothing, which the
    /// log would take for an altered entry and an export would count (the
    /// full review of step 25's second pull request).
    #[test]
    fn an_address_whose_password_is_masked_already_is_left_alone() {
        let filter = SecretFilter::new();
        for text in [
            "proxy = http://alice:[redacted]@proxy.example:3128/",
            "git clone https://x-access-token:[redacted]@github.com/a/b.git",
        ] {
            assert!(matches!(filter.redact(text), Cow::Borrowed(_)), "{text}");
            assert!(!filter.finds(text), "{text}");
        }
        // A password that only begins as the mask does is one.
        assert_eq!(
            filter.redact("http://alice:[redacted]x@proxy.example/"),
            "http://alice:[redacted]@proxy.example/"
        );
    }

    #[test]
    fn text_that_is_not_ascii_survives_around_a_key() {
        let filter = filter();
        let text = format!("ключ «{OWN}» найден — 鍵 {OWN}🔑");
        assert_eq!(
            filter.redact(&text),
            "ключ «[redacted]» найден — 鍵 [redacted]🔑"
        );
        // A credential that is not ASCII itself is masked whole too.
        let filter = SecretFilter::new().with_value(&Secret::new("пароль-пароль"));
        assert_eq!(filter.redact("это пароль-пароль!"), "это [redacted]!");
    }

    /// Text made of the pieces that begin and end keys, so that a generated
    /// input often nearly holds one.
    fn noisy(rng: &mut crate::rng::SeededRng) -> String {
        const PIECES: &[&str] = &[
            "sk-",
            "sk-ant-",
            "ghp_",
            "AKIA",
            "eyJ",
            ".",
            "-----BEGIN ",
            "PRIVATE KEY-----",
            "-----END ",
            "Bearer ",
            "://",
            ":",
            "@",
            " ",
            "\n",
            "a1B2c3D4e5",
            "0123456789",
            "ABCDEFGHIJKLMNOP",
            "é",
            "鍵",
            "x",
            "-",
            "_",
            OWN,
        ];
        let mut text = String::new();
        for _ in 0..rng.below(24) {
            let piece = usize::try_from(rng.below(PIECES.len() as u64)).unwrap_or(0);
            text.push_str(PIECES[piece]);
        }
        text
    }

    #[test]
    fn redaction_never_leaves_the_harnesss_key_and_keeps_the_rest() {
        let filter = filter();
        cases::check("redaction", 2000, noisy, |text| {
            let masked = filter.redact(text);
            ensure!(!masked.contains(OWN), "the key is still there: {masked}");
            ensure!(
                filter.finds(text) == matches!(masked, Cow::Owned(_)),
                "`finds` and `redact` disagree"
            );
            // What was not a key is still there, in order.
            let mut rest = text.as_str();
            for kept in masked.split(MASK) {
                let Some(at) = rest.find(kept) else {
                    return Err(format!("`{kept}` is not from the text, in order").into());
                };
                rest = &rest[at + kept.len()..];
            }
            Ok(())
        });
    }

    /// How long the filter takes on a large artifact. Run by hand:
    /// `cargo test -p cineris-base --release -- --ignored perf_redaction`.
    #[test]
    #[ignore = "a measurement, run by hand"]
    fn perf_redaction_of_a_large_artifact() {
        let filter = SecretFilter::new()
            .with_value(&Secret::new(OWN))
            .with_value(&Secret::new("another-provider-key-0123456789abcdef"));
        // A build log: lines of ordinary output.
        let line = "   Compiling cineris-tools v0.0.0 (crates/cineris-tools) warning: unused variable `x` --> src/lib.rs:12:9\n";
        measure("ordinary lines", &filter, line);
        // A log of JSON: escapes in every line, one of them of another layer.
        measure(
            "lines with escapes",
            &filter,
            "{\"level\":\"info\",\"msg\":\"line one\\nline \\\"two\\\" and D:\\\\work\\\\new\\\\table.rs\",\"n\":12}\n",
        );
    }

    /// 64 MiB of `line`, with a key in one line of every thousand.
    fn measure(what: &str, filter: &SecretFilter, line: &str) {
        let with_key = format!("export ANTHROPIC_API_KEY={OWN} # oops\n");
        let lines = (64 << 20) / line.len();
        let started = std::time::Instant::now();
        let mut bytes = 0usize;
        let mut masked = 0usize;
        for n in 0..lines {
            let text = if n % 1000 == 0 {
                with_key.as_str()
            } else {
                line
            };
            bytes += text.len();
            if let Cow::Owned(_) = filter.redact_escaped(text) {
                masked += 1;
            }
        }
        let elapsed = started.elapsed();
        let mib = bytes as f64 / f64::from(1 << 20);
        // The line `cineris_testkit::numbers::report` prints, for `perf-ab`:
        // the test kit is built on this crate, so it cannot be used here.
        println!(
            "perf: redact.a_64_mib_log {:.3} MiB/s",
            mib / elapsed.as_secs_f64()
        );
        eprintln!(
            "{what}: redacted {mib:.0} MiB in {lines} lines ({masked} masked) in {elapsed:?}: {:.0} MiB/s, {:.0} ns a line",
            mib / elapsed.as_secs_f64(),
            elapsed.as_nanos() as f64 / lines as f64,
        );
    }
}

#[cfg(test)]
mod plain_code_tests {
    use super::is_plain_code;

    #[test]
    fn a_code_in_the_shape_of_a_key_is_not_plain() {
        assert!(is_plain_code("rate_limit_exceeded"));
        assert!(is_plain_code("invalid_api_key"));
        assert!(!is_plain_code("sk-0123456789abcdef0123456789abcdef"));
        assert!(!is_plain_code(
            "invalid_key_sk-0123456789abcdef0123456789abcdef"
        ));
        assert!(!is_plain_code("Refused: key sk-live"));
    }
}
