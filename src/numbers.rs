use serde_json::{Number, Value};
use std::str::FromStr;

/// Exponent safety cap matching PackOBF's `MAX_EXPONENT` to avoid huge allocations
/// on pathological inputs like `1e100000`.
const MAX_EXPONENT: i64 = 10_000;

/// Recursively normalizes numeric values in a [`serde_json::Value`] tree into compact
/// plain decimal notation (e.g. `1.0` -> `1`, `0.500` -> `0.5`, `-0.0` -> `0`, `1e2` -> `100`).
///
/// Works identically with or without `serde_json`'s `arbitrary_precision` feature enabled.
pub fn clean_json_numbers(value: &mut Value) {
    match value {
        Value::Number(n) => {
            let raw = n.to_string();
            if let Some(normalized) = normalize_json_number(&raw)
                && normalized != raw
                && let Ok(parsed) = Number::from_str(&normalized)
            {
                *n = parsed;
            }
        }
        Value::Array(arr) => {
            for item in arr {
                clean_json_numbers(item);
            }
        }
        Value::Object(obj) => {
            for val in obj.values_mut() {
                clean_json_numbers(val);
            }
        }
        _ => {}
    }
}

/// Normalizes a valid JSON number literal string into its shortest plain decimal form,
/// returning `None` if the exponent exceeds the safety cap (`10_000`) or the string is malformed.
#[must_use]
pub fn normalize_json_number(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    let (negative, rest) = s
        .strip_prefix('-')
        .map_or_else(|| (false, s.strip_prefix('+').unwrap_or(s)), |r| (true, r));

    let (mantissa, exp) = match rest.find(['e', 'E']) {
        Some(idx) => {
            let exp_val = rest[idx + 1..].parse::<i64>().ok()?;
            if exp_val.abs() > MAX_EXPONENT {
                return None;
            }
            (&rest[..idx], exp_val)
        }
        None => (rest, 0),
    };

    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((i, f)) => (i, f),
        None => (mantissa, ""),
    };

    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    // Collect all significant digits and track the decimal point position relative to them.
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);

    let first_nonzero = digits.bytes().position(|b| b != b'0');
    let Some(first_nz) = first_nonzero else {
        return Some("0".to_string());
    };
    let last_nz = digits.bytes().rposition(|b| b != b'0').unwrap_or(first_nz);

    // Decimal point originally sits after `int_part.len()` digits in `digits`.
    // After stripping `first_nz` leading zeros, it sits at `int_part.len() - first_nz + exp`.
    let sig = &digits[first_nz..=last_nz];
    let decimal_pos = (int_part.len() as i64) - (first_nz as i64) + exp;

    // Guard against huge expanded strings from combining mantissa length and exponent.
    if !(-MAX_EXPONENT..=MAX_EXPONENT).contains(&decimal_pos) {
        return None;
    }

    let mut out = String::new();
    if negative {
        out.push('-');
    }

    let sig_len = sig.len() as i64;
    if decimal_pos <= 0 {
        out.push_str("0.");
        for _ in 0..(-decimal_pos) {
            out.push('0');
        }
        out.push_str(sig);
    } else if decimal_pos >= sig_len {
        out.push_str(sig);
        for _ in 0..(decimal_pos - sig_len) {
            out.push('0');
        }
    } else {
        let split = decimal_pos as usize;
        out.push_str(&sig[..split]);
        out.push('.');
        out.push_str(&sig[split..]);
    }

    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_common_json_numbers() {
        assert_eq!(normalize_json_number("1.0").as_deref(), Some("1"));
        assert_eq!(normalize_json_number("0.0").as_deref(), Some("0"));
        assert_eq!(normalize_json_number("-0.0").as_deref(), Some("0"));
        assert_eq!(normalize_json_number("0.500").as_deref(), Some("0.5"));
        assert_eq!(normalize_json_number("1e2").as_deref(), Some("100"));
        assert_eq!(normalize_json_number("1.5e-2").as_deref(), Some("0.015"));
        assert_eq!(normalize_json_number("-2.50e1").as_deref(), Some("-25"));
        assert_eq!(normalize_json_number("0e5").as_deref(), Some("0"));
        assert_eq!(normalize_json_number("1e20000"), None);
    }

    #[test]
    fn cleans_nested_value_tree() {
        let mut val = json!({
            "a": 1.0,
            "b": [0.50, -0.0, 2.0],
            "c": "1.0"
        });
        clean_json_numbers(&mut val);
        assert_eq!(
            serde_json::to_string(&val).unwrap(),
            r#"{"a":1,"b":[0.5,0,2],"c":"1.0"}"#
        );
    }
}
