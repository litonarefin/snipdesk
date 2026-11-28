//! Tiny arithmetic evaluator for `{calc:...}` fields.
//! Grammar: numbers, names (looked up as numbers), + - * / % ^, unary minus, parentheses.

use std::collections::HashMap;

/// Deepest nesting of `(`, unary `-` and `^` allowed; deeper input would overflow the stack.
const MAX_DEPTH: usize = 64;

pub fn eval(expr: &str, vars: &HashMap<String, String>) -> Result<f64, String> {
    let tokens = tokenize(expr)?;
    let mut parser = Parser { tokens: &tokens, pos: 0, vars, depth: 0 };
    let value = parser.expr()?;
    if parser.pos != tokens.len() {
        return Err(format!("Unexpected “{}” in calculation.", tokens[parser.pos]));
    }
    if !value.is_finite() {
        return Err("Calculation result is not a number.".into());
    }
    Ok(value)
}

/// Formats without trailing zeros: `3`, `2.5`, `0.333333`.
pub fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let s = format!("{value:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Name(String),
    Op(char),
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Token::Num(n) => write!(f, "{n}"),
            Token::Name(s) => write!(f, "{s}"),
            Token::Op(c) => write!(f, "{c}"),
        }
    }
}

fn tokenize(s: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Token::Num(text.parse().map_err(|_| format!("Bad number “{text}”."))?));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == ' ' && next_is_word(&chars, i)) {
                i += 1;
            }
            out.push(Token::Name(chars[start..i].iter().collect::<String>().trim().to_string()));
        } else if "+-*/%^()".contains(c) {
            out.push(Token::Op(c));
            i += 1;
        } else {
            return Err(format!("Unexpected “{c}” in calculation."));
        }
    }
    Ok(out)
}

/// Field names may contain single spaces ("Unit price"); a space continues a name only before another letter.
fn next_is_word(chars: &[char], i: usize) -> bool {
    chars.get(i + 1).is_some_and(|c| c.is_alphabetic())
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    vars: &'a HashMap<String, String>,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Token::Op(op)) {
            self.pos += 1;
            return true;
        }
        false
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.power()?;
        loop {
            if self.eat('*') {
                v *= self.power()?;
            } else if self.eat('/') {
                v /= self.power()?;
            } else if self.eat('%') {
                v %= self.power()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn power(&mut self) -> Result<f64, String> {
        let base = self.unary()?;
        if self.eat('^') {
            return Ok(base.powf(self.nested(Self::power)?));
        }
        Ok(base)
    }

    fn unary(&mut self) -> Result<f64, String> {
        if self.eat('-') {
            return Ok(-self.nested(Self::unary)?);
        }
        self.atom()
    }

    /// Runs one recursive step (parentheses, unary minus, powers), refusing input nested too deeply.
    fn nested(&mut self, step: fn(&mut Self) -> Result<f64, String>) -> Result<f64, String> {
        if self.depth >= MAX_DEPTH {
            return Err("Calculation is nested too deeply.".into());
        }
        self.depth += 1;
        let value = step(self);
        self.depth -= 1;
        value
    }

    fn atom(&mut self) -> Result<f64, String> {
        match self.tokens.get(self.pos).cloned() {
            Some(Token::Num(n)) => {
                self.pos += 1;
                Ok(n)
            }
            Some(Token::Name(name)) => {
                self.pos += 1;
                let raw = self.vars.get(&name).ok_or_else(|| format!("Unknown field “{name}” in calculation."))?;
                let cleaned: String = raw.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                cleaned.parse().map_err(|_| format!("Field “{name}” is not a number."))
            }
            Some(Token::Op('(')) => {
                self.pos += 1;
                let v = self.nested(Self::expr)?;
                if !self.eat(')') {
                    return Err("Missing “)” in calculation.".into());
                }
                Ok(v)
            }
            Some(t) => Err(format!("Unexpected “{t}” in calculation.")),
            None => Err("Calculation ended early.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> HashMap<String, String> {
        [("qty", "3"), ("Unit price", "$12.50")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn precedence_parentheses_and_power() {
        assert_eq!(eval("1 + 2 * 3", &vars()).unwrap(), 7.0);
        assert_eq!(eval("(1 + 2) * 3", &vars()).unwrap(), 9.0);
        assert_eq!(eval("2 ^ 3 ^ 2", &vars()).unwrap(), 512.0);
        assert_eq!(eval("-4 + 10 % 3", &vars()).unwrap(), -3.0);
    }

    #[test]
    fn uses_field_values_including_names_with_spaces() {
        assert_eq!(eval("qty * Unit price", &vars()).unwrap(), 37.5);
    }

    #[test]
    fn reports_errors() {
        assert!(eval("1 +", &vars()).is_err());
        assert!(eval("missing * 2", &vars()).is_err());
        assert!(eval("1 / 0", &vars()).is_err());
        assert!(eval("2 $ 3", &vars()).is_err());
    }

    #[test]
    fn formats_numbers_cleanly() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(1.0 / 3.0), "0.333333");
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        let minus = "-".repeat(200_000) + "1";
        assert!(eval(&minus, &vars()).is_err());
        let parens = "(".repeat(200_000) + "1" + &")".repeat(200_000);
        assert!(eval(&parens, &vars()).is_err());
        let powers = "2^".repeat(200_000) + "1";
        assert!(eval(&powers, &vars()).is_err());
        assert_eq!(eval("((((-(-1)))))", &vars()).unwrap(), 1.0);
    }
}
