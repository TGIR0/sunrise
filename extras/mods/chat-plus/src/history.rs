//! Tracked chat message history for timestamps, grouped repeats, copy-on-click, and search.
use mod_api::{ChatLineSource, ChatMessageId, Text};
use std::collections::VecDeque;

/// Grey colour (`ChatFormatting.GRAY`) for timestamps and repeat counters.
const GRAY: &str = "gray";

/// A tracked message's original unformatted state before Chat+ decoration.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRecord {
    pub id: ChatMessageId,
    pub raw: Text,
    /// Clean plain text without legacy `§` codes, timestamp, or repeat suffix (for copy & search).
    pub clean_plain: String,
    pub time: (u8, u8),
    pub repeats: u32,
    pub source: ChatLineSource,
    pub signed: bool,
    pub has_tag: bool,
}

/// Pending record created in `client_chat_received` / `client_local_chat_line_pre`
/// and bound to its engine-assigned [`ChatMessageId`] in `chat_message_visible`.
#[derive(Clone, Debug)]
struct PendingInsert {
    raw: Text,
    clean_plain: String,
    time: (u8, u8),
    source: ChatLineSource,
    signed: bool,
    has_tag: bool,
}

/// Outcome of inspecting an incoming message against the latest tracked record.
#[derive(Clone, Debug, PartialEq)]
pub enum IncomingAction {
    /// Merge into an existing stored message via `chat_replace_message(..., refresh_fade: true)`
    /// and cancel inserting the duplicate.
    MergeInto { id: ChatMessageId, formatted: Text },
    /// Insert as a new message, optionally decorated with a timestamp.
    InsertNew { formatted: Option<Text> },
}

#[derive(Default)]
pub struct ChatHistory {
    records: VecDeque<MessageRecord>,
    pending: Option<PendingInsert>,
    last_id: Option<ChatMessageId>,
}

/// Strip Minecraft legacy `§<code>` formatting sequences from a plain string.
pub fn strip_legacy(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            let _ = chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Current local `(hour, minute)`.
pub fn local_time() -> (u8, u8) {
    use chrono::Timelike;
    let now = chrono::Local::now();
    (now.hour() as u8, now.minute() as u8)
}

/// Format a message with optional grey `[HH:MM] ` timestamp prefix and ` (xN)` repeat suffix.
pub fn format_message(raw: &Text, time: (u8, u8), repeats: u32, timestamps: bool) -> Text {
    if !timestamps && repeats <= 1 {
        return raw.clone();
    }
    let mut out = Text::literal("");
    if timestamps {
        let (h, m) = time;
        let clock = Text::literal(format!("{h:02}:{m:02}"));
        let mut prefix = Text::translate("sunrise_chat_plus.timestamp", vec![clock]);
        prefix.style.color = Some(GRAY.to_owned());
        out = out.append(prefix);
    }
    out = out.append(raw.clone());
    if repeats > 1 {
        let count = Text::literal(repeats.to_string());
        let mut suffix = Text::translate("sunrise_chat_plus.repeats", vec![count]);
        suffix.style.color = Some(GRAY.to_owned());
        out = out.append(suffix);
    }
    out
}

impl ChatHistory {
    /// Process an incoming message (from `client_chat_received` or `client_local_chat_line_pre`).
    ///
    /// If `compact` is enabled and the incoming unsigned message matches the
    /// latest tracked unsigned message (same `raw`, `source`, and `has_tag`),
    /// returns [`IncomingAction::MergeInto`] with the updated formatted text.
    /// Otherwise stages a pending insert and returns [`IncomingAction::InsertNew`].
    #[allow(clippy::too_many_arguments)]
    pub fn on_incoming(
        &mut self,
        raw: &Text,
        resolved_plain: &str,
        source: ChatLineSource,
        signed: bool,
        has_tag: bool,
        time: (u8, u8),
        timestamps: bool,
        compact: bool,
    ) -> IncomingAction {
        if compact
            && !signed
            && let Some(last_id) = self.last_id
            && let Some(last) = self.records.front_mut()
            && last.id == last_id
            && !last.signed
            && last.source == source
            && last.has_tag == has_tag
            && last.raw == *raw
        {
            last.repeats = last.repeats.saturating_add(1);
            last.time = time;
            let formatted = format_message(&last.raw, last.time, last.repeats, timestamps);
            return IncomingAction::MergeInto {
                id: last_id,
                formatted,
            };
        }
        let clean_plain = strip_legacy(resolved_plain);
        self.pending = Some(PendingInsert {
            raw: raw.clone(),
            clean_plain,
            time,
            source,
            signed,
            has_tag,
        });
        let formatted = timestamps.then(|| format_message(raw, time, 1, true));
        IncomingAction::InsertNew { formatted }
    }

    /// Roll back a `MergeInto` when `chat_replace_message` reported `Ok(false)`
    /// (for example after chat was cleared via F3+D or a reconnect), and stage
    /// the message as a fresh insert instead.
    #[allow(clippy::too_many_arguments)]
    pub fn fallback_after_missing_target(
        &mut self,
        raw: &Text,
        resolved_plain: &str,
        source: ChatLineSource,
        signed: bool,
        has_tag: bool,
        time: (u8, u8),
        timestamps: bool,
    ) -> Option<Text> {
        self.last_id = None;
        self.records.clear();
        let clean_plain = strip_legacy(resolved_plain);
        self.pending = Some(PendingInsert {
            raw: raw.clone(),
            clean_plain,
            time,
            source,
            signed,
            has_tag,
        });
        timestamps.then(|| format_message(raw, time, 1, true))
    }

    /// Bind a newly stored message's [`ChatMessageId`] (called from `chat_message_visible`).
    pub fn observe_stored(&mut self, id: ChatMessageId, max_records: usize) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.records.front().is_some_and(|r| r.id == id) {
            return;
        }
        self.records.push_front(MessageRecord {
            id,
            raw: pending.raw,
            clean_plain: pending.clean_plain,
            time: pending.time,
            repeats: 1,
            source: pending.source,
            signed: pending.signed,
            has_tag: pending.has_tag,
        });
        self.records.truncate(max_records.max(1));
        self.last_id = Some(id);
    }

    /// Clean plain text of `id` (without timestamp, repeat count, or legacy `§` codes).
    pub fn clean_plain(&self, id: ChatMessageId) -> Option<&str> {
        self.records
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.clean_plain.as_str())
    }

    /// Whether `id` (or fallback `displayed_plain`) matches a lowercased search `query`.
    pub fn matches_query(
        &self,
        id: ChatMessageId,
        displayed_plain: &str,
        query_lower: &str,
    ) -> bool {
        if let Some(clean) = self.clean_plain(id) {
            clean.to_lowercase().contains(query_lower)
        } else {
            strip_legacy(displayed_plain)
                .to_lowercase()
                .contains(query_lower)
        }
    }

    /// Collect `(id, reformatted_text)` for all tracked messages when the
    /// timestamps toggle changes.
    pub fn reformat_all(&self, timestamps: bool) -> Vec<(ChatMessageId, Text)> {
        self.records
            .iter()
            .map(|r| (r.id, format_message(&r.raw, r.time, r.repeats, timestamps)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_legacy_removes_section_codes_only() {
        assert_eq!(strip_legacy("He§cllo"), "Hello");
        assert_eq!(strip_legacy("§aplain"), "plain");
        assert_eq!(strip_legacy("trailing§"), "trailing");
        assert_eq!(strip_legacy("no codes"), "no codes");
    }

    #[test]
    fn compact_groups_unsigned_repeats_and_preserves_clean_copy_text() {
        let mut h = ChatHistory::default();
        let id1 = ChatMessageId::from_raw(1);
        let msg = Text::literal("He§cllo");

        let a1 = h.on_incoming(
            &msg,
            "He§cllo",
            ChatLineSource::Server,
            false,
            true,
            (9, 5),
            true,
            true,
        );
        assert!(matches!(
            a1,
            IncomingAction::InsertNew { formatted: Some(_) }
        ));
        h.observe_stored(id1, 100);
        assert_eq!(h.clean_plain(id1), Some("Hello"));

        let a2 = h.on_incoming(
            &msg,
            "He§cllo",
            ChatLineSource::Server,
            false,
            true,
            (9, 6),
            true,
            true,
        );
        match a2 {
            IncomingAction::MergeInto { id, formatted } => {
                assert_eq!(id, id1);
                assert_eq!(formatted.children.len(), 3);
            }
            other => panic!("expected MergeInto, got {other:?}"),
        }
        // Clean plain text stays un-decorated for copy-on-click and search.
        assert_eq!(h.clean_plain(id1), Some("Hello"));
        assert!(h.matches_query(id1, "", "hello"));
        assert!(!h.matches_query(id1, "", "c"));
    }

    #[test]
    fn compact_never_merges_signed_messages() {
        let mut h = ChatHistory::default();
        let id1 = ChatMessageId::from_raw(1);
        let msg = Text::literal("hi");

        let _ = h.on_incoming(
            &msg,
            "hi",
            ChatLineSource::Player,
            true,
            false,
            (10, 0),
            false,
            true,
        );
        h.observe_stored(id1, 100);

        let a2 = h.on_incoming(
            &msg,
            "hi",
            ChatLineSource::Player,
            true,
            false,
            (10, 0),
            false,
            true,
        );
        assert!(matches!(a2, IncomingAction::InsertNew { .. }));
    }

    #[test]
    fn fallback_after_missing_target_recovers_after_chat_clear() {
        let mut h = ChatHistory::default();
        let id1 = ChatMessageId::from_raw(1);
        let id2 = ChatMessageId::from_raw(2);
        let msg = Text::literal("gg");

        let _ = h.on_incoming(
            &msg,
            "gg",
            ChatLineSource::Server,
            false,
            true,
            (9, 5),
            false,
            true,
        );
        h.observe_stored(id1, 100);
        assert!(matches!(
            h.on_incoming(
                &msg,
                "gg",
                ChatLineSource::Server,
                false,
                true,
                (9, 6),
                false,
                true
            ),
            IncomingAction::MergeInto { id, .. } if id == id1
        ));
        // Simulate chat_replace_message returning Ok(false).
        let _ = h.fallback_after_missing_target(
            &msg,
            "gg",
            ChatLineSource::Server,
            false,
            true,
            (9, 6),
            false,
        );
        h.observe_stored(id2, 100);
        assert_eq!(h.clean_plain(id1), None);
        assert_eq!(h.clean_plain(id2), Some("gg"));
    }
}
