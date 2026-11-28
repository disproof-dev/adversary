use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::AdapterError;

/// Serializes JSON with recursively sorted object keys.
///
/// Array order is preserved. Adapters must not supply non-finite floats.
pub fn canonical_json<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, AdapterError> {
    let mut value =
        serde_json::to_value(value).map_err(|error| AdapterError::new(error.to_string()))?;
    value.sort_all_objects();
    serde_json::to_vec(&value).map_err(|error| AdapterError::new(error.to_string()))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        hex.push(char::from(HEX[usize::from(byte >> 4)]));
        hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    hex
}

/// Orders actions by canonical JSON bytes and rejects ambiguous duplicates.
pub fn canonical_actions<A: Serialize>(actions: Vec<A>) -> Result<Vec<A>, AdapterError> {
    let mut encoded = actions
        .into_iter()
        .map(|action| {
            let bytes = canonical_json(&action)?;
            Ok((bytes, action))
        })
        .collect::<Result<Vec<_>, AdapterError>>()?;

    encoded.sort_by(|left, right| left.0.cmp(&right.0));

    if encoded.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(AdapterError::new(
            "enabled actions contain duplicate canonical representations",
        ));
    }

    Ok(encoded.into_iter().map(|(_, action)| action).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn object_insertion_order_does_not_change_bytes() {
        let mut first = serde_json::Map::new();
        first.insert("z".into(), json!({"b": 2, "a": 1}));
        first.insert("a".into(), json!([3, 2, 1]));

        let mut second = serde_json::Map::new();
        second.insert("a".into(), json!([3, 2, 1]));
        second.insert("z".into(), json!({"a": 1, "b": 2}));

        let bytes = canonical_json(&Value::Object(first)).unwrap();

        assert_eq!(bytes, canonical_json(&Value::Object(second)).unwrap());
        assert_eq!(bytes, br#"{"a":[3,2,1],"z":{"a":1,"b":2}}"#);
    }

    #[test]
    fn array_order_is_preserved() {
        assert_ne!(
            canonical_json(&json!([1, 2])).unwrap(),
            canonical_json(&json!([2, 1])).unwrap()
        );
    }

    #[test]
    fn duplicate_actions_are_rejected() {
        assert!(canonical_actions(vec![1_u32, 2, 1]).is_err());
    }

    #[test]
    fn actions_are_sorted_by_bytes_not_numeric_value() {
        assert_eq!(
            canonical_actions(vec![2_u32, 10, 1]).unwrap(),
            vec![1, 10, 2]
        );
    }

    #[test]
    fn empty_action_set_is_valid() {
        assert!(canonical_actions(Vec::<u32>::new()).unwrap().is_empty());
    }
}
