use std::{fmt, fmt::Write, sync::LazyLock};

use icu_normalizer::ComposingNormalizer;
use regex::{Captures, Regex};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};

macro_rules! pattern {
    ($name:ident, $expression:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($expression).unwrap());
    };
}

pattern!(
    UUID,
    r"\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z"
);
pattern!(KEY, r"\A(?:(?:monitor|disk):[A-Za-z0-9_-]{1,64}|backup)\z");
pattern!(
    DIRECTIVE,
    r"@(?:(?:file|folder|git|url):|(?:diff|staged)(?-u:\b))"
);
pattern!(
    MESSAGE_CONTROL,
    r"[\p{Cc}\p{Cf}\u{2028}\u{2029}&&[^\t\n\u{200c}\u{200d}]]"
);
pattern!(TEXT_CONTROL, r"[\p{C}\u{2028}\u{2029}]");
pattern!(WORD, r"[\p{L}\p{N}_]");
pattern!(PARAGRAPHS, r" *\n(?: *\n)* *");
pattern!(
    CLOCK,
    r"(?P<prefix>(?i:kl\.|klockan|runt|at|around) +)(?P<h>[01]?[0-9]|2[0-3]):(?P<m>[0-5][0-9])(?::(?P<s>[0-5][0-9]))?"
);
pattern!(
    UNSAFE,
    concat!(
        r"(?i)[<>/\\@=\[\]\x60{}*_#|~&]",
        r"|(?:\A|[^\p{L}\p{N}_])(?:",
        r"[\p{L}\p{N}_-]+(?:\.[\p{L}\p{N}_-]+)*\.[a-z][a-z0-9-]*",
        r"|[\p{L}\p{N}_.-]+:\d+|(?:\d{1,3}\.){3}\d{1,3}",
        r"|localhost|bearer|basic auth|credentials?|tokens?|passwords?|api[- ]?keys?|secrets?",
        r"|traceback|stack trace|mailto|[a-z0-9-]{36,}",
        r")(?:[^\p{L}\p{N}_]|\z)",
        r"|(?:\A|[^\p{L}\p{N}_])(?:sk-|xox[baprs]-|ghp_|github_pat_|AKIA)[a-z0-9-]",
        r"|(?:\A|[^\p{L}\p{N}_])[0-9a-f]{1,4}::|[\p{L}\p{N}_]::",
    )
);
pattern!(
    DISK_SUMMARY,
    r"\A([0-9]{1,3}(?:\.[0-9])?)% free · warns below ([0-9]{1,3}(?:\.[0-9])?)%\z"
);
pattern!(
    BACKUP_FAILED,
    r"\A([0-9]{1,16}) backup jobs? failed in the last 24h\z"
);
pattern!(
    BACKUP_SUCCESS,
    r"\A([0-9]{1,16}) successful backup jobs? in the last 24h · no failures reported\z"
);

const MESSAGE_FIELDS: &[&str] = &["version", "id", "generation", "key", "message", "queuedAt"];
const LEGACY_FIELDS: &[&str] = &[
    "version",
    "id",
    "generation",
    "key",
    "label",
    "source",
    "state",
    "summary",
    "at",
    "queuedAt",
];
const PROMPT: &str = "Interpret one Lumo status observation. Use only the typed facts below. In at most two short \
    plain-text sentences, explain what the observation indicates and what is not known. Do not \
    guess a cause, claim to have investigated, suggest or perform actions, or output links, \
    identifiers, credentials, endpoints, logs, commands, HTML or Markdown.\nObservation: ";

struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = Unique;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("JSON with unique object keys")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Unique, A::Error> {
                let mut fields = Map::new();
                while let Some((key, Unique(value))) = access.next_entry::<String, Unique>()? {
                    if fields.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate JSON key"));
                    }
                }
                Ok(Unique(Value::Object(fields)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Unique, A::Error> {
                let mut values = Vec::new();
                while let Some(Unique(value)) = access.next_element()? {
                    values.push(value);
                }
                Ok(Unique(Value::Array(values)))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Unique, E> {
                Ok(Unique(Value::from(value)))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
        }

        deserializer.deserialize_any(JsonVisitor)
    }
}

pub(super) fn parse_json(bytes: &[u8]) -> Option<Value> {
    // Checking all bytes also rejects invalid UTF-8 in ignored event fields.
    let text = std::str::from_utf8(bytes).ok()?;
    serde_json::from_str::<Unique>(text)
        .ok()
        .map(|value| value.0)
}

pub(super) fn canonical_json(value: &Value) -> String {
    // Match Python's ensure_ascii=True, separators=(',', ':'), sort_keys=True.
    // These bytes are part of the durable journal, including escaped surrogate pairs.
    fn serialize(value: &Value, out: &mut String) {
        match value {
            Value::Object(fields) => {
                let mut sorted: Vec<_> = fields.iter().collect();
                sorted.sort_unstable_by_key(|(key, _)| *key);
                out.push('{');
                for (index, (key, value)) in sorted.into_iter().enumerate() {
                    if index != 0 {
                        out.push(',');
                    }
                    serialize(&Value::from(key.as_str()), out);
                    out.push(':');
                    serialize(value, out);
                }
                out.push('}');
            }
            Value::Array(values) => {
                out.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index != 0 {
                        out.push(',');
                    }
                    serialize(value, out);
                }
                out.push(']');
            }
            _ => {
                for unit in value.to_string().encode_utf16() {
                    if unit < 0x7f {
                        out.push(char::from(unit as u8));
                    } else {
                        write!(out, "\\u{unit:04x}").unwrap();
                    }
                }
            }
        }
    }

    let mut out = String::new();
    serialize(value, &mut out);
    out
}

fn fields(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.len() == expected.len() && expected.iter().all(|key| fields.contains_key(*key))
    })
}

fn epoch(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|n| (1..8_640_000_000_000_000).contains(n))
}

pub(super) fn generation(heartbeat: &Value, now: u64) -> Option<&str> {
    let at = epoch(&heartbeat["at"])?;
    if !fields(heartbeat, &["version", "at", "generation"])
        || at > now.saturating_add(30_000)
        || now.saturating_sub(at) >= 150_000
    {
        return None;
    }
    heartbeat["generation"]
        .as_str()
        .filter(|id| UUID.is_match(id))
}

fn python_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn valid_message(message: &str) -> bool {
    message.len() <= 600
        && message
            .chars()
            .any(|c| !python_space(c) && !matches!(c, '\u{200c}' | '\u{200d}'))
        && !message.trim_start_matches(python_space).starts_with('/')
        && !DIRECTIVE.is_match(message)
        && !MESSAGE_CONTROL.is_match(message)
}

fn valid_text(value: &str, limit: usize) -> bool {
    value.chars().count() <= limit && !TEXT_CONTROL.is_match(value)
}

#[derive(Clone, Copy)]
pub(super) enum Protocol {
    Message,
    // The operator CLI always uses v2. Retain the Python consumer's explicit
    // v1 rollback mode for a reviewed bridge caller and its contract tests.
    #[allow(dead_code)]
    Legacy,
}

pub(super) struct Request<'a> {
    pub value: &'a Value,
    pub id: &'a str,
    pub generation: &'a str,
    pub queued_at: u64,
    key: &'a str,
    message: Option<&'a str>,
}

impl Protocol {
    pub(super) fn version(self) -> u64 {
        match self {
            Self::Message => 2,
            Self::Legacy => 1,
        }
    }

    pub(super) fn request(self, value: &Value) -> Option<Request<'_>> {
        let expected = match self {
            Self::Message => MESSAGE_FIELDS,
            Self::Legacy => LEGACY_FIELDS,
        };
        let id = value["id"].as_str()?;
        let generation = value["generation"].as_str()?;
        let key = value["key"].as_str()?;
        let queued_at = epoch(&value["queuedAt"])?;
        if !fields(value, expected)
            || !UUID.is_match(id)
            || !UUID.is_match(generation)
            || !KEY.is_match(key)
        {
            return None;
        }

        let message = match self {
            Self::Message => Some(
                value["message"]
                    .as_str()
                    .filter(|text| valid_message(text))?,
            ),
            Self::Legacy => {
                let source = if key.starts_with("monitor:") {
                    "Uptime Kuma"
                } else if key.starts_with("disk:") {
                    "Storage collector"
                } else {
                    "Proxmox Backup Server"
                };
                let label = value["label"].as_str()?;
                if value["source"] != source
                    || !matches!(
                        value["state"].as_str()?,
                        "down" | "warning" | "stale" | "unknown" | "ok"
                    )
                    || !valid_text(label, 64)
                    || label.trim_matches(python_space).is_empty()
                    || !valid_text(value["summary"].as_str()?, 180)
                    || (!value["at"].is_null() && epoch(&value["at"]).is_none())
                {
                    return None;
                }
                None
            }
        };
        Some(Request {
            value,
            id,
            generation,
            queued_at,
            key,
            message,
        })
    }
}

impl Request<'_> {
    pub(super) fn prompt(&self) -> std::borrow::Cow<'_, str> {
        if let Some(message) = self.message {
            return message.into();
        }
        let mut observation = format!(
            r#"{{"source": {}, "state": {}, "at": {}"#,
            self.value["source"], self.value["state"], self.value["at"],
        );
        let summary = self.value["summary"].as_str().unwrap_or_default();
        if self.key.starts_with("disk:") {
            if let Some(m) = DISK_SUMMARY.captures(summary) {
                let free: f64 = m[1].parse().unwrap();
                let warning: f64 = m[2].parse().unwrap();
                if free.max(warning) <= 100.0 {
                    write!(
                        observation,
                        r#", "freePercent": {}, "warningPercent": {}"#,
                        json!(free),
                        json!(warning)
                    )
                    .unwrap();
                }
            }
        } else if self.key == "backup" {
            if let Some(m) = BACKUP_FAILED.captures(summary) {
                let failed: u64 = m[1].parse().unwrap();
                write!(observation, r#", "failedBackupJobsLast24h": {failed}"#).unwrap();
            } else if let Some(m) = BACKUP_SUCCESS.captures(summary) {
                let successful: u64 = m[1].parse().unwrap();
                write!(
                    observation,
                    r#", "successfulBackupJobsLast24h": {successful}, "failedBackupJobsLast24h": 0"#
                )
                .unwrap();
            }
        }
        format!("{PROMPT}{observation}}}").into()
    }
}

fn word(c: char) -> bool {
    WORD.is_match(c.encode_utf8(&mut [0; 4]))
}

fn clock_prose(text: &str, captures: &Captures<'_>) -> Option<String> {
    let matched = captures.get(0)?;
    let left = text[..matched.start()].chars().next_back();
    let mut right = text[matched.end()..].chars();
    let next = right.next();
    if left.is_some_and(|c| word(c) || ".:+-".contains(c))
        || next.is_some_and(|c| word(c) || ":+-".contains(c))
        || (next == Some('.') && right.next().is_some_and(|c| word(c) || c == '.'))
    {
        return None;
    }
    let mut prose = format!(
        "{}{} h {} min",
        &captures["prefix"], &captures["h"], &captures["m"]
    );
    if let Some(seconds) = captures.name("s") {
        write!(prose, " {} s", seconds.as_str()).unwrap();
    }
    Some(prose)
}

pub(super) fn answer(value: &str) -> Option<String> {
    if value.chars().count() > 500 {
        return None;
    }
    let paragraphs = PARAGRAPHS.replace_all(value, " ");
    let single_line = CLOCK.replace_all(&paragraphs, |captures: &Captures<'_>| {
        clock_prose(&paragraphs, captures).unwrap_or_else(|| captures[0].to_owned())
    });
    if !valid_text(&single_line, 500) {
        return None;
    }
    let text = single_line.trim_matches(python_space);
    // Python re.IGNORECASE also folds the two Turkish variants of ASCII i.
    let normalized = ComposingNormalizer::new_nfkc().normalize(text);
    let normalized = normalized.replace(['\u{130}', '\u{131}'], "i");
    (!text.is_empty() && !UNSAFE.is_match(&normalized)).then(|| text.to_owned())
}

pub(super) fn receipt(id: &str, answer: Option<String>) -> Value {
    match answer {
        Some(answer) => json!({"version": 1, "id": id, "state": "completed", "answer": answer}),
        None => json!({"version": 1, "id": id, "state": "failed"}),
    }
}

pub(super) fn valid_receipt(value: &Value) -> bool {
    let fields_valid = match value.get("answer") {
        Some(text) => {
            fields(value, &["version", "id", "state", "answer"])
                && text
                    .as_str()
                    .is_some_and(|text| answer(text).as_deref() == Some(text))
        }
        None => fields(value, &["version", "id", "state"]),
    };
    fields_valid
        && value["version"].as_u64() == Some(1)
        && value["id"].as_str().is_some_and(|id| UUID.is_match(id))
        && matches!(value["state"].as_str(), Some("completed" | "failed"))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

pub(super) fn terminal_answer(raw: &[u8]) -> Option<String> {
    let mut started = false;
    let mut result = None;
    for line in raw
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let event = parse_json(line)?;
        if !event.is_object() || result.is_some() {
            return None;
        }
        match (started, event["type"].as_str()) {
            (false, Some("system")) if event["subtype"] == "init" => started = true,
            (true, Some("text")) if event["text"].is_string() => {}
            (true, Some("result"))
                if event["exit_code"].as_u64() == Some(0)
                    && event.get("error").is_none()
                    && !truthy(&event["replay_gap"]) =>
            {
                result = Some(event["text"].as_str()?.to_owned());
            }
            _ => return None,
        }
    }
    result
}
