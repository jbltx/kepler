//! What a plain YAML scalar means.
//!
//! YAML 1.1 and 1.2 read some of them differently, so UGAS forbids those (§1.3). Without this, `no`
//! or `010` would mean one thing here and another in the reference tools.

use crate::Value;

/// Reads a scalar that has no quotes, or says why it isn't allowed.
pub(crate) fn plain(text: &str) -> Result<Value, String> {
    let twofold = |one: &str, two: &str| {
        Err(format!(
            "is {one} in YAML 1.1 and {two} in YAML 1.2: put it in quotes if it's text, or write it another way"
        ))
    };
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        "=" | "<<" => return twofold("a special key", "text"),
        _ => {}
    }
    if ["yes", "no", "on", "off", "y", "n"]
        .iter()
        .any(|word| word.eq_ignore_ascii_case(text))
    {
        return twofold("true or false", "text");
    }
    if is_date(text) {
        return twofold("a date", "text");
    }

    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    let signed = body.len() < text.len();
    // Both versions read these the same, but JSON has no such number. A schema can't refuse them
    // everywhere, because some places take any value.
    if matches!(body, ".inf" | ".Inf" | ".INF") || matches!(text, ".nan" | ".NaN" | ".NAN") {
        return Err("isn't a finite number, and no UGAS value can be".into());
    }
    if let Some(digits) = body.strip_prefix("0x").filter(|d| all(d, hex)) {
        if signed || digits.contains('_') {
            return twofold("a number", "text");
        }
        let digits = digits.trim_start_matches('0');
        // Sixteen digits fit, and no game needs a larger one.
        return match u64::from_str_radix(if digits.is_empty() { "0" } else { digits }, 16) {
            #[expect(clippy::cast_precision_loss, reason = "UGAS numbers are binary64")]
            Ok(value) => Ok(Value::Number(value as f64)),
            Err(_) => Err("is too large".into()),
        };
    }
    if body.strip_prefix("0b").is_some_and(|d| all(d, binary)) {
        return twofold("a number", "text");
    }
    if !signed && body.strip_prefix("0o").is_some_and(|d| all(d, octal)) {
        return twofold("text", "a number");
    }
    if is_sexagesimal(body) {
        return twofold("a number of base 60", "text");
    }

    let (mantissa, exponent) = match body.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (body, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let part = fraction.unwrap_or_default();
    let starts_with_digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
    let exponent_digits = exponent.map(|e| e.strip_prefix(['+', '-']).unwrap_or(e));

    let new = whole
        .bytes()
        .chain(part.bytes())
        .all(|b| b.is_ascii_digit())
        && !(whole.is_empty() && part.is_empty())
        && exponent_digits.is_none_or(|e| all(e, decimal));
    let old = if fraction.is_none() && exponent.is_none() {
        // A leading zero makes it octal, or text if it has an 8 or a 9.
        starts_with_digit(whole)
            && match whole.strip_prefix('0') {
                Some("") => true,
                Some(rest) => all(rest, |b| octal(b) || b == b'_'),
                None => all(whole, |b| decimal(b) || b == b'_'),
            }
    } else {
        let start = if whole.is_empty() {
            !signed && starts_with_digit(part)
        } else {
            starts_with_digit(whole)
        };
        start
            && fraction.is_some()
            && (whole.bytes().chain(part.bytes())).all(|b| decimal(b) || b == b'_')
            && exponent.is_none_or(|e| e.starts_with(['+', '-']) && all(&e[1..], decimal))
    };
    // `010` is eight or ten. `0010.5` is the same number in both, and §1.3 refuses it all the same.
    let leading_zero = whole.starts_with('0') && whole != "0";
    let integer = fraction.is_none() && exponent.is_none();
    match (old, new) {
        (true, true) if leading_zero && integer => twofold("an octal number", "a decimal number"),
        (true, true) if leading_zero => {
            Err("has a leading zero, and no UGAS number can: write it without".into())
        }
        (true, true) => match text.parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(Value::Number(value)),
            _ => Err("is too large".into()),
        },
        (true, false) => twofold("a number", "text"),
        (false, true) => twofold("text", "a number"),
        (false, false) => Ok(Value::Text(text.into())),
    }
}

/// Whether a number that [`plain`] accepts is written as an integer.
pub(crate) fn is_integer(number: &str) -> bool {
    let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
    is_hex(number) || all(digits, decimal)
}

/// Whether a number that [`plain`] accepts is hexadecimal.
pub(crate) fn is_hex(number: &str) -> bool {
    number.starts_with("0x")
}

/// Whether there is at least one digit, and nothing else.
fn all(digits: &str, is_digit: fn(u8) -> bool) -> bool {
    !digits.is_empty() && digits.bytes().all(is_digit)
}

fn decimal(b: u8) -> bool {
    b.is_ascii_digit()
}

fn octal(b: u8) -> bool {
    matches!(b, b'0'..=b'7')
}

fn binary(b: u8) -> bool {
    matches!(b, b'0' | b'1' | b'_')
}

fn hex(b: u8) -> bool {
    b.is_ascii_hexdigit() || b == b'_'
}

/// Such as `1:30` or `1:30.5`.
fn is_sexagesimal(body: &str) -> bool {
    let (whole, fraction) = match body.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (body, None),
    };
    let mut parts = whole.split(':');
    let first = parts.next().unwrap_or_default();
    let mut rest = parts.peekable();
    let sixty = |part: &str| {
        all(part, decimal) && (part.len() == 1 || part.len() == 2 && part.as_bytes()[0] < b'6')
    };
    rest.peek().is_some()
        && rest.all(sixty)
        && first.bytes().all(|b| decimal(b) || b == b'_')
        && match fraction {
            Some(part) => {
                first.starts_with(|c: char| c.is_ascii_digit())
                    && part.bytes().all(|b| decimal(b) || b == b'_')
            }
            None => first.starts_with(|c| matches!(c, '1'..='9')),
        }
}

/// Such as `2001-12-14` or `2001-12-14 21:59:43.10 -5`.
fn is_date(text: &str) -> bool {
    let end = text.find(['T', 't', ' ', '\t']).unwrap_or(text.len());
    let (date, time) = text.split_at(end);
    let numbers = |text: &str, separator: char, shape: &[(usize, usize)]| {
        let parts: Vec<&str> = text.split(separator).take(shape.len() + 1).collect();
        parts.len() == shape.len()
            && (parts.iter().zip(shape))
                .all(|(p, (least, most))| all(p, decimal) && (*least..=*most).contains(&p.len()))
    };
    if time.is_empty() {
        return numbers(date, '-', &[(4, 4), (2, 2), (2, 2)]);
    }
    let time = time.trim_start_matches([' ', '\t']);
    let time = match time.strip_prefix(['T', 't']) {
        // Either the letter or white space.
        Some(rest) if text[end..].starts_with(['T', 't']) => rest,
        Some(_) => return false,
        None => time,
    };
    let clock_end = time.find(|c: char| !c.is_ascii_digit() && c != ':');
    let (clock, rest) = time.split_at(clock_end.unwrap_or(time.len()));
    let rest = rest.strip_prefix('.').map_or(rest, |fraction| {
        fraction.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let zone = rest.trim_start_matches([' ', '\t']);
    let zone_fits = match zone.strip_prefix(['+', '-']) {
        Some(zone) => numbers(zone, ':', &[(1, 2)]) || numbers(zone, ':', &[(1, 2), (2, 2)]),
        None => zone == "Z" || rest.is_empty(),
    };
    numbers(date, '-', &[(4, 4), (1, 2), (1, 2)])
        && numbers(clock, ':', &[(1, 2), (2, 2), (2, 2)])
        && zone_fits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars_that_read_the_same_everywhere() {
        let number = |text: &str| match plain(text) {
            Ok(Value::Number(value)) => value,
            other => panic!("{text}: {other:?}"),
        };
        for (text, value) in [
            ("0", 0.0),
            ("-12", -12.0),
            ("+3", 3.0),
            ("1.", 1.0),
            (".5", 0.5),
            ("1.5e+3", 1500.0),
            ("0.1", 0.1),
            ("0x1F", 31.0),
            ("0x00000000000000000001", 1.0),
        ] {
            assert_eq!(number(text), value, "{text}");
        }
        for text in [
            "State.Stunned",
            "1.2.3",
            "-",
            ".",
            "+",
            "0x",
            "0o8",
            "0b2",
            "-0o17",
            "1:75",
            "0:30",
            "0_9",
            "e3",
            "1e",
            "_1",
            "2001-1-1",
            "12-12-2001",
            "nope",
            "nUll",
            "tRue",
            "-.nan",
            "é",
        ] {
            assert_eq!(plain(text), Ok(Value::Text(text.into())), "{text}");
        }
        assert_eq!(plain("~"), Ok(Value::Null));
        assert_eq!(plain("True"), Ok(Value::Bool(true)));
    }

    #[test]
    fn scalars_with_two_meanings_are_refused() {
        for text in [
            "yes",
            "No",
            "ON",
            "off",
            "y",
            "N",
            "010",
            "08",
            "00",
            "-01",
            "1_0",
            "0x1_0",
            "0_7",
            "1_0.5",
            ".5_0",
            "1:30",
            "-1:30:00",
            "0:30.5",
            "0b1",
            "-0b1",
            "0o17",
            "-0x1F",
            "1e3",
            "1e+3",
            "1.5e3",
            "+.5",
            "-.5",
            "2001-12-14",
            "2001-1-4 1:02:03",
            "2001-12-14T21:59:43.10-05:00",
            "2001-12-14 21:59:43 Z",
            "=",
            "<<",
        ] {
            let error = plain(text).expect_err(text);
            assert!(error.contains("YAML 1.1"), "{text}: {error}");
        }
    }

    #[test]
    fn numbers_with_a_leading_zero_are_refused() {
        for text in ["0010.5", "00.5", "-00.5", "+01.5", "01.0e+3", "00.0"] {
            let error = plain(text).expect_err(text);
            assert!(error.contains("leading zero"), "{text}: {error}");
        }
        for (text, value) in [("0.5", 0.5), ("-0.5", -0.5), ("0", 0.0), ("0.0e+3", 0.0)] {
            assert_eq!(plain(text), Ok(Value::Number(value)), "{text}");
        }
    }

    #[test]
    fn numbers_that_are_not_finite_are_refused() {
        for text in [".inf", "-.INF", ".nan", "1.0e+999", "0xFFFFFFFFFFFFFFFFF"] {
            assert!(plain(text).is_err(), "{text}");
        }
        let long = "9".repeat(400);
        assert!(plain(&long).is_err());
    }
}
