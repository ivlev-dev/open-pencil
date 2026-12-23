//! Arithmetic expression calculator tool.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::registry::{ToolCategory, ToolDef, ToolPolicy, make_info, output_object, parse_args};
use crate::{ToolContext, ToolError};

const MAX_EXPRESSION_BYTES: usize = 4_096;
const MAX_EXPRESSIONS: usize = 100;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalcArgs {
    pub expr: String,
}

#[must_use]
pub fn calc_tool() -> ToolDef {
    ToolDef {
        info: make_info::<CalcArgs>(
            "calc",
            "Evaluate arithmetic expressions with + - * / % **, parentheses, constants pi/e, and common math functions.",
            ToolCategory::Analyze,
            ToolPolicy::read_only(),
            output_object(
                json!({
                    "expr": {"type": "string"},
                    "result": {"type": "number"},
                    "count": {"type": "integer"},
                    "results": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "expr": {"type": "string"},
                                "result": {"type": "number"}
                            }
                        }
                    }
                }),
                &[],
            ),
        ),
        handler: calc,
    }
}

fn calc(_context: &mut ToolContext, arguments: &Value) -> Result<Value, ToolError> {
    let args: CalcArgs = parse_args("calc", arguments)?;
    let trimmed = args.expr.trim();
    if trimmed.is_empty() {
        return Err(ToolError::InvalidInput(
            "expression must not be empty".to_owned(),
        ));
    }
    let expressions: Vec<String> = if trimmed.starts_with('[') {
        let value: Value = serde_json::from_str(trimmed).map_err(|error| {
            ToolError::InvalidInput(format!("invalid expression array: {error}"))
        })?;
        let Some(array) = value.as_array() else {
            return Err(ToolError::InvalidInput(
                "expression array must be a JSON array of strings".to_owned(),
            ));
        };
        if array.is_empty() || array.len() > MAX_EXPRESSIONS {
            return Err(ToolError::InvalidInput(format!(
                "expression array must contain 1..={MAX_EXPRESSIONS} items"
            )));
        }
        let mut list = Vec::with_capacity(array.len());
        for item in array {
            let Some(text) = item.as_str() else {
                return Err(ToolError::InvalidInput(
                    "expression array must contain only strings".to_owned(),
                ));
            };
            list.push(text.to_owned());
        }
        list
    } else {
        vec![args.expr]
    };
    let mut results = Vec::with_capacity(expressions.len());
    for expression in &expressions {
        if expression.len() > MAX_EXPRESSION_BYTES {
            return Err(ToolError::LimitExceeded(format!(
                "expression exceeds the {MAX_EXPRESSION_BYTES}-byte limit"
            )));
        }
        let value = evaluate(expression).map_err(ToolError::InvalidInput)?;
        if !value.is_finite() {
            return Err(ToolError::InvalidInput(format!(
                "expression produced a non-finite result: {expression}"
            )));
        }
        results.push(json!({"expr": expression, "result": value}));
    }
    if results.len() == 1 {
        let single = results.remove(0);
        return Ok(json!({
            "expr": single.get("expr").cloned().unwrap_or(Value::Null),
            "result": single.get("result").cloned().unwrap_or(Value::Null),
        }));
    }
    Ok(json!({
        "count": results.len(),
        "results": results,
    }))
}

fn evaluate(expression: &str) -> Result<f64, String> {
    let mut parser = Parser {
        bytes: expression.as_bytes(),
        position: 0,
    };
    let value = parser.parse_expr()?;
    parser.skip_whitespace();
    if parser.position != parser.bytes.len() {
        return Err(format!("unexpected character at byte {}", parser.position));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn skip_whitespace(&mut self) {
        while self
            .bytes
            .get(self.position)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.position += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_whitespace();
        self.bytes.get(self.position).copied()
    }

    fn parse_expr(&mut self) -> Result<f64, String> {
        let mut value = self.parse_term()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.position += 1;
                    value += self.parse_term()?;
                }
                Some(b'-') => {
                    self.position += 1;
                    value -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn parse_term(&mut self) -> Result<f64, String> {
        let mut value = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(b'*') => {
                    if self.bytes.get(self.position + 1) == Some(&b'*') {
                        break;
                    }
                    self.position += 1;
                    value *= self.parse_unary()?;
                }
                Some(b'/') => {
                    self.position += 1;
                    let divisor = self.parse_unary()?;
                    if divisor == 0.0 {
                        return Err("division by zero".to_owned());
                    }
                    value /= divisor;
                }
                Some(b'%') => {
                    self.position += 1;
                    let divisor = self.parse_unary()?;
                    if divisor == 0.0 {
                        return Err("modulo by zero".to_owned());
                    }
                    value %= divisor;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'+') => {
                self.position += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.position += 1;
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<f64, String> {
        let base = self.parse_primary()?;
        if self.peek() == Some(b'*') && self.bytes.get(self.position + 1) == Some(&b'*') {
            self.position += 2;
            let exponent = self.parse_unary()?;
            Ok(base.powf(exponent))
        } else {
            Ok(base)
        }
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        let Some(byte) = self.peek() else {
            return Err("unexpected end of expression".to_owned());
        };
        if byte == b'(' {
            self.position += 1;
            let value = self.parse_expr()?;
            if self.peek() != Some(b')') {
                return Err("missing closing parenthesis".to_owned());
            }
            self.position += 1;
            return Ok(value);
        }
        if byte.is_ascii_digit() || byte == b'.' {
            return self.parse_number();
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            return self.parse_identifier();
        }
        Err(format!(
            "unexpected character '{}' at byte {}",
            char::from(byte),
            self.position
        ))
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(u8::is_ascii_digit)
        {
            self.position += 1;
        }
        if self.bytes.get(self.position) == Some(&b'.') {
            self.position += 1;
            while self
                .bytes
                .get(self.position)
                .is_some_and(u8::is_ascii_digit)
            {
                self.position += 1;
            }
        }
        if matches!(self.bytes.get(self.position), Some(b'e' | b'E')) {
            let exponent_start = self.position;
            self.position += 1;
            if matches!(self.bytes.get(self.position), Some(b'+' | b'-')) {
                self.position += 1;
            }
            let digits_start = self.position;
            while self
                .bytes
                .get(self.position)
                .is_some_and(u8::is_ascii_digit)
            {
                self.position += 1;
            }
            if digits_start == self.position {
                self.position = exponent_start;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|_| "invalid number".to_owned())?;
        text.parse::<f64>()
            .map_err(|_| format!("invalid number: {text}"))
    }

    fn parse_identifier(&mut self) -> Result<f64, String> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            self.position += 1;
        }
        let name = std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|_| "invalid identifier".to_owned())?
            .to_ascii_lowercase();
        if self.peek() != Some(b'(') {
            return match name.as_str() {
                "pi" => Ok(std::f64::consts::PI),
                "e" => Ok(std::f64::consts::E),
                _ => Err(format!("unknown constant: {name}")),
            };
        }
        self.position += 1;
        let mut args = Vec::new();
        if self.peek() == Some(b')') {
            self.position += 1;
        } else {
            loop {
                args.push(self.parse_expr()?);
                match self.peek() {
                    Some(b',') => {
                        self.position += 1;
                    }
                    Some(b')') => {
                        self.position += 1;
                        break;
                    }
                    _ => return Err(format!("expected ',' or ')' in call to {name}")),
                }
            }
        }
        apply_function(&name, &args)
    }
}

fn apply_function(name: &str, args: &[f64]) -> Result<f64, String> {
    let unary = |function: fn(f64) -> f64| -> Result<f64, String> {
        if args.len() != 1 {
            return Err(format!("{name} expects 1 argument"));
        }
        Ok(function(args[0]))
    };
    match name {
        "abs" => unary(f64::abs),
        "sqrt" => unary(f64::sqrt),
        "floor" => unary(f64::floor),
        "ceil" => unary(f64::ceil),
        "round" => unary(f64::round),
        "trunc" => unary(f64::trunc),
        "sign" => unary(f64::signum),
        "sin" => unary(f64::sin),
        "cos" => unary(f64::cos),
        "tan" => unary(f64::tan),
        "asin" => unary(f64::asin),
        "acos" => unary(f64::acos),
        "atan" => unary(f64::atan),
        "ln" => unary(f64::ln),
        "log" => unary(f64::ln),
        "log2" => unary(f64::log2),
        "log10" => unary(f64::log10),
        "exp" => unary(f64::exp),
        "min" => {
            if args.is_empty() {
                return Err("min expects at least 1 argument".to_owned());
            }
            Ok(args.iter().copied().fold(f64::INFINITY, f64::min))
        }
        "max" => {
            if args.is_empty() {
                return Err("max expects at least 1 argument".to_owned());
            }
            Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        }
        "pow" => {
            if args.len() != 2 {
                return Err("pow expects 2 arguments".to_owned());
            }
            Ok(args[0].powf(args[1]))
        }
        "clamp" => {
            if args.len() != 3 {
                return Err("clamp expects 3 arguments".to_owned());
            }
            Ok(args[0].clamp(args[1].min(args[2]), args[2].max(args[1])))
        }
        other => Err(format!("unknown function: {other}")),
    }
}
