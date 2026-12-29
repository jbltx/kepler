//! A small safe language for the numbers of an effect, such as `random(0.6, 1.2)` or
//! `size * (1 - ratio)`. Each expression gives one `f32`. It runs on the CPU, for the measured run,
//! and becomes WGSL for the graphics card.
//!
//! There are numbers, `+ - * /`, brackets, the attributes of a particle and these functions:
//! `random(a, b)` (only where a particle starts), `abs`, `sqrt`, `sin`, `cos`, `floor`, `fract`,
//! `min`, `max`, `pow`, `clamp(x, low, high)`, `mix(a, b, t)`, `smoothstep(edge0, edge1, x)` and
//! `curve(t, k0, k1, ...)`, which goes through the keys at equal steps of `t` from 0 to 1. There are
//! no loops and no other names, so an expression always ends and can't touch anything else.

use crate::Error;
use kepler_math::f32 as m;

/// An attribute of a particle, or the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Var {
    /// Seconds since it started.
    Age,
    /// Seconds it lives.
    Life,
    /// `age / life`, from 0 to 1.
    Ratio,
    /// Seconds since the effect started.
    Time,
    /// Its size from `init.size`, in metres.
    Size,
    /// Its speed in metres per second.
    Speed,
}

impl Var {
    const ALL: [Self; 6] = [
        Self::Age,
        Self::Life,
        Self::Ratio,
        Self::Time,
        Self::Size,
        Self::Speed,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Age => "age",
            Self::Life => "life",
            Self::Ratio => "ratio",
            Self::Time => "time",
            Self::Size => "size",
            Self::Speed => "speed",
        }
    }

    /// The generated shaders define each of these names before they use an expression.
    fn wgsl(self) -> &'static str {
        match self {
            Self::Age => "p.age",
            Self::Life => "p.life",
            Self::Ratio => "ratio",
            Self::Time => "time",
            Self::Size => "p.size",
            Self::Speed => "length(p.velocity)",
        }
    }
}

/// Where an expression runs, which says what it may read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// When a particle starts: only the time is known, and `random` may be used.
    Init,
    /// Each step, or each frame for the picture: everything but `random`.
    Each,
}

impl Context {
    fn allows(self, var: Var) -> bool {
        match self {
            Self::Init => var == Var::Time,
            Self::Each => true,
        }
    }

    fn names(self) -> String {
        let names: Vec<_> = Var::ALL
            .into_iter()
            .filter(|v| self.allows(*v))
            .map(Var::name)
            .collect();
        names.join(", ")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Func {
    Abs,
    Sqrt,
    Sin,
    Cos,
    Floor,
    Fract,
    Min,
    Max,
    Pow,
    Clamp,
    Mix,
    Smoothstep,
    Curve,
}

impl Func {
    const ALL: [(&'static str, Self, usize); 13] = [
        ("abs", Self::Abs, 1),
        ("sqrt", Self::Sqrt, 1),
        ("sin", Self::Sin, 1),
        ("cos", Self::Cos, 1),
        ("floor", Self::Floor, 1),
        ("fract", Self::Fract, 1),
        ("min", Self::Min, 2),
        ("max", Self::Max, 2),
        ("pow", Self::Pow, 2),
        ("clamp", Self::Clamp, 3),
        ("mix", Self::Mix, 3),
        ("smoothstep", Self::Smoothstep, 3),
        // The least: `t` and two keys.
        ("curve", Self::Curve, 3),
    ];
}

/// A parsed expression.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr(Node);

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f32),
    Var(Var),
    Neg(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
    Call(Func, Vec<Node>),
    /// `slot` keeps the numbers of each call apart.
    Random {
        slot: u32,
        low: Box<Node>,
        high: Box<Node>,
    },
}

/// What an expression reads when it runs on the CPU.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub age: f32,
    pub life: f32,
    pub time: f32,
    pub size: f32,
    pub speed: f32,
}

impl Inputs {
    /// As the shaders have it: a particle that lives for no time is at its end.
    #[must_use]
    pub fn ratio(&self) -> f32 {
        m::clamp(self.age / m::max(self.life, 1e-6), 0.0, 1.0)
    }
}

impl Expr {
    /// A number, for a field the document left out.
    #[must_use]
    pub fn number(value: f32) -> Self {
        Self(Node::Num(value))
    }

    /// Reads `text`, the value of `field`. `slots` counts the calls of `random` in the effect, so
    /// that each one draws numbers of its own.
    ///
    /// # Errors
    /// If it isn't an expression of this language, or reads what `context` doesn't know.
    pub fn parse(
        text: &str,
        field: &str,
        context: Context,
        slots: &mut u32,
    ) -> Result<Self, Error> {
        let mut parser = Parser {
            text,
            chars: text.char_indices().collect(),
            at: 0,
            field,
            context,
            slots,
            depth: 0,
            values: 0,
        };
        let node = parser.sum()?;
        parser.skip_space();
        if parser.at < parser.chars.len() {
            return Err(parser.fail(
                "expected an operator or the end",
                "put `+`, `-`, `*` or `/` between two values",
            ));
        }
        Ok(Self(node))
    }

    /// Its value. `random(slot)` gives a number from 0 to 1 for a call of `random`.
    pub fn eval(&self, inputs: &Inputs, random: &mut dyn FnMut(u32) -> f32) -> f32 {
        eval(&self.0, inputs, random)
    }

    /// The same as WGSL, for a function where `p`, `ratio` and `time` are defined, and `rand(slot)`
    /// if it calls `random`.
    #[must_use]
    pub fn wgsl(&self) -> String {
        wgsl(&self.0)
    }

    /// Whether it is this number and nothing else.
    #[must_use]
    pub fn is_number(&self, value: f32) -> bool {
        matches!(self.0, Node::Num(x) if x.to_bits() == value.to_bits())
    }
}

fn eval(node: &Node, inputs: &Inputs, random: &mut dyn FnMut(u32) -> f32) -> f32 {
    let mut go = |n: &Node| eval(n, inputs, random);
    match node {
        Node::Num(x) => *x,
        Node::Var(var) => match var {
            Var::Age => inputs.age,
            Var::Life => inputs.life,
            Var::Ratio => inputs.ratio(),
            Var::Time => inputs.time,
            Var::Size => inputs.size,
            Var::Speed => inputs.speed,
        },
        Node::Neg(a) => -go(a),
        Node::Bin(op, a, b) => {
            let (a, b) = (go(a), go(b));
            match op {
                Op::Add => a + b,
                Op::Sub => a - b,
                Op::Mul => a * b,
                Op::Div => a / b,
            }
        }
        Node::Random { slot, low, high } => {
            let (low, high) = (go(low), go(high));
            low + (high - low) * random(*slot)
        }
        Node::Call(func, args) => {
            let a: Vec<f32> = args.iter().map(go).collect();
            match func {
                Func::Abs => a[0].abs(),
                Func::Sqrt => m::sqrt(a[0]),
                Func::Sin => m::sin(a[0]),
                Func::Cos => m::cos(a[0]),
                Func::Floor => m::floor(a[0]),
                Func::Fract => a[0] - m::floor(a[0]),
                Func::Min => m::min(a[0], a[1]),
                Func::Max => m::max(a[0], a[1]),
                Func::Pow => m::pow(a[0], a[1]),
                Func::Clamp => m::min(m::max(a[0], a[1]), a[2]),
                Func::Mix => a[0] + (a[1] - a[0]) * a[2],
                Func::Smoothstep => {
                    let t = m::clamp((a[2] - a[0]) / (a[1] - a[0]), 0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                }
                Func::Curve => curve(a[0], &a[1..]),
            }
        }
    }
}

/// Through `keys` at equal steps of `t` from 0 to 1, straight between them.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // Few keys.
#[allow(clippy::cast_sign_loss)] // `x` is at least 0.
fn curve(t: f32, keys: &[f32]) -> f32 {
    let last = keys.len() - 1;
    let x = m::clamp(t, 0.0, 1.0) * last as f32;
    let i = (m::floor(x) as usize).min(last - 1);
    let f = x - i as f32;
    keys[i] + (keys[i + 1] - keys[i]) * f
}

/// Always with a point or an exponent, as WGSL wants a float.
pub(crate) fn literal(x: f32) -> String {
    let s = format!("{x:?}");
    if x < 0.0 { format!("({s})") } else { s }
}

fn wgsl(node: &Node) -> String {
    match node {
        Node::Num(x) => literal(*x),
        Node::Var(var) => var.wgsl().to_owned(),
        Node::Neg(a) => format!("(-{})", wgsl(a)),
        Node::Bin(op, a, b) => {
            let op = match op {
                Op::Add => '+',
                Op::Sub => '-',
                Op::Mul => '*',
                Op::Div => '/',
            };
            format!("({} {op} {})", wgsl(a), wgsl(b))
        }
        Node::Random { slot, low, high } => {
            format!("mix({}, {}, rand({slot}u))", wgsl(low), wgsl(high))
        }
        Node::Call(Func::Curve, args) => {
            let keys: Vec<String> = args[1..].iter().map(wgsl).collect();
            format!(
                "curve_{}({}, array<f32, {}>({}))",
                keys.len(),
                wgsl(&args[0]),
                keys.len(),
                keys.join(", ")
            )
        }
        Node::Call(func, args) => {
            let a: Vec<String> = args.iter().map(wgsl).collect();
            match func {
                // A helper, as the argument written twice grows the shader exponentially when
                // `fract` nests.
                Func::Fract => format!("fract_of({})", a[0]),
                // WGSL's `clamp` is undefined when the bounds cross. Ours lets `high` win.
                Func::Clamp => format!("min(max({}, {}), {})", a[0], a[1], a[2]),
                _ => {
                    let name = Func::ALL
                        .iter()
                        .find(|(_, f, _)| f == func)
                        .map_or("", |(n, _, _)| n);
                    format!("{name}({})", a.join(", "))
                }
            }
        }
    }
}

/// The lengths of the arrays that `curve` gets in `exprs`, so that a shader defines a function
/// for each.
pub(crate) fn curve_lengths<'a>(exprs: impl IntoIterator<Item = &'a Expr>) -> Vec<usize> {
    fn walk(node: &Node, out: &mut Vec<usize>) {
        match node {
            Node::Num(_) | Node::Var(_) => {}
            Node::Neg(a) => walk(a, out),
            Node::Bin(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            Node::Random { low, high, .. } => {
                walk(low, out);
                walk(high, out);
            }
            Node::Call(func, args) => {
                if *func == Func::Curve {
                    out.push(args.len() - 1);
                }
                for a in args {
                    walk(a, out);
                }
            }
        }
    }
    let mut out = vec![];
    for e in exprs {
        walk(&e.0, &mut out);
    }
    out.sort_unstable();
    out.dedup();
    out
}

struct Parser<'a> {
    text: &'a str,
    chars: Vec<(usize, char)>,
    at: usize,
    field: &'a str,
    context: Context,
    slots: &'a mut u32,
    /// How deep the parser recurses now, so that a hostile document can't overflow the stack.
    depth: usize,
    /// How many values it has read, which bounds the depth of every later walk of the tree.
    values: usize,
}

/// How deep `-`, `(` and calls may nest.
const MAX_DEPTH: usize = 32;
/// How many numbers, names and calls one expression may hold.
const MAX_VALUES: usize = 256;

impl Parser<'_> {
    fn fail(&self, problem: &str, fix: &str) -> Error {
        Error::new(
            self.field,
            format!("at column {} of `{}`: {problem}", self.at + 1, self.text),
            fix,
        )
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).map(|(_, c)| *c)
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_space();
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Result<Node, Error> {
        let mut node = self.product()?;
        loop {
            let op = if self.eat('+') {
                Op::Add
            } else if self.eat('-') {
                Op::Sub
            } else {
                return Ok(node);
            };
            node = Node::Bin(op, Box::new(node), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Node, Error> {
        let mut node = self.unary()?;
        loop {
            let op = if self.eat('*') {
                Op::Mul
            } else if self.eat('/') {
                Op::Div
            } else {
                return Ok(node);
            };
            node = Node::Bin(op, Box::new(node), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Node, Error> {
        if self.depth == MAX_DEPTH {
            return Err(self.fail(
                &format!("the expression nests deeper than {MAX_DEPTH} levels"),
                "write it with fewer `-`, `(` and calls inside each other",
            ));
        }
        self.depth += 1;
        let node = if self.eat('-') {
            self.unary().map(|a| Node::Neg(Box::new(a)))
        } else {
            self.primary()
        };
        self.depth -= 1;
        node
    }

    fn primary(&mut self) -> Result<Node, Error> {
        self.skip_space();
        let start = self.at;
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err(self.fail(
                &format!("the expression holds more than {MAX_VALUES} values"),
                "make it shorter, such as with a `curve` in place of a long sum",
            ));
        }
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let node = self.sum()?;
                if !self.eat(')') {
                    return Err(self.fail("expected `)`", "close each `(` with a `)`"));
                }
                Ok(node)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_digit() || c == '.' || c == 'e')
                {
                    // An exponent may have a sign.
                    let e = self.peek() == Some('e');
                    self.at += 1;
                    if e && matches!(self.peek(), Some('-' | '+')) {
                        self.at += 1;
                    }
                }
                let text = self.slice(start).to_owned();
                match text.parse::<f32>() {
                    Ok(x) if x.is_finite() => Ok(Node::Num(x)),
                    _ => {
                        self.at = start;
                        Err(self.fail(
                            &format!("`{text}` is not a number an `f32` can hold"),
                            "write a number such as `2`, `0.5` or `1e-3`",
                        ))
                    }
                }
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    self.at += 1;
                }
                let name = self.slice(start).to_owned();
                if self.eat('(') {
                    self.call(&name, start)
                } else {
                    self.var(&name, start)
                }
            }
            Some(_) => Err(self.fail(
                "expected a number, a name or `(`",
                "start a value with a number, an attribute such as `age`, or a function",
            )),
            None => Err(self.fail(
                "the expression ends too soon",
                "finish it with a value, such as `1`",
            )),
        }
    }

    fn slice(&self, start: usize) -> &str {
        let from = self.chars[start].0;
        let to = self.chars.get(self.at).map_or(self.text.len(), |(i, _)| *i);
        &self.text[from..to]
    }

    fn var(&mut self, name: &str, start: usize) -> Result<Node, Error> {
        let known = self.context.names();
        let Some(var) = Var::ALL.into_iter().find(|v| v.name() == name) else {
            self.at = start;
            return Err(self.fail(
                &format!("there is no attribute `{name}`"),
                &format!("use one of: {known}"),
            ));
        };
        if !self.context.allows(var) {
            self.at = start;
            return Err(self.fail(
                &format!("`{name}` isn't known yet when a particle starts"),
                &format!("use a number, random(a, b) or one of: {known}"),
            ));
        }
        Ok(Node::Var(var))
    }

    fn call(&mut self, name: &str, start: usize) -> Result<Node, Error> {
        let mut args = vec![];
        if !self.eat(')') {
            loop {
                args.push(self.sum()?);
                if self.eat(')') {
                    break;
                }
                if !self.eat(',') {
                    return Err(self.fail(
                        "expected `,` or `)`",
                        "separate the arguments with commas and close with `)`",
                    ));
                }
            }
        }
        let end = self.at;
        self.at = start;
        if name == "random" {
            if self.context != Context::Init {
                return Err(self.fail(
                    "random() only works where a particle starts",
                    "draw the number in `init`, such as `size = \"random(0.1, 0.2)\"`, and read it here as `size`",
                ));
            }
            let [low, high]: [Node; 2] = args
                .try_into()
                .map_err(|_| self.fail("random takes 2 arguments", "write `random(low, high)`"))?;
            let slot = *self.slots;
            *self.slots += 1;
            self.at = end;
            return Ok(Node::Random {
                slot,
                low: Box::new(low),
                high: Box::new(high),
            });
        }
        let Some((_, func, count)) = Func::ALL.into_iter().find(|(n, _, _)| *n == name) else {
            let names: Vec<_> = Func::ALL.iter().map(|(n, _, _)| *n).collect();
            return Err(self.fail(
                &format!("there is no function `{name}`"),
                &format!("use random or one of: {}", names.join(", ")),
            ));
        };
        let fits = if func == Func::Curve {
            args.len() >= count
        } else {
            args.len() == count
        };
        if !fits {
            let many = if func == Func::Curve { "at least " } else { "" };
            return Err(self.fail(
                &format!("{name} takes {many}{count} arguments, not {}", args.len()),
                &format!("give {name} {many}{count} arguments"),
            ));
        }
        self.at = end;
        Ok(Node::Call(func, args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str, context: Context) -> Result<Expr, Error> {
        Expr::parse(text, "init.life", context, &mut 0)
    }

    fn value(text: &str, inputs: &Inputs) -> f32 {
        parse(text, Context::Each)
            .unwrap()
            .eval(inputs, &mut |_| 0.5)
    }

    #[test]
    fn numbers_and_operators_keep_their_order() {
        let none = Inputs::default();
        assert_eq!(value("1 + 2 * 3", &none), 7.0);
        assert_eq!(value("(1 + 2) * 3", &none), 9.0);
        assert_eq!(value("8 / 2 / 2", &none), 2.0);
        assert_eq!(value("10 - 2 - 3", &none), 5.0);
        assert_eq!(value("-2 * -3", &none), 6.0);
        assert_eq!(value("1.5e1 + 2e-1", &none), 15.2);
        assert_eq!(value(" 3 ", &none), 3.0);
    }

    #[test]
    fn attributes_and_functions() {
        let p = Inputs {
            age: 1.0,
            life: 4.0,
            time: 2.0,
            size: 0.5,
            speed: 3.0,
        };
        assert_eq!(value("age + life + time + size + speed", &p), 10.5);
        assert_eq!(value("ratio", &p), 0.25);
        assert_eq!(
            value("abs(-2) + sqrt(9) + floor(1.7) + fract(1.25)", &p),
            6.25
        );
        assert_eq!(value("min(1, 2) + max(1, 2) + pow(2, 3)", &p), 11.0);
        assert_eq!(
            value("clamp(5, 0, 1) + clamp(-1, 0, 1) + clamp(0.5, 0, 1)", &p),
            1.5
        );
        assert_eq!(value("mix(2, 4, 0.25)", &p), 2.5);
        assert_eq!(
            value("smoothstep(0, 1, 0.5) + smoothstep(0, 1, 2)", &p),
            1.5
        );
        assert!(value("sin(0) + cos(0)", &p) == 1.0);
        assert_eq!(value("curve(0.25, 0, 10, 0)", &p), 5.0);
        assert_eq!(value("curve(1, 0, 10, 4)", &p), 4.0);
        assert_eq!(value("curve(-1, 3, 10)", &p), 3.0);
        assert_eq!(value("curve(ratio, 0, 8)", &p), 2.0);
    }

    #[test]
    fn a_particle_without_life_is_at_its_end() {
        let p = Inputs {
            age: 0.0,
            ..Inputs::default()
        };
        assert_eq!(p.ratio(), 0.0);
        let p = Inputs { age: 0.1, ..p };
        assert_eq!(p.ratio(), 1.0);
    }

    #[test]
    fn random_draws_between_its_bounds_and_each_call_has_a_slot() {
        let mut slots = 3;
        let e = Expr::parse(
            "random(2, 4) + random(0, 1)",
            "init.size",
            Context::Init,
            &mut slots,
        )
        .unwrap();
        assert_eq!(slots, 5);
        let mut seen = vec![];
        let x = e.eval(&Inputs::default(), &mut |slot| {
            seen.push(slot);
            0.5
        });
        assert_eq!((x, seen), (3.5, vec![3, 4]));
        assert_eq!(
            e.wgsl(),
            "(mix(2.0, 4.0, rand(3u)) + mix(0.0, 1.0, rand(4u)))"
        );
    }

    #[test]
    fn wgsl_says_the_same() {
        let e = parse(
            "-size * curve(ratio, 1, 0.5) / clamp(age, 0, -1)",
            Context::Each,
        )
        .unwrap();
        assert_eq!(
            e.wgsl(),
            "(((-p.size) * curve_2(ratio, array<f32, 2>(1.0, 0.5))) / min(max(p.age, 0.0), (-1.0)))"
        );
        let e = parse("fract(time) + sin(speed) + life", Context::Each).unwrap();
        assert_eq!(
            e.wgsl(),
            "((fract_of(time) + sin(length(p.velocity))) + p.life)"
        );
        assert_eq!(
            curve_lengths([
                &e,
                &parse("curve(0, 1, 2, 3) + curve(1, 1, 2)", Context::Each).unwrap()
            ]),
            vec![2, 3]
        );
        assert!(Expr::number(2.0).is_number(2.0));
        assert!(!e.is_number(2.0));
    }

    #[test]
    fn nested_fract_writes_its_argument_once() {
        // Written twice, 20 levels would make a million copies of `p.age`.
        let text = format!("{}age{}", "fract(".repeat(20), ")".repeat(20));
        let e = parse(&text, Context::Each).unwrap();
        let wgsl = e.wgsl();
        assert_eq!(wgsl.matches("p.age").count(), 1, "{wgsl}");
        assert!(wgsl.len() < 300, "{} bytes", wgsl.len());
        let inputs = Inputs {
            age: 2.75,
            ..Inputs::default()
        };
        assert_eq!(e.eval(&inputs, &mut |_| 0.0).to_bits(), 0.75_f32.to_bits());
    }

    #[test]
    fn deep_or_long_expressions_are_refused_before_the_stack_overflows() {
        let deep = [
            format!("{}1", "-".repeat(100_000)),
            format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000)),
            format!("{}1{}", "abs(".repeat(100_000), ")".repeat(100_000)),
        ];
        for text in &deep {
            let error = parse(text, Context::Each).unwrap_err().to_string();
            assert!(error.contains("nests deeper than 32 levels"), "{error}");
            assert!(error.contains("init.life"), "{error}");
        }
        let error = parse(&format!("1{}", " + 1".repeat(100_000)), Context::Each)
            .unwrap_err()
            .to_string();
        assert!(error.contains("more than 256 values"), "{error}");
        // The limits themselves still parse.
        let at_depth = format!("{}1{}", "(".repeat(31), ")".repeat(31));
        assert!(parse(&at_depth, Context::Each).is_ok());
        assert!(parse(&format!("1{}", " + 1".repeat(255)), Context::Each).is_ok());
        assert!(parse(&format!("{}1", "-".repeat(32)), Context::Each).is_err());
    }

    #[test]
    fn errors_name_the_field_the_place_and_a_fix() {
        let cases = [
            ("1 +", Context::Each, "ends too soon"),
            ("2 3", Context::Each, "column 3"),
            ("(1 + 2", Context::Each, "expected `)`"),
            ("1e99", Context::Each, "an `f32` can hold"),
            ("height", Context::Each, "no attribute `height`"),
            ("age * 2", Context::Init, "`age` isn't known yet"),
            ("tan(1)", Context::Each, "no function `tan`"),
            ("min(1)", Context::Each, "min takes 2 arguments, not 1"),
            ("curve(1, 2)", Context::Each, "at least 3"),
            ("max(1 2)", Context::Each, "expected `,` or `)`"),
            ("random(1)", Context::Init, "random takes 2"),
            (
                "random(0, 1)",
                Context::Each,
                "only works where a particle starts",
            ),
            ("#", Context::Each, "expected a number"),
        ];
        for (text, context, problem) in cases {
            let e = parse(text, context).unwrap_err();
            assert_eq!(e.field, "init.life");
            assert!(e.problem.contains(problem), "{text}: {e}");
            assert!(!e.fix.is_empty());
            assert!(e.to_string().starts_with("`init.life`: at column"), "{e}");
        }
        assert!(
            parse("min()", Context::Each)
                .unwrap_err()
                .problem
                .contains("not 0")
        );
    }

    #[test]
    fn literals_are_floats() {
        assert_eq!(literal(1.0), "1.0");
        assert_eq!(literal(-0.5), "(-0.5)");
        assert_eq!(literal(1e-7), "1e-7");
    }
}
