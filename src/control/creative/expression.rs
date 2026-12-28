// SPDX-License-Identifier: GPL-3.0-only
//! Numeric expressions for the FX recipe compiler. The AST is local to a
//! single request. No source strings or user expressions reach the renderer.
use super::Res;
use std::collections::HashMap;

pub(super) type Scope = HashMap<String, f64>;
pub(super) const BUDGET: usize = 4_000_000;
const TOKEN_LIMIT: usize = 128;
const DEPTH: usize = 24;
const MAX_ABS: f64 = 100_000_000.;

pub(super) fn number(n: f64) -> Res<f64> {
    if !n.is_finite() || n.abs() > MAX_ABS {
        Err("Non-finite number or magnitude above 1e8".into())
    } else {
        Ok(n)
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Token<'s> {
    N(f64),
    Name(&'s str),
    Op(&'s str),
    End,
}

fn scan(s: &str) -> Res<Vec<Token<'_>>> {
    if s.is_empty() || s.len() > 512 || !s.is_ascii() {
        return Err("Expressions must use 1..512 ASCII bytes".into());
    }
    let mut tokens = Vec::new();
    let bytes = s.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let begin = at;
        let ch = bytes[at];
        if ch.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if tokens.len() >= TOKEN_LIMIT {
            return Err("Expression exceeds 128 tokens".into());
        }
        let token = if ch.is_ascii_digit() || ch == b'.' {
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            if bytes.get(at) == Some(&b'.') {
                at += 1;
                while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
            }
            if matches!(bytes.get(at), Some(b'e' | b'E')) {
                at += 1;
                if matches!(bytes.get(at), Some(b'+' | b'-')) {
                    at += 1;
                }
                while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
            }
            Token::N(number(
                s[begin..at]
                    .parse()
                    .map_err(|_| format!("Invalid number near byte {begin}"))?,
            )?)
        } else if ch.is_ascii_alphabetic() || ch == b'_' {
            at += 1;
            while bytes
                .get(at)
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
            {
                at += 1;
            }
            Token::Name(&s[begin..at])
        } else {
            if matches!(
                s.get(at..at + 2),
                Some("<=" | ">=" | "!=" | "==" | "&&" | "||")
            ) {
                at += 2;
            } else if b"()+-*/%,^<>!".contains(&ch) {
                at += 1;
            } else {
                return Err(format!("Unexpected character near byte {at}"));
            }
            Token::Op(&s[begin..at])
        };
        tokens.push(token);
    }
    tokens.push(Token::End);
    Ok(tokens)
}

#[derive(Debug)]
enum Expr {
    N(f64),
    Var(String),
    Call(String, Vec<Expr>),
}

fn infix(op: &str) -> Option<(u8, u8)> {
    Some(match op {
        "||" => (1, 2),
        "&&" => (3, 4),
        "==" | "!=" => (5, 6),
        "<" | "<=" | ">" | ">=" => (7, 8),
        "+" | "-" => (9, 10),
        "*" | "/" | "%" => (11, 12),
        "^" => (15, 15),
        _ => return None,
    })
}

struct Parser<'s> {
    tokens: Vec<Token<'s>>,
    at: usize,
}
impl<'s> Parser<'s> {
    fn peek(&self) -> Token<'s> {
        self.tokens[self.at]
    }
    fn take(&mut self, s: &str) -> bool {
        if self.peek() == Token::Op(s) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expression(&mut self, min: u8, depth: usize) -> Res<Expr> {
        if depth > DEPTH {
            return Err("Expression nesting exceeds 24".into());
        }
        let token = self.peek();
        self.at += 1;
        let mut lhs = match token {
            Token::N(n) => Expr::N(n),
            Token::Op("(") => {
                let node = self.expression(0, depth + 1)?;
                if !self.take(")") {
                    return Err("Expected ')'".into());
                }
                node
            }
            Token::Op(unary @ ("+" | "-" | "!")) => {
                Expr::Call(format!("u{unary}"), vec![self.expression(13, depth + 1)?])
            }
            Token::Name(name) if self.take("(") => {
                let mut args = Vec::new();
                if !self.take(")") {
                    loop {
                        if args.len() >= 6 {
                            return Err("Functions accept at most six arguments".into());
                        }
                        args.push(self.expression(0, depth + 1)?);
                        if self.take(")") {
                            break;
                        }
                        if !self.take(",") {
                            return Err("Expected ',' or ')'".into());
                        }
                    }
                }
                let valid = match name {
                    "rand" => matches!(args.len(), 0 | 2),
                    "abs" | "floor" | "ceil" | "round" | "fract" | "sqrt" | "sin" | "cos"
                    | "sind" | "cosd" | "exp" | "log" | "sign" | "noise" | "deg" | "rad" => {
                        args.len() == 1
                    }
                    "min" | "max" | "pow" | "atan2" | "step" => args.len() == 2,
                    "clamp" | "mix" | "smoothstep" | "if" | "length" | "smin" => args.len() == 3,
                    "sphere" => args.len() == 4,
                    "torus" | "bezier" => args.len() == 5,
                    "box" => args.len() == 6,
                    _ => return Err(format!("Unknown function {name}")),
                };
                if !valid {
                    return Err(format!("Incorrect argument count for {name}"));
                }
                Expr::Call(name.into(), args)
            }
            Token::Name(name) => Expr::Var(name.into()),
            _ => {
                return Err(format!(
                    "Expected a number or variable at token {}",
                    self.at
                ));
            }
        };
        while let Token::Op(op) = self.peek() {
            let Some((left, right)) = infix(op) else {
                break;
            };
            if left < min {
                break;
            }
            self.at += 1;
            let rhs = self.expression(right, depth + 1)?;
            lhs = Expr::Call(op.into(), vec![lhs, rhs]);
        }
        Ok(lhs)
    }
}

fn compile(src: &str) -> Res<Expr> {
    let mut p = Parser {
        tokens: scan(src)?,
        at: 0,
    };
    let node = p.expression(0, 0)?;
    if p.peek() != Token::End {
        return Err(format!("Unexpected token {}", p.at + 1));
    }
    Ok(node)
}

pub(super) fn syntax(src: &str) -> Res<()> {
    compile(src).map(|_| ())
}

struct Eval {
    budget: usize,
    seed: u32,
    index: u32,
}
fn bit(b: bool) -> f64 {
    if b { 1. } else { 0. }
}
// Counter-based integer mixing keeps the stream stable across platforms.
// Noise uses a coordinate, so evaluating it never advances rand().
fn unit(seed: u32, n: u32) -> f64 {
    let mut x = seed ^ n.wrapping_mul(0x9e37_79b9);
    x = x.wrapping_add(0x85eb_ca6b);
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846c_a68b);
    f64::from(x ^ (x >> 16)) / 4294967296.
}

fn smooth(t: f64) -> f64 {
    t * t * (3. - 2. * t)
}
impl Eval {
    fn eval(&mut self, node: &Expr, vars: &Scope, depth: usize) -> Res<f64> {
        if depth > DEPTH {
            return Err("Expression AST exceeds depth 24".into());
        }
        self.budget = self
            .budget
            .checked_sub(1)
            .ok_or("Exceeded 4M expression steps")?;
        let (op, args) = match node {
            Expr::N(n) => return Ok(*n),
            Expr::Var(s) => {
                return vars
                    .get(s)
                    .copied()
                    .ok_or_else(|| format!("Unknown variable {s}"));
            }
            Expr::Call(op, args) => (op.as_str(), args),
        };
        let a = if args.is_empty() {
            0.
        } else {
            self.eval(&args[0], vars, depth + 1)?
        };
        if op == "if" {
            return self.eval(&args[if a != 0. { 1 } else { 2 }], vars, depth + 1);
        }
        if op == "&&" && a == 0. {
            return Ok(0.);
        }
        if op == "||" && a != 0. {
            return Ok(1.);
        }
        let b = if args.len() > 1 {
            self.eval(&args[1], vars, depth + 1)?
        } else {
            0.
        };
        let c = if args.len() > 2 {
            self.eval(&args[2], vars, depth + 1)?
        } else {
            0.
        };
        number(match op {
            "u-" => -a,
            "u+" => a,
            "u!" => bit(a == 0.),
            "+" => a + b,
            "-" => a - b,
            "*" => a * b,
            "/" | "%" if b == 0. => return Err("Division or remainder by zero".into()),
            "/" => a / b,
            "%" => a % b,
            "^" | "pow" if a == 0. && b <= 0. => {
                return Err("Zero requires a positive exponent".into());
            }
            "^" | "pow" if a < 0. && b.fract() != 0. => {
                return Err("Negative base requires an integer exponent".into());
            }
            "^" | "pow" => a.powf(b),
            "bezier" => {
                let d = self.eval(&args[3], vars, depth + 1)?;
                let e = self.eval(&args[4], vars, depth + 1)?;
                let u = 1. - a;
                u * u * u * b + 3. * u * u * a * c + 3. * u * a * a * d + a * a * a * e
            }
            "length" => a.hypot(b).hypot(c),
            "sphere" | "torus" | "box" => {
                let mut sizes = [0.; 3];
                for (i, arg) in args[3..].iter().enumerate() {
                    let v = self.eval(arg, vars, depth + 1)?;
                    if v < 0. {
                        return Err("Shape dimensions must be nonnegative".into());
                    }
                    sizes[i] = v;
                }
                let [d, e, f] = sizes;
                match op {
                    "sphere" => a.hypot(b).hypot(c) - d,
                    "torus" => (a.hypot(c) - d).hypot(b) - e,
                    _ => {
                        let (x, y, z) = (a.abs() - d, b.abs() - e, c.abs() - f);
                        x.max(0.).hypot(y.max(0.)).hypot(z.max(0.)) + x.max(y).max(z).min(0.)
                    }
                }
            }
            "smin" if c > 0. => {
                let h = (0.5 + 0.5 * (b - a) / c).clamp(0., 1.);
                b + (a - b) * h - c * h * (1. - h)
            }
            "smin" => return Err("smin(a,b,k) requires k > 0".into()),
            "==" => bit(a == b),
            "!=" => bit(a != b),
            "<" => bit(a < b),
            "<=" => bit(a <= b),
            ">" => bit(a > b),
            ">=" => bit(a >= b),
            "&&" | "||" => bit(b != 0.),
            "min" => a.min(b),
            "max" => a.max(b),
            "sqrt" => a.sqrt(),
            "abs" => a.abs(),
            "floor" => a.floor(),
            "ceil" => a.ceil(),
            "round" => a.round(),
            "sign" => {
                if a == 0. {
                    0.
                } else {
                    a.signum()
                }
            }
            "fract" => a - a.floor(),
            "sin" => a.sin(),
            "cos" => a.cos(),
            "sind" => a.to_radians().sin(),
            "cosd" => a.to_radians().cos(),
            "atan2" => a.atan2(b),
            "deg" => a.to_degrees(),
            "rad" => a.to_radians(),
            "exp" => a.exp(),
            "log" => a.ln(),
            "mix" => a + (b - a) * c,
            "clamp" if b <= c => a.clamp(b, c),
            "clamp" => return Err("clamp(value, min, max) requires min <= max".into()),
            "step" => bit(b >= a),
            "smoothstep" if a < b => smooth(((c - a) / (b - a)).clamp(0., 1.)),
            "smoothstep" => return Err("smoothstep(low, high, value) requires low < high".into()),
            "rand" => {
                let x = unit(self.seed, self.index);
                self.index = self.index.wrapping_add(1);
                if args.is_empty() { x } else { a + (b - a) * x }
            }
            "noise" => {
                let i = a.floor() as i32 as u32;
                let x = unit(self.seed, i);
                x + (unit(self.seed, i.wrapping_add(1)) - x) * smooth(a - a.floor())
            }
            _ => return Err("Unsupported operator".into()),
        })
    }
}
pub(super) struct Engine {
    cache: HashMap<String, Expr>,
    state: Eval,
}
impl Engine {
    pub(super) fn new(seed: u32) -> Self {
        Self {
            cache: HashMap::new(),
            state: Eval {
                budget: BUDGET,
                seed,
                index: 0,
            },
        }
    }
    pub(super) fn used(&self) -> usize {
        BUDGET - self.state.budget
    }
    pub(super) fn eval(&mut self, src: &str, scope: &Scope) -> Res<f64> {
        if !self.cache.contains_key(src) {
            self.cache.insert(src.into(), compile(src)?);
        }
        self.state.eval(&self.cache[src], scope, 0)
    }
}
