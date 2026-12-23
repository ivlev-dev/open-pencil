use std::f32::consts::PI;

use open_pencil_graph::{Color, ShaderPaint};

use crate::effects::hash_unit;

const MAX_EXPR_CHARS: usize = 4096;
const MAX_TOKENS: usize = 512;
const MAX_DEPTH: u32 = 32;
const MAX_STEPS: u32 = 256;

pub(crate) struct ShaderProgram {
    kind: ProgramKind,
    params: Vec<(String, f32)>,
}

enum ProgramKind {
    Expr(Expr),
    PresetNoise { seed: u32, scale: f32 },
    PresetSolid,
}

enum Expr {
    Number(f32),
    Variable(String),
    Negate(Box<Self>),
    Binary(BinaryOp, Box<Self>, Box<Self>),
    Member(Box<Self>, usize),
    Call(String, Vec<Self>),
}

#[derive(Clone, Copy)]
enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Clone, Copy)]
struct Value {
    data: [f32; 4],
    len: u8,
}

impl Value {
    const fn scalar(value: f32) -> Self {
        Self {
            data: [value, 0.0, 0.0, 0.0],
            len: 1,
        }
    }

    fn pair(values: [f32; 2]) -> Self {
        Self {
            data: [values[0], values[1], 0.0, 0.0],
            len: 2,
        }
    }

    fn from_components(components: &[f32]) -> Option<Self> {
        if components.is_empty() || components.len() > 4 {
            return None;
        }
        let mut data = [0.0_f32; 4];
        for (slot, value) in data.iter_mut().zip(components) {
            *slot = *value;
        }
        let len = u8::try_from(components.len()).ok()?;
        Some(Self { data, len })
    }

    fn len(self) -> usize {
        usize::from(self.len)
    }

    fn component(self, index: usize) -> Option<f32> {
        if index >= self.len() {
            return None;
        }
        self.data.get(index).copied()
    }
}

impl ShaderProgram {
    pub(crate) fn compile(paint: &ShaderPaint) -> Option<Self> {
        let params = paint
            .params
            .iter()
            .map(|param| (param.name.to_string(), param.value))
            .collect();
        let trimmed = paint.source.trim();
        if let Some(name) = trimmed.strip_prefix("preset:") {
            let kind = match name.trim() {
                "solid" => ProgramKind::PresetSolid,
                "noise" => {
                    let seed = param_value(&paint.params, "seed").map_or(0, float_to_u32);
                    let scale = param_value(&paint.params, "scale")
                        .filter(|scale| scale.is_finite() && *scale > 0.0)
                        .unwrap_or(64.0);
                    ProgramKind::PresetNoise { seed, scale }
                }
                "gradient" => ProgramKind::Expr(parse_expression("vec4(u.x, u.y, 0.0, 1.0)")?),
                "checker" => ProgramKind::Expr(parse_expression(
                    "vec4(vec3(step(0.5, mod(floor((u.x + u.y) * 8.0), 2.0))), 1.0)",
                )?),
                _ => return None,
            };
            return Some(Self { kind, params });
        }
        let expression = extract_expression(trimmed);
        let expr = parse_expression(expression)?;
        Some(Self {
            kind: ProgramKind::Expr(expr),
            params,
        })
    }

    pub(crate) fn sample(&self, uv: [f32; 2], local: [f32; 2], size: [f32; 2]) -> Option<Color> {
        match &self.kind {
            ProgramKind::PresetSolid => None,
            ProgramKind::PresetNoise { seed, scale } => {
                let x = to_cell(uv[0], *scale);
                let y = to_cell(uv[1], *scale);
                let value = hash_unit(x, y, *seed);
                Some(Color::new(value, value, value, 1.0))
            }
            ProgramKind::Expr(expr) => {
                let mut context = EvalContext {
                    uv,
                    local,
                    size,
                    params: &self.params,
                    steps: MAX_STEPS,
                };
                let value = eval(expr, &mut context, 0)?;
                value_to_color(value)
            }
        }
    }
}

fn param_value(params: &[open_pencil_graph::ShaderParam], name: &str) -> Option<f32> {
    params
        .iter()
        .find(|param| param.name.as_str() == name)
        .map(|param| param.value)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the non-negative u32 range before conversion"
)]
fn float_to_u32(value: f32) -> u32 {
    let rounded = value.round().clamp(0.0, u32::MAX as f32);
    if rounded >= u32::MAX as f32 {
        u32::MAX
    } else {
        rounded as u32
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the normalized coordinate is clamped to a small non-negative cell grid"
)]
fn to_cell(value: f32, scale: f32) -> u32 {
    let scaled = (value * scale).floor().clamp(0.0, 65_535.0);
    scaled as u32
}

fn extract_expression(source: &str) -> &str {
    if let Some(index) = source.find("return") {
        let rest = &source[index + "return".len()..];
        let end = rest.find([';', '}']).unwrap_or(rest.len());
        return rest[..end].trim();
    }
    source
        .trim()
        .trim_end_matches(';')
        .trim_end_matches('}')
        .trim()
}

fn parse_expression(text: &str) -> Option<Expr> {
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return None;
    }
    let mut parser = Parser { tokens, index: 0 };
    let expr = parser.parse_add(0)?;
    if parser.index != parser.tokens.len() {
        return None;
    }
    Some(expr)
}

#[derive(Clone)]
enum Token {
    Number(f32),
    Identifier(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LeftParen,
    RightParen,
    Comma,
    Dot,
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_EXPR_CHARS {
        return None;
    }
    let mut tokens = Vec::new();
    let mut index = 0_usize;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if tokens.len() >= MAX_TOKENS {
            return None;
        }
        if character.is_ascii_digit()
            || (character == '.' && chars.get(index + 1).is_some_and(char::is_ascii_digit))
        {
            let start = index;
            let mut seen_dot = false;
            while index < chars.len() {
                let current = chars[index];
                if current.is_ascii_digit() {
                    index += 1;
                } else if current == '.' && !seen_dot {
                    seen_dot = true;
                    index += 1;
                } else {
                    break;
                }
            }
            let number: String = chars[start..index].iter().collect();
            let value = number.parse::<f32>().ok()?;
            if !value.is_finite() {
                return None;
            }
            tokens.push(Token::Number(value));
            continue;
        }
        if character.is_ascii_alphabetic() || character == '_' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric() || chars[index] == '_')
            {
                index += 1;
            }
            let name: String = chars[start..index].iter().collect();
            tokens.push(Token::Identifier(name));
            continue;
        }
        let token = match character {
            '+' => Token::Plus,
            '-' => Token::Minus,
            '*' => Token::Star,
            '/' => Token::Slash,
            '%' => Token::Percent,
            '(' => Token::LeftParen,
            ')' => Token::RightParen,
            ',' => Token::Comma,
            '.' => Token::Dot,
            _ => return None,
        };
        tokens.push(token);
        index += 1;
    }
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn parse_add(&mut self, depth: u32) -> Option<Expr> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut left = self.parse_mul(depth)?;
        while let Some(token) = self.peek() {
            let op = match token {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Subtract,
                _ => break,
            };
            self.index += 1;
            let right = self.parse_mul(depth)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn parse_mul(&mut self, depth: u32) -> Option<Expr> {
        let mut left = self.parse_unary(depth)?;
        while let Some(token) = self.peek() {
            let op = match token {
                Token::Star => BinaryOp::Multiply,
                Token::Slash => BinaryOp::Divide,
                Token::Percent => BinaryOp::Remainder,
                _ => break,
            };
            self.index += 1;
            let right = self.parse_unary(depth)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn parse_unary(&mut self, depth: u32) -> Option<Expr> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            Token::Minus => {
                self.index += 1;
                let value = self.parse_unary(depth + 1)?;
                Some(Expr::Negate(Box::new(value)))
            }
            Token::Plus => {
                self.index += 1;
                self.parse_unary(depth + 1)
            }
            _ => self.parse_postfix(depth),
        }
    }

    fn parse_postfix(&mut self, depth: u32) -> Option<Expr> {
        let mut expr = self.parse_primary(depth)?;
        while matches!(self.peek(), Some(Token::Dot)) {
            self.index += 1;
            let Some(Token::Identifier(component)) = self.peek().cloned() else {
                return None;
            };
            self.index += 1;
            let component_index = component_index(&component)?;
            expr = Expr::Member(Box::new(expr), component_index);
        }
        Some(expr)
    }

    fn parse_primary(&mut self, depth: u32) -> Option<Expr> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()?.clone() {
            Token::Number(value) => {
                self.index += 1;
                Some(Expr::Number(value))
            }
            Token::Identifier(name) => {
                self.index += 1;
                if matches!(self.peek(), Some(Token::LeftParen)) {
                    self.index += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RightParen)) {
                        loop {
                            args.push(self.parse_add(depth + 1)?);
                            match self.peek() {
                                Some(Token::Comma) => self.index += 1,
                                Some(Token::RightParen) => break,
                                _ => return None,
                            }
                        }
                    }
                    if !matches!(self.peek(), Some(Token::RightParen)) {
                        return None;
                    }
                    self.index += 1;
                    Some(Expr::Call(name, args))
                } else {
                    Some(Expr::Variable(name))
                }
            }
            Token::LeftParen => {
                self.index += 1;
                let expr = self.parse_add(depth + 1)?;
                if !matches!(self.peek(), Some(Token::RightParen)) {
                    return None;
                }
                self.index += 1;
                Some(expr)
            }
            _ => None,
        }
    }
}

fn component_index(name: &str) -> Option<usize> {
    let character = name.chars().next()?;
    if name.chars().count() != 1 {
        return None;
    }
    match character {
        'x' | 'r' => Some(0),
        'y' | 'g' => Some(1),
        'z' | 'b' => Some(2),
        'w' | 'a' => Some(3),
        _ => None,
    }
}

struct EvalContext<'a> {
    uv: [f32; 2],
    local: [f32; 2],
    size: [f32; 2],
    params: &'a [(String, f32)],
    steps: u32,
}

fn eval(expr: &Expr, context: &mut EvalContext<'_>, depth: u32) -> Option<Value> {
    if depth > MAX_DEPTH || context.steps == 0 {
        return None;
    }
    context.steps -= 1;
    match expr {
        Expr::Number(value) => Some(Value::scalar(*value)),
        Expr::Variable(name) => match name.as_str() {
            "u" | "uv" => Some(Value::pair(context.uv)),
            "p" | "pos" | "position" => Some(Value::pair(context.local)),
            "size" | "resolution" => Some(Value::pair(context.size)),
            "pi" => Some(Value::scalar(PI)),
            "x" => Some(Value::scalar(context.local[0])),
            "y" => Some(Value::scalar(context.local[1])),
            _ => {
                let value = context
                    .params
                    .iter()
                    .find(|(param_name, _)| param_name == name)
                    .map(|(_, value)| *value)?;
                Some(Value::scalar(value))
            }
        },
        Expr::Negate(inner) => {
            let value = eval(inner, context, depth + 1)?;
            let mut data = value.data;
            for slot in &mut data[..value.len()] {
                *slot = -*slot;
                if !slot.is_finite() {
                    return None;
                }
            }
            Some(Value {
                data,
                len: value.len,
            })
        }
        Expr::Binary(op, left, right) => {
            let left = eval(left, context, depth + 1)?;
            let right = eval(right, context, depth + 1)?;
            apply_binary(*op, left, right)
        }
        Expr::Member(base, index) => {
            let value = eval(base, context, depth + 1)?;
            Some(Value::scalar(value.component(*index)?))
        }
        Expr::Call(name, args) => {
            let mut values = Vec::with_capacity(args.len());
            for arg in args {
                values.push(eval(arg, context, depth + 1)?);
            }
            apply_call(name, &values)
        }
    }
}

fn apply_binary(op: BinaryOp, left: Value, right: Value) -> Option<Value> {
    let len = common_len(&[left, right])?;
    let mut data = [0.0_f32; 4];
    for (index, slot) in data.iter_mut().enumerate().take(usize::from(len)) {
        let a = pick(left, index, len)?;
        let b = pick(right, index, len)?;
        let value = match op {
            BinaryOp::Add => a + b,
            BinaryOp::Subtract => a - b,
            BinaryOp::Multiply => a * b,
            BinaryOp::Divide => a / b,
            BinaryOp::Remainder => a % b,
        };
        if !value.is_finite() {
            return None;
        }
        *slot = value;
    }
    Some(Value { data, len })
}

fn common_len(values: &[Value]) -> Option<u8> {
    let mut len = 1_u8;
    for value in values {
        if value.len == 1 {
            continue;
        }
        if len == 1 {
            len = value.len;
        } else if len != value.len {
            return None;
        }
    }
    Some(len)
}

fn pick(value: Value, index: usize, target_len: u8) -> Option<f32> {
    if value.len == 1 {
        Some(value.data[0])
    } else if value.len == target_len {
        value.component(index)
    } else {
        None
    }
}

fn apply_unary(args: &[Value], map: impl Fn(f32) -> f32) -> Option<Value> {
    if args.len() != 1 {
        return None;
    }
    let value = args[0];
    let mut data = value.data;
    for slot in &mut data[..value.len()] {
        let mapped = map(*slot);
        if !mapped.is_finite() {
            return None;
        }
        *slot = mapped;
    }
    Some(Value {
        data,
        len: value.len,
    })
}

fn apply_call(name: &str, args: &[Value]) -> Option<Value> {
    match name {
        "vec2" => construct(2, args),
        "vec3" => construct(3, args),
        "vec4" => construct(4, args),
        "float" => args
            .first()
            .and_then(|value| value.component(0))
            .map(Value::scalar),
        "sin" => apply_unary(args, f32::sin),
        "cos" => apply_unary(args, f32::cos),
        "abs" => apply_unary(args, f32::abs),
        "fract" => apply_unary(args, |value| value - value.floor()),
        "floor" => apply_unary(args, f32::floor),
        "sqrt" => apply_unary(args, f32::sqrt),
        "length" => {
            if args.len() != 1 {
                return None;
            }
            let value = args[0];
            let mut sum = 0.0_f32;
            for component in &value.data[..value.len()] {
                sum += component * component;
            }
            let length = sum.sqrt();
            if !length.is_finite() {
                return None;
            }
            Some(Value::scalar(length))
        }
        "dot" => {
            if args.len() != 2 {
                return None;
            }
            let len = common_len(args)?;
            let mut sum = 0.0_f32;
            for index in 0..usize::from(len) {
                sum += pick(args[0], index, len)? * pick(args[1], index, len)?;
            }
            if !sum.is_finite() {
                return None;
            }
            Some(Value::scalar(sum))
        }
        "mix" | "clamp" | "smoothstep" | "min" | "max" | "pow" | "mod" | "step" => {
            apply_ternary_or_pair(name, args)
        }
        _ => None,
    }
}

fn apply_ternary_or_pair(name: &str, args: &[Value]) -> Option<Value> {
    let expected = match name {
        "min" | "max" | "pow" | "mod" | "step" => 2,
        "mix" | "clamp" | "smoothstep" => 3,
        _ => return None,
    };
    if args.len() != expected {
        return None;
    }
    let len = common_len(args)?;
    let mut data = [0.0_f32; 4];
    for (index, slot) in data.iter_mut().enumerate().take(usize::from(len)) {
        let values: Vec<f32> = args
            .iter()
            .map(|value| pick(*value, index, len))
            .collect::<Option<Vec<_>>>()?;
        let value = match name {
            "min" => values[0].min(values[1]),
            "max" => values[0].max(values[1]),
            "pow" => values[0].powf(values[1]),
            "mod" => {
                if values[1] == 0.0 {
                    return None;
                }
                values[0] - values[1] * (values[0] / values[1]).floor()
            }
            "step" => {
                if values[1] < values[0] {
                    0.0
                } else {
                    1.0
                }
            }
            "mix" => values[0] + (values[1] - values[0]) * values[2],
            "clamp" => values[0].clamp(values[1], values[2]),
            "smoothstep" => {
                let low = values[0];
                let high = values[1];
                let x = values[2];
                let t = if (high - low).abs() <= f32::EPSILON {
                    if x < low { 0.0 } else { 1.0 }
                } else {
                    ((x - low) / (high - low)).clamp(0.0, 1.0)
                };
                t * t * (3.0 - 2.0 * t)
            }
            _ => return None,
        };
        if !value.is_finite() {
            return None;
        }
        *slot = value;
    }
    Some(Value { data, len })
}

fn construct(target: usize, args: &[Value]) -> Option<Value> {
    if args.is_empty() {
        return None;
    }
    if args.len() == 1 && args[0].len == 1 {
        let value = args[0].data[0];
        let mut data = [value; 4];
        for slot in data.iter_mut().skip(target) {
            *slot = 0.0;
        }
        return Some(Value {
            data,
            len: u8::try_from(target).ok()?,
        });
    }
    let mut components = Vec::new();
    for arg in args {
        components.extend_from_slice(&arg.data[..arg.len()]);
    }
    if components.len() < target {
        return None;
    }
    Value::from_components(&components[..target])
}

fn value_to_color(value: Value) -> Option<Color> {
    let channel = |value: f32| {
        if value.is_finite() {
            Some(value.clamp(0.0, 1.0))
        } else {
            None
        }
    };
    match value.len {
        1 => {
            let value = channel(value.data[0])?;
            Some(Color::new(value, value, value, 1.0))
        }
        2 => Some(Color::new(
            channel(value.data[0])?,
            channel(value.data[1])?,
            0.0,
            1.0,
        )),
        3 => Some(Color::new(
            channel(value.data[0])?,
            channel(value.data[1])?,
            channel(value.data[2])?,
            1.0,
        )),
        4 => Some(Color::new(
            channel(value.data[0])?,
            channel(value.data[1])?,
            channel(value.data[2])?,
            channel(value.data[3])?,
        )),
        _ => None,
    }
}
