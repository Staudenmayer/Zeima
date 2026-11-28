//! The values add-ons' entry fields put on a time entry (`TimeEntry::addon_fields`): a map from
//! `<addon id>/<field key>` to a value, its label and an optional reference only the add-on sets.
//!
//! Entry input from this device is checked ([`check`]); what arrives by sync or is read from the database is
//! trimmed to the limits instead ([`sanitize`]), so one bad row never makes entries unreadable.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::addon::{display_safe, is_addon_id};
use crate::{Error, Result};

/// Most fields on one entry.
pub const MAX_FIELDS: usize = 8;
pub const MAX_VALUE_CHARS: usize = 64;
pub const MAX_LABEL_CHARS: usize = 200;
pub const MAX_REF_CHARS: usize = 200;
/// Longest field key of a manifest's `entry_fields`.
pub const MAX_KEY_CHARS: usize = 64;
/// Longest stored (and synced) text of all fields, in UTF-16 units as the server counts.
pub const MAX_TEXT_UNITS: usize = 10_000;

/// One field's value on an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EntryFieldValue {
    /// What identifies it, e.g. an issue key.
    pub value: String,
    /// What people read, e.g. the issue's summary.
    #[serde(default)]
    pub label: String,
    /// The add-on's own reference; the web view cannot set it.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
}

/// Fields by `<addon id>/<field key>`.
pub type EntryFields = BTreeMap<String, EntryFieldValue>;

/// A manifest's entry field key: letters, digits and `_`.
pub fn is_field_key(key: &str) -> bool {
    (1..=MAX_KEY_CHARS).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `<addon id>/<field key>`.
pub fn is_entry_key(key: &str) -> bool {
    key.split_once('/')
        .is_some_and(|(addon, field)| is_addon_id(addon) && is_field_key(field))
}

fn clean(text: &str) -> String {
    display_safe(text).trim().to_string()
}

fn units(fields: &EntryFields) -> usize {
    serde_json::to_string(fields).map_or(usize::MAX, |t| t.encode_utf16().count())
}

/// Input from this device: unsafe characters are removed; anything over a limit is an error. A field without a
/// value is left out.
pub fn check(fields: EntryFields) -> Result<EntryFields> {
    let fail = |message: String| Error::validation("addonFields", message);
    let mut out = EntryFields::new();
    for (key, field) in fields {
        if !is_entry_key(&key) {
            return Err(fail(format!("'{key}' is not an add-on field")));
        }
        let value = clean(&field.value);
        if value.is_empty() {
            continue;
        }
        let label = clean(&field.label);
        let reference = field.reference.map(|r| clean(&r)).filter(|r| !r.is_empty());
        if value.chars().count() > MAX_VALUE_CHARS
            || label.chars().count() > MAX_LABEL_CHARS
            || reference
                .as_ref()
                .is_some_and(|r| r.chars().count() > MAX_REF_CHARS)
        {
            return Err(fail(format!("'{key}' is too long")));
        }
        out.insert(
            key,
            EntryFieldValue {
                value,
                label,
                reference,
            },
        );
    }
    if out.len() > MAX_FIELDS {
        return Err(fail(format!("at most {MAX_FIELDS} fields")));
    }
    if units(&out) > MAX_TEXT_UNITS {
        return Err(fail("too long".into()));
    }
    Ok(out)
}

/// Data from elsewhere, brought within the limits: bad keys and over-long values or references are dropped (a cut
/// identifier would name something else), labels are cut, extra fields are left out.
pub fn sanitize(fields: EntryFields) -> EntryFields {
    let mut out = EntryFields::new();
    for (key, field) in fields {
        if out.len() == MAX_FIELDS || !is_entry_key(&key) {
            continue;
        }
        let value = clean(&field.value);
        if value.is_empty() || value.chars().count() > MAX_VALUE_CHARS {
            continue;
        }
        let entry = EntryFieldValue {
            value,
            label: clean(&field.label).chars().take(MAX_LABEL_CHARS).collect(),
            reference: field
                .reference
                .map(|r| clean(&r))
                .filter(|r| !r.is_empty() && r.chars().count() <= MAX_REF_CHARS),
        };
        out.insert(key.clone(), entry);
        if units(&out) > MAX_TEXT_UNITS {
            out.remove(&key);
        }
    }
    out
}

/// The stored and synced text; `None` without fields.
pub fn to_text(fields: &EntryFields) -> Option<String> {
    if fields.is_empty() {
        return None;
    }
    serde_json::to_string(fields).ok()
}

/// Reads [`to_text`]'s form, sanitised. Anything unreadable is no fields.
pub fn from_text(text: &str) -> EntryFields {
    if text.encode_utf16().count() > MAX_TEXT_UNITS {
        return EntryFields::new();
    }
    serde_json::from_str(text).map(sanitize).unwrap_or_default()
}

/// Sets references the way the web view may: not at all. Fields whose value stays keep the entry's reference when
/// written ([`keep_references`]).
pub fn without_references(fields: &mut Option<EntryFields>) {
    for field in fields.iter_mut().flat_map(|f| f.values_mut()) {
        field.reference = None;
    }
}

/// The fields as a copy of an entry takes them: references belong to the entry they were set on.
pub fn copied(fields: &EntryFields) -> EntryFields {
    let mut out = Some(fields.clone());
    without_references(&mut out);
    out.unwrap_or_default()
}

/// `new` replacing `old`: a field whose value did not change and that brings no reference keeps the old one.
pub fn keep_references(mut new: EntryFields, old: &EntryFields) -> EntryFields {
    for (key, field) in &mut new {
        if field.reference.is_none() {
            if let Some(before) = old.get(key).filter(|b| b.value == field.value) {
                field.reference.clone_from(&before.reference);
            }
        }
    }
    new
}

/// The fields of one add-on, by its own field keys. Add-ons never see each other's.
pub fn of_addon(fields: &EntryFields, addon_id: &str) -> BTreeMap<String, EntryFieldValue> {
    fields
        .iter()
        .filter_map(|(key, value)| {
            let (addon, field) = key.split_once('/')?;
            (addon == addon_id).then(|| (field.to_string(), value.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(value: &str) -> EntryFieldValue {
        EntryFieldValue {
            value: value.into(),
            label: "L".into(),
            reference: None,
        }
    }

    fn one(key: &str, value: EntryFieldValue) -> EntryFields {
        [(key.to_string(), value)].into()
    }

    #[test]
    fn input_is_cleaned_and_capped() {
        let dirty = EntryFieldValue {
            value: " AB\u{202E}C-1\n".into(),
            label: "a\u{200B}b".into(),
            reference: Some("\u{7}".into()),
        };
        let ok = check(one("a.b/issue", dirty)).unwrap();
        assert_eq!(ok["a.b/issue"].value, "ABC-1");
        assert_eq!(ok["a.b/issue"].label, "ab");
        assert_eq!(ok["a.b/issue"].reference, None);
        assert!(check(one("a.b/issue", field(" "))).unwrap().is_empty());
        for key in ["issue", "a/issue", "a.b/", "a.b/x/y", "A.b/x"] {
            assert!(check(one(key, field("v"))).is_err(), "{key}");
        }
        assert!(check(one("a.b/x", field(&"v".repeat(64)))).is_ok());
        assert!(check(one("a.b/x", field(&"v".repeat(65)))).is_err());
        let long = EntryFieldValue {
            label: "l".repeat(201),
            ..field("v")
        };
        assert!(check(one("a.b/x", long)).is_err());
        let long = EntryFieldValue {
            reference: Some("r".repeat(201)),
            ..field("v")
        };
        assert!(check(one("a.b/x", long)).is_err());
        let many: EntryFields = (0..9).map(|i| (format!("a.b/f{i}"), field("v"))).collect();
        assert!(check(many.clone()).is_err());
        assert_eq!(sanitize(many).len(), MAX_FIELDS);
    }

    #[test]
    fn foreign_data_is_brought_within_the_limits() {
        let mut fields = one("a.b/ok", field("v"));
        fields.insert("bad".into(), field("v"));
        fields.insert("a.b/long".into(), field(&"v".repeat(65)));
        fields.insert(
            "a.b/label".into(),
            EntryFieldValue {
                label: "l".repeat(500),
                reference: Some("r".repeat(201)),
                ..field("v")
            },
        );
        let clean = sanitize(fields);
        assert_eq!(clean.keys().collect::<Vec<_>>(), ["a.b/label", "a.b/ok"]);
        assert_eq!(clean["a.b/label"].label.len(), MAX_LABEL_CHARS);
        assert_eq!(clean["a.b/label"].reference, None);
        assert_eq!(from_text(&to_text(&clean).unwrap()), clean);
        assert!(from_text("[1]").is_empty() && from_text("x").is_empty());
        assert!(from_text(&" ".repeat(MAX_TEXT_UNITS + 1)).is_empty());
    }

    #[test]
    fn add_ons_see_only_their_own_fields_and_references_survive() {
        let mut fields = one("a.b/issue", field("1"));
        fields.insert("a.c/issue".into(), field("2"));
        fields.get_mut("a.b/issue").unwrap().reference = Some("r".into());
        let own = of_addon(&fields, "a.b");
        assert_eq!(own.len(), 1);
        assert_eq!(own["issue"].value, "1");

        let mut input = Some(fields.clone());
        without_references(&mut input);
        let kept = keep_references(input.clone().unwrap(), &fields);
        assert_eq!(kept, fields);
        let mut changed = input.unwrap();
        changed.get_mut("a.b/issue").unwrap().value = "3".into();
        assert_eq!(keep_references(changed, &fields)["a.b/issue"].reference, None);
    }
}
