use serde::Serialize;
use serde_json::Value;

use crate::AdapterError;

/// Serializes JSON with recursively sorted object keys.
///
/// Array order is preserved. Adapters must not supply non-finite floats.
pub fn canonical_json<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, AdapterError> {
    let value =
        serde_json::to_value(value).map_err(|error| AdapterError::new(error.to_string()))?;

    let mut output = Vec::new();
    write_value(&value, &mut output).map_err(|error| AdapterError::new(error.to_string()))?;

    Ok(output)
}

fn write_value(value: &Value, output: &mut Vec<u8>) -> serde_json::Result<()> {
    match value {
        Value::Object(object) => {
            let mut entries: Vec<_> = object.iter().collect();
            entries.sort_by_key(|(key, _)| *key);

            output.push(b'{');

            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }

                serde_json::to_writer(&mut *output, key)?;
                output.push(b':');
                write_value(value, output)?;
            }

            output.push(b'}');
        }

        Value::Array(values) => {
            output.push(b'[');

            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }

                write_value(value, output)?;
            }

            output.push(b']');
        }

        _ => serde_json::to_writer(&mut *output, value)?,
    }

    Ok(())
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
    use serde_json::json;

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
