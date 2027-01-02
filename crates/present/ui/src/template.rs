//! A text with values in it, such as `"Energy {energy} of {maxEnergy}"`.

use std::fmt::Write;

/// The most digits after the point.
const MAX_DECIMALS: u8 = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    /// `{name}`, or `{name:1}` for one digit after the point.
    Value {
        name: String,
        decimals: u8,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template(pub Vec<Part>);

impl Template {
    /// `{{` and `}}` are braces. `known` says whether a value exists.
    ///
    /// # Errors
    /// Says what is wrong, for a person.
    pub fn parse(text: &str, known: impl Fn(&str) -> bool) -> Result<Self, String> {
        let mut parts = vec![];
        let mut plain = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(['{', '}']) {
            plain.push_str(&rest[..at]);
            let brace = &rest[at..at + 1];
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix(brace) {
                plain.push_str(brace);
                rest = after;
                continue;
            }
            if brace == "}" {
                return Err("a `}` without a `{` before it. Write `}}` for a brace".into());
            }
            let Some(end) = rest.find('}') else {
                return Err("a `{` without a `}` after it. Write `{{` for a brace".into());
            };
            let inside = &rest[..end];
            rest = &rest[end + 1..];
            let (name, decimals) = match inside.split_once(':') {
                Some((name, digits)) => match digits.parse::<u8>() {
                    Ok(n) if n <= MAX_DECIMALS => (name, n),
                    _ => {
                        return Err(format!(
                            "`{{{inside}}}`: after the `:` comes how many digits follow the \
                             point, from 0 to {MAX_DECIMALS}"
                        ));
                    }
                },
                None => (inside, 0),
            };
            if !known(name) {
                return Err(format!("`{{{inside}}}`: there is no value `{name}`"));
            }
            if !plain.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut plain)));
            }
            parts.push(Part::Value {
                name: name.into(),
                decimals,
            });
        }
        plain.push_str(rest);
        if !plain.is_empty() {
            parts.push(Part::Text(plain));
        }
        Ok(Self(parts))
    }

    /// The values that it shows.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|part| match part {
            Part::Text(_) => None,
            Part::Value { name, .. } => Some(name.as_str()),
        })
    }

    /// With the values in it: a number of `value`, or else the words of `words`, as they are. A
    /// value that the game doesn't have now shows as `-`.
    #[must_use]
    pub fn fill<'w>(
        &self,
        value: impl Fn(&str) -> Option<f64>,
        words: impl Fn(&str) -> Option<&'w str>,
    ) -> String {
        let mut text = String::new();
        for part in &self.0 {
            match part {
                Part::Text(plain) => text.push_str(plain),
                Part::Value { name, decimals } => match value(name).filter(|v| v.is_finite()) {
                    Some(v) => {
                        let decimals = usize::from(*decimals);
                        let shown = format!("{v:.decimals$}");
                        // No `-0` for a value just below zero.
                        if shown
                            .trim_start_matches('-')
                            .chars()
                            .all(|c| c == '0' || c == '.')
                        {
                            let _ = write!(text, "{:.decimals$}", 0.0);
                        } else {
                            text.push_str(&shown);
                        }
                    }
                    None => text.push_str(words(name).unwrap_or("-")),
                },
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Template, String> {
        Template::parse(text, |name| ["health", "energy"].contains(&name))
    }

    fn value(name: &str) -> Option<f64> {
        match name {
            "health" => Some(72.46),
            "energy" => Some(-0.04),
            _ => None,
        }
    }

    #[test]
    fn values_go_into_the_text() {
        let fill = |text| parse(text).unwrap().fill(value, |_| None);
        assert_eq!(fill("Health {health} left"), "Health 72 left");
        assert_eq!(fill("{health:1}{health:3}"), "72.572.460");
        assert_eq!(fill("{energy} {energy:1}"), "0 0.0");
        assert_eq!(fill("{{health}} }}"), "{health} }");
        assert_eq!(fill(""), "");
        assert_eq!(
            parse("a{health}").unwrap().0,
            [
                Part::Text("a".into()),
                Part::Value {
                    name: "health".into(),
                    decimals: 0
                }
            ]
        );
    }

    #[test]
    fn a_value_that_is_missing_now_is_a_dash() {
        let template = parse("{health}").unwrap();
        assert_eq!(template.fill(|_| None, |_| None), "-");
        assert_eq!(template.fill(|_| Some(f64::NAN), |_| None), "-");
    }

    #[test]
    fn a_wrong_text_says_why() {
        let why = |text| parse(text).unwrap_err();
        assert!(why("{helth}").contains("no value `helth`"));
        assert!(why("a { b").contains("without a `}`"));
        assert!(why("a } b").contains("without a `{`"));
        assert!(why("{health:4}").contains("from 0 to 3"));
        assert!(why("{health:x}").contains("from 0 to 3"));
    }
}
