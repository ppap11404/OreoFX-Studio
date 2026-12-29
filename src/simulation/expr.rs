// SPDX-License-Identifier: GPL-3.0-only
//! The tokenizer deliberately knows nothing about system commands, memory or
//! shaders. All operands are typed before bytecode emission, including both
//! sides of every conditional and all expanded module calls.
use super::{
    compiler::{Env, Ty},
    vm::{Code, Inst, MAX_INSTRUCTIONS, MAX_VALUE, STACK},
    *,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Token<'s> {
    Number(f32),
    Name(&'s str),
    Op(&'s str),
    Eof,
}
fn lex(s: &str) -> Res<Vec<Token<'_>>> {
    if !s.is_ascii() || s.is_empty() || s.len() > 512 {
        return Err("Expected a 1..512 byte ASCII expression".into());
    }
    let mut tokens = vec![];
    let mut i = 0;
    let b = s.as_bytes();
    while i < b.len() {
        if tokens.len() >= 128 {
            return Err("Expression exceeds 128 tokens".into());
        }
        let begin = i;
        let ch = b[i];
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let tok = if ch.is_ascii_digit() || ch == b'.' {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1
            }
            if b.get(i) == Some(&b'.') {
                i += 1;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1
                }
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                i += 1;
                if matches!(b.get(i), Some(b'+' | b'-')) {
                    i += 1
                }
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1
                }
            }
            Token::Number(
                s[begin..i]
                    .parse::<f32>()
                    .map_err(|_| format!("Invalid number at byte {begin}"))?,
            )
        } else if ch.is_ascii_alphabetic() || ch == b'_' {
            i += 1;
            while b
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
            {
                i += 1
            }
            Token::Name(&s[begin..i])
        } else {
            if matches!(
                s.get(i..i + 2),
                Some("&&" | "||" | "==" | "!=" | ">=" | "<=")
            ) {
                i += 2;
            } else if b"()+-*/%^<>,!".contains(&ch) {
                i += 1;
            } else {
                return Err(format!("Unexpected character at byte {i}"));
            }
            Token::Op(&s[begin..i])
        };
        tokens.push(tok)
    }
    tokens.push(Token::Eof);
    Ok(tokens)
}

#[derive(Debug)]
enum Expr<'a> {
    Num(f32),
    Id(&'a str),
    Call(&'a str, Vec<Expr<'a>>),
}
fn prec(op: &str) -> Option<(u8, u8)> {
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
    pos: usize,
}
impl<'s> Parser<'s> {
    fn at(&self) -> Token<'s> {
        self.tokens[self.pos]
    }
    fn take(&mut self, s: &str) -> bool {
        if self.at() == Token::Op(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn parse(&mut self, lower: u8, depth: u8) -> Res<Expr<'s>> {
        if depth > 24 {
            return Err("Expression nesting exceeds 24".into());
        }
        let token = self.at();
        self.pos += 1;
        let mut lhs = match token {
            Token::Number(n) => Expr::Num(n),
            Token::Name(id) if self.take("(") => {
                let mut args = vec![];
                if !self.take(")") {
                    loop {
                        if args.len() == 4 {
                            return Err(format!("{id} accepts at most four arguments"));
                        }
                        args.push(self.parse(0, depth + 1)?);
                        if self.take(")") {
                            break;
                        }
                        if !self.take(",") {
                            return Err(format!("Expected ',' or ')' in {id}"));
                        }
                    }
                }
                Expr::Call(id, args)
            }
            Token::Name(name) => Expr::Id(name),
            Token::Op("(") => {
                let x = self.parse(0, depth + 1)?;
                if !self.take(")") {
                    return Err("Missing ')'".into());
                }
                x
            }
            Token::Op(unary @ ("+" | "-" | "!")) => {
                let arg = self.parse(13, depth + 1)?;
                match unary {
                    "+" => arg,
                    "-" => Expr::Call("neg", vec![arg]),
                    _ => Expr::Call("!", vec![arg]),
                }
            }
            _ => return Err(format!("Expected a value at token {}", self.pos)),
        };
        while let Token::Op(op) = self.at() {
            let Some((l, r)) = prec(op) else { break };
            if l < lower {
                break;
            }
            self.pos += 1;
            lhs = Expr::Call(op, vec![lhs, self.parse(r, depth + 1)?]);
        }
        Ok(lhs)
    }
}

fn scalar(t: Ty, msg: &str) -> Res<()> {
    if t.width() == 1 {
        Ok(())
    } else {
        Err(format!("{msg} needs a scalar, got {t:?}"))
    }
}
fn combined(types: &[Ty], name: &str) -> Res<Ty> {
    let mut width = 1;
    for &t in types {
        if t == Ty::Bool {
            return Err(format!("{name} needs numbers, got bool"));
        }
        if t.width() > 1 {
            if width > 1 && t.width() != width {
                return Err(format!("{name} vector dimensions must match"));
            }
            width = t.width()
        }
    }
    Ok(Ty::vector(width))
}

pub(super) struct Writer<'a> {
    pub env: &'a Env,
    pub code: Vec<Inst>,
    depth: usize,
    salt: u32,
}
impl<'a> Writer<'a> {
    pub fn new(env: &'a Env, salt: u32) -> Self {
        Self {
            env,
            code: vec![],
            depth: 0,
            salt,
        }
    }
    fn emit(&mut self, op: Code, args: usize, b: u32, c: u32, d: u32) -> Res<()> {
        if self.code.len() >= MAX_INSTRUCTIONS {
            return Err("Expanded stage exceeds 512 bytecodes".into());
        }
        self.depth = self
            .depth
            .checked_sub(args)
            .ok_or("Compiler stack underflow")?
            + 1;
        if self.depth > STACK {
            return Err("Expression exceeds 16 temporary registers".into());
        }
        self.code.push([op as u32, b, c, d]);
        Ok(())
    }
    pub fn stmt(&mut self, op: Code, args: usize, b: u32, c: u32, d: u32) -> Res<()> {
        if self.depth != args {
            return Err("Invalid assignment".into());
        }
        if self.code.len() >= MAX_INSTRUCTIONS {
            return Err("Expanded stage exceeds 512 bytecodes".into());
        }
        self.code.push([op as u32, b, c, d]);
        self.depth = 0;
        Ok(())
    }
    pub fn condition(&mut self, v: &Value) -> Res<usize> {
        scalar(self.value(v)?, "when")?;
        let loc = self.code.len();
        self.stmt(Code::SkipUnless, 1, 0, 0, 0)?;
        Ok(loc)
    }
    pub fn load(&mut self, name: &str) -> Res<Ty> {
        let target = self.env.resolve(name, false)?;
        self.emit(
            Code::Load,
            0,
            target.slot as u32,
            target.lanes,
            target.ty.width(),
        )?;
        Ok(target.ty)
    }
    pub fn literal(&mut self, x: f32) -> Res<Ty> {
        if !x.is_finite() || x.abs() > MAX_VALUE {
            return Err("Number outside ±10,000,000".into());
        }
        self.emit(Code::Const, 0, x.to_bits(), 0, 0)?;
        Ok(Ty::Scalar)
    }
    pub fn field(&mut self, slot: usize, t: Ty) -> Res<Ty> {
        self.emit(
            Code::Load,
            0,
            slot as u32,
            if t.width() == 1 { 0 } else { 0xe4 },
            t.width(),
        )?;
        Ok(t)
    }
    pub fn apply(&mut self, op: Code, l: Ty, r: Ty) -> Res<Ty> {
        let result = combined(&[l, r], "assignment")?;
        self.emit(op, 2, 0, 0, 0)?;
        Ok(result)
    }
    pub fn store(&mut self, name: &str, ty: Ty) -> Res<()> {
        let slot = self.env.resolve(name, true)?;
        if slot.ty.width() != ty.width() && ty.width() != 1 {
            return Err(format!("Cannot assign {ty:?} to {name} ({:?})", slot.ty));
        }
        if (slot.ty == Ty::Bool) != (ty == Ty::Bool) {
            return Err(format!("Bool/number mismatch for {name}"));
        }
        if slot.ty == Ty::Int {
            self.emit(Code::Round, 1, 0, 0, 0)?;
        }
        self.stmt(
            Code::Store,
            1,
            slot.slot as u32,
            slot.lanes & 3,
            slot.ty.width(),
        )
    }
    pub fn value(&mut self, v: &Value) -> Res<Ty> {
        match v {
            Value::Number(n) => self.literal(n.as_f64().ok_or("Bad number")? as f32),
            Value::Bool(b) => {
                self.literal(*b as u8 as f32)?;
                Ok(Ty::Bool)
            }
            Value::String(src) => {
                let mut p = Parser {
                    tokens: lex(src)?,
                    pos: 0,
                };
                let tree = p.parse(0, 0)?;
                if p.at() != Token::Eof {
                    return Err(format!("Unexpected token {}", p.pos + 1));
                }
                self.node(&tree, 0)
            }
            Value::Array(list) if (2..=4).contains(&list.len()) => {
                for x in list {
                    if x.is_array() || x.is_object() {
                        return Err("Vectors require scalar components".into());
                    }
                    let t = self.value(x)?;
                    if t.width() != 1 || t == Ty::Bool {
                        return Err("Vector components must be numeric scalars".into());
                    }
                }
                let width = list.len() as u32;
                self.emit(Code::Pack, list.len(), width, 0, 0)?;
                Ok(Ty::vector(width))
            }
            _ => Err("Expected a number, bool, vector or expression".into()),
        }
    }
    fn node(&mut self, e: &Expr<'_>, depth: usize) -> Res<Ty> {
        if depth > 24 {
            return Err("Expression tree exceeds 24 levels".into());
        }
        match e {
            Expr::Num(n) => self.literal(*n),
            Expr::Id("true") => {
                self.literal(1.)?;
                Ok(Ty::Bool)
            }
            Expr::Id("false") => {
                self.literal(0.)?;
                Ok(Ty::Bool)
            }
            Expr::Id("pi") => self.literal(std::f32::consts::PI),
            Expr::Id("tau") => self.literal(std::f32::consts::TAU),
            Expr::Id("speed") => {
                self.load("velocity")?;
                self.emit(Code::Length, 1, 3, 0, 0)?;
                Ok(Ty::Scalar)
            }
            Expr::Id(name) => self.load(name),
            Expr::Call(name, args) => self.call(name, args, depth + 1),
        }
    }
    fn call(&mut self, name: &str, args: &[Expr<'_>], depth: usize) -> Res<Ty> {
        use Code::*;
        let n = args.len();
        let mut types = Vec::new();
        for a in args {
            types.push(self.node(a, depth)?);
        }
        let arity = |want| {
            if want == n {
                Ok(())
            } else {
                Err(format!("{name} expects {want} arguments, got {n}"))
            }
        };
        if let "vec2" | "vec3" | "vec4" = name {
            let width = (name.as_bytes()[3] - b'0') as usize;
            arity(width)?;
            for t in &types {
                scalar(*t, name)?;
                if *t == Ty::Bool {
                    return Err("Vectors need numbers".into());
                }
            }
            self.emit(Pack, n, width as u32, 0, 0)?;
            return Ok(Ty::vector(width as u32));
        }
        if name == "rand" {
            if n > 2 || types.iter().any(|t| t.width() != 1 || *t == Ty::Bool) {
                return Err("rand(), rand(salt) or rand(min,max)".into());
            }
            if n != 1 {
                self.literal(0.)?;
            }
            let salt = vm::hash(self.salt.wrapping_add(self.code.len() as u32));
            self.emit(Rand, 1, salt, 0, 0)?;
            if n == 2 {
                self.emit(Mix, 3, 0, 0, 0)?;
            }
            return Ok(Ty::Scalar);
        }
        let op = match name {
            "neg" => Neg,
            "!" => Not,
            "abs" => Abs,
            "sqrt" => Sqrt,
            "floor" => Floor,
            "ceil" => Ceil,
            "round" => Round,
            "fract" => Fract,
            "exp" => Exp,
            "log" => Log,
            "sign" => Sign,
            "sin" => Sin,
            "cos" => Cos,
            "saturate" => Sat,
            "length" => Length,
            "normalize" => Norm,
            "noise" => Noise,
            "+" => Add,
            "-" => Sub,
            "*" => Mul,
            "/" => Div,
            "%" => Mod,
            "^" | "pow" => Pow,
            "min" => Min,
            "max" => Max,
            "==" => Eq,
            "!=" => Ne,
            "<" => Lt,
            "<=" => Le,
            ">" => Gt,
            ">=" => Ge,
            "&&" => And,
            "||" => Or,
            "step" => Step,
            "atan2" => Atan2,
            "dot" => Dot,
            "cross" => Cross,
            "clamp" => Clamp,
            "mix" => Mix,
            "smoothstep" => Smooth,
            "if" | "select" => Select,
            _ => return Err(format!("Unknown function {name}")),
        };
        arity(if (op as u32) < Add as u32 {
            1
        } else if (op as u32) < Clamp as u32 {
            2
        } else {
            3
        })?;
        let ty = match op {
            Eq | Ne | Lt | Le | Gt | Ge | And | Or | Not => {
                for t in &types {
                    scalar(*t, name)?;
                }
                Ty::Bool
            }
            Dot | Length | Noise => {
                if op == Dot && types[0].width() != types[1].width() {
                    return Err("dot dimensions differ".into());
                }
                combined(&types, name)?;
                Ty::Scalar
            }
            Cross => {
                if types.iter().any(|t| t.width() != 3) {
                    return Err("cross requires two vec3 values".into());
                }
                Ty::V3
            }
            Select => {
                scalar(types[0], name)?;
                if types[1] == Ty::Bool && types[2] == Ty::Bool {
                    Ty::Bool
                } else {
                    combined(&types[1..], name)?
                }
            }
            _ => combined(&types, name)?,
        };
        self.emit(
            op,
            n,
            types[0].width(),
            if op == Noise { self.salt } else { 0 },
            0,
        )?;
        Ok(ty)
    }
}
