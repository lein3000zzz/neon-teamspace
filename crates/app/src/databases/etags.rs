//! A row's etags: for each property, a short hash of the row's value of it, as the caller
//! reads it in a row's `values`. A client keeps the etags it read beside the values, and a
//! change to a row names them as what it expects to find: a property whose etag differs
//! changed since, and the change does not overwrite it unawares.
//!
//! An etag is the same whenever the value is, whatever wrote it: the value as rows give it
//! is already in one form, options and people by id, dates in UTC, numbers as numbers. No
//! value has an etag too, the same for every property, so a client expects a property to
//! be empty as it expects any value. Etags hash the value alone, the property's name and
//! the row's other values aside, so renaming a property or an option, or changing another
//! property, leaves them as they are.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use neon_domain::databases::Schema;
use serde_json::Value as Json;
use sha2::{Digest as _, Sha256};

use super::RowView;

/// How many bytes of the SHA-256 an etag keeps: 12, which base64url writes in 16
/// characters.
const ETAG_BYTES: usize = 12;

/// The etag of a value as rows give it, `None` for no value: the base64url of the first 12
/// bytes of the SHA-256 of its JSON, written with every object's keys in order.
pub fn etag(value: Option<&Json>) -> String {
    let mut text = Vec::new();
    canonical(value.unwrap_or(&Json::Null), &mut text);
    let digest = Sha256::digest(&text);
    URL_SAFE_NO_PAD.encode(&digest[..ETAG_BYTES])
}

/// JSON written the one way: objects' keys in byte order, whatever order the map keeps.
fn canonical(value: &Json, out: &mut Vec<u8>) {
    match value {
        Json::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(Json::String(key.clone()).to_string().as_bytes());
                out.push(b':');
                canonical(&fields[key.as_str()], out);
            }
            out.push(b'}');
        }
        Json::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canonical(item, out);
            }
            out.push(b']');
        }
        scalar => out.extend_from_slice(scalar.to_string().as_bytes()),
    }
}

/// The etag of each property the caller of `row` sees, by property id, from the values
/// `row` holds for them: every property of `schema`, or the title alone for someone who
/// sees the row without its database.
pub(crate) fn etags_of(schema: &Schema, row: &RowView) -> BTreeMap<String, String> {
    let title_only;
    let seen = if row.database_id.is_some() {
        schema
    } else {
        title_only = schema.title_only();
        &title_only
    };
    seen.properties
        .iter()
        .map(|property| {
            let key = property.id.to_string();
            let tag = etag(row.values.get(&key));
            (key, tag)
        })
        .collect()
}

/// `row` with the etags of what its caller sees.
pub(crate) fn with_etags(schema: &Schema, mut row: RowView) -> RowView {
    row.etags = Some(etags_of(schema, &row));
    row
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_etag_is_a_short_hash_of_the_value_alone() {
        let tag = etag(Some(&json!("Fix login")));
        assert_eq!(tag.len(), 16);
        assert!(
            tag.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{tag}"
        );
        assert_eq!(tag, etag(Some(&json!("Fix login"))));
        assert_ne!(tag, etag(Some(&json!("Fix the login"))));
        // No value has one etag, which no value of a type shares.
        assert_eq!(etag(None), etag(Some(&Json::Null)));
        for value in [json!(""), json!(0), json!(false), json!([]), json!({})] {
            assert_ne!(etag(None), etag(Some(&value)), "{value}");
        }
        // Types tell apart what reads the same.
        assert_ne!(etag(Some(&json!("3"))), etag(Some(&json!(3.0))));
        assert_ne!(
            etag(Some(&json!(["a", "b"]))),
            etag(Some(&json!(["b", "a"])))
        );
    }

    #[test]
    fn objects_hash_the_same_whatever_order_their_keys_come_in() {
        let mut ordered = serde_json::Map::new();
        ordered.insert("start".to_owned(), json!("2026-11-22"));
        ordered.insert("end".to_owned(), json!("2026-11-24"));
        let mut reversed = serde_json::Map::new();
        reversed.insert("end".to_owned(), json!("2026-11-24"));
        reversed.insert("start".to_owned(), json!("2026-11-22"));
        assert_eq!(
            etag(Some(&Json::Object(ordered))),
            etag(Some(&Json::Object(reversed)))
        );
        let mut text = Vec::new();
        canonical(&json!({"b": [1.5, "x\"y"], "a": null}), &mut text);
        assert_eq!(
            String::from_utf8(text).expect("UTF-8"),
            r#"{"a":null,"b":[1.5,"x\"y"]}"#
        );
    }
}
