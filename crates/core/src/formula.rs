//! Cura gives most of its settings as formulas in the language Python, such as
//! `math.ceil(wall_thickness / line_width) if magic_spiralize else 1`. This works them out the way Python
//! does: with its rounding, its difference between whole numbers and fractions, and its way to write numbers.
//! It knows only expressions, so a formula can do nothing but compute.
use std::cmp::Ordering;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub enum V { None, Is(bool), Int(i64), Float(f64), Text(Rc<str>), List(Rc<Vec<V>>), Tuple(Rc<Vec<V>>), Fun(Fun) }

/// A function that is handed over, as in `map(float, x)` or `key=(1, 2).index`.
#[derive(Debug, Clone)]
pub enum Fun { Named(Rc<str>), Math(Rc<str>), Of(Rc<V>, Rc<str>) }

/// Why there is no value.
#[derive(Debug, Clone, PartialEq)]
pub enum Wrong {
    /// Python would stop here as well. Cura then takes 0.
    Error,
    /// The app does not know this part of the language, so it must not go on.
    Strange(String),
}

type Is = Result<V, Wrong>;

/// Where names and the functions of Cura come from.
pub trait World {
    fn name(&self, name: &str) -> Option<V>;
    fn call(&self, name: &str, with: &[V]) -> Option<Is>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op { Add, Sub, Mul, Div, Floor, Mod, Pow }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmp { Eq, Ne, Lt, Le, Gt, Ge, In, NotIn }

#[derive(Debug)]
pub enum Expr {
    Const(V),
    Name(Rc<str>),
    Many(Vec<Expr>, bool),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Do(Op, Box<Expr>, Box<Expr>),
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Compare(Box<Expr>, Vec<(Cmp, Expr)>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>, Option<Box<Expr>>),
    Part(Box<Expr>, Rc<str>),
    At(Box<Expr>, Box<Expr>),
    Each(Box<Expr>, Rc<str>, Box<Expr>, Vec<Expr>),
}

/// No formula is nearly as deep or as long. What is, would need too much memory.
const DEEP: usize = 40;
const LONG: usize = 800;
/// Steps for one formula, and how large a value may get. Cura's own stay below a hundredth of it; a project can come from anybody.
const STEPS: usize = 200_000;
const LARGE: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
enum Word { Name(String), Whole(i64), Number(f64), Text(String), Sign(&'static str), End }

const SIGNS: [&str; 24] = ["**", "//", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "<", ">", "(", ")", "[", "]", ",", ".", "=", ":", "{", "}", "|"];

fn words(t: &str) -> Option<Vec<Word>> {
    let (mut all, mut left) = (Vec::new(), t.trim());
    'next: while let Some(c) = left.chars().next() {
        if c.is_whitespace() {
            left = left.trim_start();
            continue;
        }
        if c.is_ascii_digit() || c == '.' && left[1..].starts_with(|c: char| c.is_ascii_digit()) {
            let b = left.as_bytes();
            let digits = |mut i: usize| { while b.get(i).is_some_and(u8::is_ascii_digit) { i += 1 } i };
            let mut end = digits(0);
            let mut whole = true;
            if b.get(end) == Some(&b'.') {
                (end, whole) = (digits(end + 1), false);
            }
            if matches!(b.get(end), Some(b'e' | b'E')) {
                let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
                if digits(from) > from {
                    (end, whole) = (digits(from), false);
                }
            }
            let n = &left[..end];
            left = &left[end..];
            // Python refuses "02", and letters behind a number.
            if left.starts_with(|c: char| c.is_alphanumeric() || c == '_') || whole && n.len() > 1 && n.starts_with('0') && n.bytes().any(|b| b != b'0') {
                return None;
            }
            all.push(if whole { Word::Whole(n.parse().ok()?) } else { Word::Number(n.parse().ok()?) });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let end = left.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(left.len());
            all.push(Word::Name(left[..end].into()));
            left = &left[end..];
            continue;
        }
        if c == '"' || c == '\'' {
            let (mut text, mut skip) = (String::new(), false);
            for (i, x) in left.char_indices().skip(1) {
                match x {
                    _ if skip => { skip = false; match x { 'n' => text.push('\n'), 't' => text.push('\t'), 'r' => text.push('\r'), '\\' | '\'' | '"' => text.push(x), _ => { text.push('\\'); text.push(x) } } }
                    '\\' => skip = true,
                    _ if x == c => {
                        all.push(Word::Text(text));
                        left = &left[i + 1..];
                        continue 'next;
                    }
                    _ => text.push(x),
                }
            }
            return None;
        }
        let s = SIGNS.into_iter().find(|s| left.starts_with(s))?;
        all.push(Word::Sign(s));
        left = &left[s.len()..];
    }
    all.push(Word::End);
    (all.len() <= LONG).then_some(all)
}

struct Reader { all: Vec<Word>, at: usize, deep: usize }

/// Reads a formula. Nothing comes back if it is not one, or not one that the app knows.
pub fn read(t: &str) -> Option<Expr> {
    let mut r = Reader { all: words(t)?, at: 0, deep: 0 };
    let first = r.whole()?;
    let e = if r.sign(",") { r.rest(first, "")? } else { first };
    (r.all[r.at] == Word::End).then_some(e)
}

impl Reader {
    fn sign(&mut self, s: &str) -> bool {
        let yes = matches!(&self.all[self.at], Word::Sign(x) if *x == s);
        self.at += usize::from(yes);
        yes
    }

    fn word(&mut self, s: &str) -> bool {
        let yes = matches!(&self.all[self.at], Word::Name(x) if x == s);
        self.at += usize::from(yes);
        yes
    }

    fn whole(&mut self) -> Option<Expr> {
        self.deep += 1;
        if self.deep > DEEP {
            return None;
        }
        let e = self.any()?;
        let e = if self.word("if") {
            let when = self.any()?;
            if !self.word("else") {
                return None;
            }
            Expr::If(when.into(), e.into(), self.whole()?.into())
        } else { e };
        self.deep -= 1;
        Some(e)
    }

    fn any(&mut self) -> Option<Expr> {
        let mut all = vec![self.all_of()?];
        while self.word("or") {
            all.push(self.all_of()?);
        }
        Some(if all.len() > 1 { Expr::Any(all) } else { all.pop()? })
    }

    fn all_of(&mut self) -> Option<Expr> {
        let mut all = vec![self.not()?];
        while self.word("and") {
            all.push(self.not()?);
        }
        Some(if all.len() > 1 { Expr::All(all) } else { all.pop()? })
    }

    fn not(&mut self) -> Option<Expr> {
        let mut n = 0;
        while self.word("not") {
            n += 1;
        }
        let mut e = self.compare()?;
        for _ in 0..n {
            e = Expr::Not(e.into());
        }
        Some(e)
    }

    fn compare(&mut self) -> Option<Expr> {
        let first = self.sum()?;
        let mut more = Vec::new();
        loop {
            let signs = [("==", Cmp::Eq), ("!=", Cmp::Ne), ("<=", Cmp::Le), (">=", Cmp::Ge), ("<", Cmp::Lt), (">", Cmp::Gt)];
            let op = match signs.into_iter().find(|s| self.sign(s.0)) {
                Some(s) => s.1,
                None if self.word("in") => Cmp::In,
                None if self.word("not") => if self.word("in") { Cmp::NotIn } else { return None },
                None => break,
            };
            more.push((op, self.sum()?));
        }
        Some(if more.is_empty() { first } else { Expr::Compare(first.into(), more) })
    }

    fn sum(&mut self) -> Option<Expr> {
        let mut e = self.product()?;
        while let Some((_, op)) = [("+", Op::Add), ("-", Op::Sub)].into_iter().find(|s| self.sign(s.0)) {
            e = Expr::Do(op, e.into(), self.product()?.into());
        }
        Some(e)
    }

    fn product(&mut self) -> Option<Expr> {
        let mut e = self.signed()?;
        while let Some((_, op)) = [("*", Op::Mul), ("//", Op::Floor), ("/", Op::Div), ("%", Op::Mod)].into_iter().find(|s| self.sign(s.0)) {
            e = Expr::Do(op, e.into(), self.signed()?.into());
        }
        Some(e)
    }

    fn signed(&mut self) -> Option<Expr> {
        self.deep += 1;
        if self.deep > DEEP {
            return None;
        }
        let e = if self.sign("-") { Expr::Neg(self.signed()?.into()) } else if self.sign("+") { self.signed()? } else {
            let base = self.one()?;
            // It binds more than the sign before it, and less than the one after it.
            if self.sign("**") { Expr::Do(Op::Pow, base.into(), self.signed()?.into()) } else { base }
        };
        self.deep -= 1;
        Some(e)
    }

    /// The other parts of a list, after its first comma.
    fn rest(&mut self, first: Expr, end: &str) -> Option<Expr> {
        let mut all = vec![first];
        while self.all[self.at] != Word::End && !self.sign(end) {
            all.push(self.whole()?);
            if !self.sign(",") {
                if !end.is_empty() && !self.sign(end) {
                    return None;
                }
                break;
            }
        }
        Some(Expr::Many(all, end != "]"))
    }

    /// What follows `for` in `x + 1 for x in y if x > 2`.
    fn each(&mut self, e: Expr) -> Option<Expr> {
        let Word::Name(name) = self.all[self.at].clone() else { return None };
        self.at += 1;
        if !self.word("in") {
            return None;
        }
        let over = self.any()?;
        let mut only = Vec::new();
        while self.word("if") {
            only.push(self.any()?);
        }
        Some(Expr::Each(e.into(), name.into(), over.into(), only))
    }

    fn one(&mut self) -> Option<Expr> {
        let w = self.all[self.at].clone();
        self.at += 1;
        let mut e = match w {
            Word::Whole(n) => Expr::Const(V::Int(n)),
            Word::Number(n) => Expr::Const(V::Float(n)),
            Word::Text(mut t) => {
                while let Word::Text(more) = &self.all[self.at] {
                    t += more;
                    self.at += 1;
                }
                Expr::Const(V::Text(t.into()))
            }
            Word::Name(n) => match n.as_str() {
                "True" => Expr::Const(V::Is(true)),
                "False" => Expr::Const(V::Is(false)),
                "None" => Expr::Const(V::None),
                "if" | "else" | "and" | "or" | "not" | "in" | "for" | "lambda" | "is" => return None,
                _ => Expr::Name(n.into()),
            },
            Word::Sign(open @ ("(" | "[")) => {
                let end = if open == "(" { ")" } else { "]" };
                if self.sign(end) { Expr::Many(Vec::new(), open == "(") } else {
                    let first = self.whole()?;
                    if self.sign(",") { self.rest(first, end)? } else {
                        let e = if self.word("for") { self.each(first)? } else if open == "(" { first } else { Expr::Many(vec![first], false) };
                        if !self.sign(end) {
                            return None;
                        }
                        e
                    }
                }
            }
            _ => return None,
        };
        loop {
            if self.sign("(") {
                let (mut with, mut key) = (Vec::new(), None);
                while !self.sign(")") {
                    if self.all.get(self.at + 1) == Some(&Word::Sign("=")) {
                        if !self.word("key") {
                            return None;
                        }
                        self.at += 1;
                        key = Some(Box::new(self.whole()?));
                    } else {
                        let e = self.whole()?;
                        with.push(if self.word("for") { self.each(e)? } else { e });
                    }
                    if !self.sign(",") {
                        if !self.sign(")") {
                            return None;
                        }
                        break;
                    }
                }
                e = Expr::Call(e.into(), with, key);
            } else if self.sign("[") {
                let at = self.whole()?;
                if !self.sign("]") {
                    return None;
                }
                e = Expr::At(e.into(), at.into());
            } else if self.sign(".") {
                let Word::Name(n) = self.all[self.at].clone() else { return None };
                self.at += 1;
                e = Expr::Part(e.into(), n.into());
            } else {
                return Some(e);
            }
        }
    }
}

const KNOWN: [&str; 18] = ["bool", "float", "int", "str", "sum", "pow", "abs", "all", "any", "round", "divmod", "len", "max", "min", "map", "list", "tuple", "sorted"];

fn strange<T>(what: &str) -> Result<T, Wrong> {
    Err(Wrong::Strange(what.into()))
}

/// Works out a formula.
pub fn work(e: &Expr, w: &dyn World) -> Is {
    Work { w, mine: Vec::new(), left: STEPS }.out(e)
}

struct Work<'a> { w: &'a dyn World, mine: Vec<(Rc<str>, V)>, left: usize }

/// Takes the size of a value off `left`. A list that holds one and the same list many times counts it every time.
fn weigh(v: &V, left: &mut usize) -> bool {
    let own = match v { V::Text(t) => 1 + t.len() / 64, _ => 1 };
    *left = left.saturating_sub(own);
    *left > 0 && match v { V::List(all) | V::Tuple(all) => all.iter().all(|v| weigh(v, left)), _ => true }
}

impl Work<'_> {
    fn out(&mut self, e: &Expr) -> Is {
        let v = self.step(e)?;
        if weigh(&v, &mut self.left) { Ok(v) } else { strange("one that is too long") }
    }

    fn step(&mut self, e: &Expr) -> Is {
        Ok(match e {
            Expr::Const(v) => v.clone(),
            Expr::Name(n) => match self.mine.iter().rev().find(|m| m.0 == *n) {
                Some(m) => m.1.clone(),
                None if KNOWN.contains(&&**n) => V::Fun(Fun::Named(n.clone())),
                None => return self.w.name(n).ok_or(Wrong::Error),
            },
            Expr::Many(all, tuple) => {
                let all = Rc::new(all.iter().map(|e| self.out(e)).collect::<Result<Vec<V>, Wrong>>()?);
                if *tuple { V::Tuple(all) } else { V::List(all) }
            }
            Expr::Neg(e) => match self.out(e)? {
                V::Int(n) => V::Int(n.checked_neg().ok_or(Wrong::Error)?),
                V::Float(n) => V::Float(-n),
                V::Is(b) => V::Int(-i64::from(b)),
                _ => return Err(Wrong::Error),
            },
            Expr::Not(e) => V::Is(!self.out(e)?.yes()),
            Expr::Do(op, a, b) => { let (a, b) = (self.out(a)?, self.out(b)?); math(*op, &a, &b)? }
            Expr::All(all) | Expr::Any(all) => {
                let stop = matches!(e, Expr::Any(_));
                let mut v = V::None;
                for e in all {
                    v = self.out(e)?;
                    if v.yes() == stop {
                        break;
                    }
                }
                v
            }
            Expr::Compare(first, more) => {
                let mut a = self.out(first)?;
                for (op, b) in more {
                    let b = self.out(b)?;
                    if !compare(*op, &a, &b)? {
                        return Ok(V::Is(false));
                    }
                    a = b;
                }
                V::Is(true)
            }
            Expr::If(when, yes, no) => return if self.out(when)?.yes() { self.out(yes) } else { self.out(no) },
            Expr::Part(of, name) => match &**of {
                Expr::Name(n) if &**n == "math" => match &**name {
                    "pi" => V::Float(std::f64::consts::PI),
                    "e" => V::Float(std::f64::consts::E),
                    "inf" => V::Float(f64::INFINITY),
                    _ => V::Fun(Fun::Math(name.clone())),
                },
                of => V::Fun(Fun::Of(Rc::new(self.out(of)?), name.clone())),
            },
            Expr::At(of, at) => {
                let (of, at) = (self.out(of)?, self.out(at)?);
                let (V::Int(_) | V::Is(_), Some(all)) = (&at, of.items()) else { return Err(Wrong::Error) };
                let i = at.number().unwrap_or(0.0) as i64;
                let i = if i < 0 { i + all.len() as i64 } else { i };
                usize::try_from(i).ok().and_then(|i| all.get(i).cloned()).ok_or(Wrong::Error)?
            }
            Expr::Each(e, name, over, only) => {
                let over = self.out(over)?.items().ok_or(Wrong::Error)?;
                let mut all = Vec::new();
                for v in over {
                    self.mine.push((name.clone(), v));
                    let fits = only.iter().try_fold(true, |yes, o| Ok::<_, Wrong>(yes && self.out(o)?.yes()));
                    let v = match fits { Ok(true) => Some(self.out(e)), Ok(false) => None, Err(x) => Some(Err(x)) };
                    self.mine.pop();
                    all.extend(v.transpose()?);
                }
                V::List(all.into())
            }
            Expr::Call(what, with, key) => {
                let mut all = Vec::new();
                for e in with {
                    all.push(self.out(e)?);
                }
                if let Expr::Name(n) = &**what {
                    if let Some(v) = self.w.call(n, &all) {
                        return v;
                    }
                }
                let key = key.as_ref().map(|k| self.out(k)).transpose()?;
                let V::Fun(f) = (match &**what { Expr::Name(n) if !KNOWN.contains(&&**n) => return strange(n), what => self.out(what)? }) else { return Err(Wrong::Error) };
                return apply(&f, &all, key.as_ref());
            }
        })
    }
}

fn apply(f: &Fun, with: &[V], key: Option<&V>) -> Is {
    match f {
        Fun::Named(n) => named(n, with, key),
        Fun::Math(n) => maths(n, with),
        Fun::Of(v, n) => of(v, n, with),
    }
}

fn whole(v: f64) -> Is {
    if v.is_finite() && v.abs() < 9e18 { Ok(V::Int(v as i64)) } else { Err(Wrong::Error) }
}

fn named(n: &str, with: &[V], key: Option<&V>) -> Is {
    let items = |v: &V| v.items().ok_or(Wrong::Error);
    Ok(match (n, with) {
        ("bool", [v]) => V::Is(v.yes()),
        ("str", [v]) => V::Text(v.to_string().into()),
        ("float", [V::Text(t)]) => V::Float(t.trim().parse().map_err(|_| Wrong::Error)?),
        ("float", [v]) => V::Float(v.number().ok_or(Wrong::Error)?),
        ("int", [V::Text(t)]) => V::Int(t.trim().parse().map_err(|_| Wrong::Error)?),
        ("int", [V::Float(v)]) => return whole(v.trunc()),
        ("int", [V::Int(v)]) => V::Int(*v),
        ("int", [V::Is(v)]) => V::Int(i64::from(*v)),
        ("abs", [V::Float(v)]) => V::Float(v.abs()),
        ("abs", [V::Int(v)]) => V::Int(v.checked_abs().ok_or(Wrong::Error)?),
        ("abs", [V::Is(v)]) => V::Int(i64::from(*v)),
        ("len", [v]) => V::Int(items(v)?.len() as i64),
        ("list", [v]) => V::List(items(v)?.into()),
        ("tuple", [v]) => V::Tuple(items(v)?.into()),
        ("all", [v]) => V::Is(items(v)?.iter().all(V::yes)),
        ("any", [v]) => V::Is(items(v)?.iter().any(V::yes)),
        ("sum", [v]) => items(v)?.iter().try_fold(V::Int(0), |a, b| math(Op::Add, &a, b))?,
        ("pow", [a, b]) => math(Op::Pow, a, b)?,
        ("divmod", [a, b]) => V::Tuple(vec![math(Op::Floor, a, b)?, math(Op::Mod, a, b)?].into()),
        ("map", [V::Fun(f), v]) => V::List(items(v)?.into_iter().map(|v| apply(f, &[v], None)).collect::<Result<Vec<V>, Wrong>>()?.into()),
        ("round", [V::Float(v)]) => return whole(v.round_ties_even()),
        ("round", [V::Int(v)]) => V::Int(*v),
        ("round", [V::Is(v)]) => V::Int(i64::from(*v)),
        ("round", [V::Int(v), V::Int(n)]) if *n >= 0 => V::Int(*v),
        ("round", [V::Float(v), V::Int(n)]) if (0..=300).contains(n) => V::Float(if v.is_finite() { format!("{v:.*}", *n as usize).parse().map_err(|_| Wrong::Error)? } else { *v }),
        // To tens and hundreds.
        ("round", [V::Float(v), V::Int(n)]) if (-15..0).contains(n) && v.abs() < 1e15 => {
            let by = 10f64.powi(-n as i32);
            V::Float((v / by).round_ties_even() * by)
        }
        ("sorted", [v]) => {
            let mut all = items(v)?;
            let mut bad = false;
            all.sort_by(|a, b| order(a, b).unwrap_or_else(|| { bad = true; Ordering::Equal }));
            if bad {
                return Err(Wrong::Error);
            }
            V::List(all.into())
        }
        ("max" | "min", _) if !with.is_empty() => {
            let all = if let [one] = with { items(one)? } else { with.to_vec() };
            let rank = |v: &V| match key { Some(V::Fun(f)) => apply(f, std::slice::from_ref(v), None), Some(_) => Err(Wrong::Error), None => Ok(v.clone()) };
            let mut best: Option<(V, V)> = None;
            for v in all {
                let r = rank(&v)?;
                let better = match &best {
                    None => true,
                    // The first of equal ones stays, as in Python.
                    Some((b, _)) => order(&r, b).ok_or(Wrong::Error)? == if n == "max" { Ordering::Greater } else { Ordering::Less },
                };
                if better {
                    best = Some((r, v));
                }
            }
            best.ok_or(Wrong::Error)?.1
        }
        ("round", [V::Int(_) | V::Float(_), _]) => return strange("round"),
        _ => return Err(Wrong::Error),
    })
}

fn maths(n: &str, with: &[V]) -> Is {
    let x = with.iter().map(V::number).collect::<Option<Vec<f64>>>().ok_or(Wrong::Error)?;
    let v = match (n, &x[..]) {
        ("ceil", [v]) => return whole(v.ceil()),
        ("floor", [v]) => return whole(v.floor()),
        ("trunc", [v]) => return whole(v.trunc()),
        ("sqrt", [v]) => v.sqrt(),
        ("degrees", [v]) => v * (180.0 / std::f64::consts::PI),
        ("radians", [v]) => v * (std::f64::consts::PI / 180.0),
        ("sin", [v]) => v.sin(),
        ("cos", [v]) => v.cos(),
        ("tan", [v]) => v.tan(),
        ("asin", [v]) => v.asin(),
        ("acos", [v]) => v.acos(),
        ("atan", [v]) => v.atan(),
        ("atan2", [a, b]) => a.atan2(*b),
        ("hypot", [a, b]) => a.hypot(*b),
        ("pow", [a, b]) => a.powf(*b),
        ("fabs", [v]) => v.abs(),
        ("exp", [v]) => v.exp(),
        ("log", [v]) => v.ln(),
        ("log", [v, b]) => v.ln() / b.ln(),
        ("log10", [v]) => v.log10(),
        ("log2", [v]) => v.log2(),
        _ => return strange(&format!("math.{n}")),
    };
    // Python stops where there is no result.
    if v.is_nan() && !x.iter().any(|v| v.is_nan()) || v.is_infinite() && x.iter().all(|v| v.is_finite()) { Err(Wrong::Error) } else { Ok(V::Float(v)) }
}

fn of(v: &V, n: &str, with: &[V]) -> Is {
    Ok(match (v, n, with) {
        (V::List(all) | V::Tuple(all), "index", [x]) => V::Int(all.iter().position(|y| y == x).ok_or(Wrong::Error)? as i64),
        (V::List(all) | V::Tuple(all), "count", [x]) => V::Int(all.iter().filter(|y| *y == x).count() as i64),
        (V::Text(t), "lower", []) => V::Text(t.to_lowercase().into()),
        (V::Text(t), "upper", []) => V::Text(t.to_uppercase().into()),
        (V::Text(t), "strip", []) => V::Text(t.trim().into()),
        (V::Text(t), "startswith", [V::Text(x)]) => V::Is(t.starts_with(&**x)),
        (V::Text(t), "endswith", [V::Text(x)]) => V::Is(t.ends_with(&**x)),
        _ => return strange(n),
    })
}

enum N { I(i64), F(f64) }

fn math(op: Op, a: &V, b: &V) -> Is {
    match (op, a, b) {
        (Op::Add, V::Text(a), V::Text(b)) => return Ok(V::Text(format!("{a}{b}").into())),
        (Op::Add, V::List(a), V::List(b)) => return Ok(V::List(a.iter().chain(b.iter()).cloned().collect::<Vec<_>>().into())),
        (Op::Add, V::Tuple(a), V::Tuple(b)) => return Ok(V::Tuple(a.iter().chain(b.iter()).cloned().collect::<Vec<_>>().into())),
        (Op::Mul, V::List(a), V::Int(n)) | (Op::Mul, V::Int(n), V::List(a)) if (*n).max(0) as usize <= LARGE / a.len().max(1) => return Ok(V::List((0..(*n).max(0)).flat_map(|_| a.iter().cloned()).collect::<Vec<_>>().into())),
        (Op::Mul, V::Text(a), V::Int(n)) | (Op::Mul, V::Int(n), V::Text(a)) if (*n).max(0) as usize <= LARGE / a.len().max(1) => return Ok(V::Text(a.repeat((*n).max(0) as usize).into())),
        (Op::Mul, V::List(_) | V::Text(_), V::Int(_)) | (Op::Mul, V::Int(_), V::List(_) | V::Text(_)) => return strange("one that is too long"),
        (Op::Mod, V::Text(_), _) => return strange("%"),
        _ => {}
    }
    let n = |v: &V| match v { V::Int(n) => Ok(N::I(*n)), V::Is(b) => Ok(N::I(i64::from(*b))), V::Float(n) => Ok(N::F(*n)), _ => Err(Wrong::Error) };
    let (a, b) = (n(a)?, n(b)?);
    if let (N::I(a), N::I(b)) = (&a, &b) {
        let (a, b) = (*a, *b);
        let r = match op {
            Op::Add => a.checked_add(b),
            Op::Sub => a.checked_sub(b),
            Op::Mul => a.checked_mul(b),
            Op::Floor | Op::Mod if b == 0 => return Err(Wrong::Error),
            Op::Floor => a.checked_div_euclid(b).map(|q| if b < 0 && a.rem_euclid(b) != 0 { q - 1 } else { q }),
            Op::Mod => a.checked_rem_euclid(b).map(|r| if b < 0 && r != 0 { r + b } else { r }),
            Op::Pow if b >= 0 => u32::try_from(b).ok().and_then(|b| a.checked_pow(b)),
            Op::Div | Op::Pow => return float(op, a as f64, b as f64),
        };
        return r.map(V::Int).map_or_else(|| strange("a very large number"), Ok);
    }
    let f = |n: &N| match n { N::I(n) => *n as f64, N::F(n) => *n };
    float(op, f(&a), f(&b))
}

fn float(op: Op, a: f64, b: f64) -> Is {
    if b == 0.0 && matches!(op, Op::Div | Op::Floor | Op::Mod) {
        return Err(Wrong::Error);
    }
    // The rest has the sign of the second number.
    let rest = || { let r = a % b; if r != 0.0 && (r < 0.0) != (b < 0.0) { r + b } else if r == 0.0 { 0f64.copysign(b) } else { r } };
    Ok(V::Float(match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => a / b,
        Op::Mod => rest(),
        Op::Floor => { let d = (a - rest()) / b; let f = d.floor(); if d - f > 0.5 { f + 1.0 } else { f } }
        Op::Pow if a < 0.0 && b.fract() != 0.0 => return strange("a root of a negative number"),
        Op::Pow if a == 0.0 && b < 0.0 => return Err(Wrong::Error),
        Op::Pow => a.powf(b),
    }))
}

fn order(a: &V, b: &V) -> Option<Ordering> {
    match (a, b) {
        (V::Text(a), V::Text(b)) => Some(a.cmp(b)),
        (V::List(a), V::List(b)) | (V::Tuple(a), V::Tuple(b)) => match a.iter().zip(b.iter()).find(|(a, b)| a != b) { Some((a, b)) => order(a, b), None => Some(a.len().cmp(&b.len())) },
        (V::Int(a), V::Int(b)) => Some(a.cmp(b)),
        _ => a.number()?.partial_cmp(&b.number()?),
    }
}

fn compare(op: Cmp, a: &V, b: &V) -> Result<bool, Wrong> {
    let has = || match (a, b) {
        (V::Text(a), V::Text(b)) => Ok(b.contains(&**a)),
        (_, V::List(b) | V::Tuple(b)) => Ok(b.contains(a)),
        _ => Err(Wrong::Error),
    };
    let order = || order(a, b).ok_or(Wrong::Error);
    Ok(match op {
        Cmp::Eq => a == b,
        Cmp::Ne => a != b,
        Cmp::In => has()?,
        Cmp::NotIn => !has()?,
        Cmp::Lt => order()?.is_lt(),
        Cmp::Le => order()?.is_le(),
        Cmp::Gt => order()?.is_gt(),
        Cmp::Ge => order()?.is_ge(),
    })
}

impl PartialEq for V {
    fn eq(&self, o: &V) -> bool {
        match (self, o) {
            (V::None, V::None) => true,
            (V::Text(a), V::Text(b)) => a == b,
            (V::List(a), V::List(b)) | (V::Tuple(a), V::Tuple(b)) => a == b,
            (V::Int(a), V::Int(b)) => a == b,
            _ => self.number().zip(o.number()).is_some_and(|(a, b)| a == b),
        }
    }
}

impl V {
    /// What Python takes for true.
    pub fn yes(&self) -> bool {
        match self {
            V::None => false,
            V::Is(b) => *b,
            V::Int(n) => *n != 0,
            V::Float(n) => *n != 0.0,
            V::Text(t) => !t.is_empty(),
            V::List(a) | V::Tuple(a) => !a.is_empty(),
            V::Fun(_) => true,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self { V::Is(b) => Some(f64::from(*b)), V::Int(n) => Some(*n as f64), V::Float(n) => Some(*n), _ => None }
    }

    pub fn items(&self) -> Option<Vec<V>> {
        match self {
            V::List(a) | V::Tuple(a) => Some(a.to_vec()),
            V::Text(t) => Some(t.chars().map(|c| V::Text(c.to_string().into())).collect()),
            _ => None,
        }
    }

    /// Reads a value as `ast.literal_eval` does. `None`: it is no expression at all.
    pub fn literal(t: &str) -> Option<Is> {
        fn of(e: &Expr) -> Is {
            Ok(match e {
                Expr::Const(v) => v.clone(),
                Expr::Neg(e) => match of(e)? { V::Int(n) => V::Int(-n), V::Float(n) => V::Float(-n), _ => return Err(Wrong::Error) },
                Expr::Many(all, tuple) => { let all = Rc::new(all.iter().map(of).collect::<Result<Vec<V>, Wrong>>()?); if *tuple { V::Tuple(all) } else { V::List(all) } }
                _ => return Err(Wrong::Error),
            })
        }
        read(t).map(|e| of(&e))
    }

    pub fn from_json(v: &serde_json::Value) -> V {
        use serde_json::Value as J;
        match v {
            J::Null => V::None,
            J::Bool(b) => V::Is(*b),
            J::Number(n) => n.as_i64().map_or_else(|| V::Float(n.as_f64().unwrap_or(0.0)), V::Int),
            J::String(t) => V::Text(t.as_str().into()),
            J::Array(a) => V::List(a.iter().map(V::from_json).collect::<Vec<_>>().into()),
            J::Object(_) => V::None,
        }
    }
}

/// Writes it as Python's `str` does.
impl std::fmt::Display for V {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        fn inside(v: &V, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            let V::Text(t) = v else { return write!(f, "{v}") };
            let q = if t.contains('\'') && !t.contains('"') { '"' } else { '\'' };
            let t = t.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace('\r', "\\r");
            write!(f, "{q}{}{q}", if q == '\'' { t.replace('\'', "\\'") } else { t })
        }
        match self {
            V::None => write!(f, "None"),
            V::Is(b) => write!(f, "{}", if *b { "True" } else { "False" }),
            V::Int(n) => write!(f, "{n}"),
            V::Float(n) if n.is_nan() => write!(f, "nan"),
            V::Float(n) => {
                let t = format!("{n:?}");
                match t.split_once('e') {
                    Some((a, e)) => { let (s, e) = e.strip_prefix('-').map_or(('+', e), |e| ('-', e)); write!(f, "{a}e{s}{e:0>2}") }
                    None => write!(f, "{t}"),
                }
            }
            V::Text(t) => write!(f, "{t}"),
            V::List(a) | V::Tuple(a) => {
                let list = matches!(self, V::List(_));
                write!(f, "{}", if list { '[' } else { '(' })?;
                for (i, v) in a.iter().enumerate() {
                    write!(f, "{}", if i > 0 { ", " } else { "" })?;
                    inside(v, f)?;
                }
                write!(f, "{}", if list { "]" } else if a.len() == 1 { ",)" } else { ")" })
            }
            V::Fun(_) => write!(f, "<function>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Some_;
    impl World for Some_ {
        fn name(&self, n: &str) -> Option<V> {
            Some(match n { "layer_height" => V::Float(0.2), "walls" => V::Int(3), "pattern" => V::Text("grid".into()), "on" => V::Is(true), _ => return None })
        }
        fn call(&self, n: &str, with: &[V]) -> Option<Is> {
            (n == "extruderValues").then(|| if with.len() == 1 { Ok(V::List(vec![V::Int(200), V::Int(210)].into())) } else { Err(Wrong::Error) })
        }
    }

    fn is(t: &str) -> String {
        match read(t) { None => "?".into(), Some(e) => match work(&e, &Some_) { Ok(v) => v.to_string(), Err(Wrong::Error) => "!".into(), Err(Wrong::Strange(x)) => format!("strange {x}") } }
    }

    #[test]
    fn computes_as_python_does() {
        // The right side is what Python 3.13 says.
        for (t, v) in [
            ("1 + 2 * 3 - 4 / 2", "5.0"), ("2 ** 3 ** 2", "512"), ("-2 ** 2", "-4"), ("2 ** -1", "0.5"), ("7 // 2, -7 // 2, 7 // -2, -7 // -2", "(3, -4, -4, 3)"),
            ("7 % 3, -7 % 3, 7 % -3, -7 % -3", "(1, 2, -2, -1)"), ("5.5 // 2, -5.5 % 2, 5.5 % -2", "(2.0, 0.5, -0.5)"), ("0.2 % layer_height", "0.0"), ("0.6 % 0.2", "0.19999999999999996"),
            ("0.1 + 0.2", "0.30000000000000004"), ("1e16, 1e15, 0.0001, 0.00001, 1.5e-7, 100.0", "(1e+16, 1000000000000000.0, 0.0001, 1e-05, 1.5e-07, 100.0)"),
            ("round(0.5), round(1.5), round(2.5), round(2.675, 2), round(0.125, 2), round(1.0, 1), round(3, 2), round(1250.0, -2), round(-1251.5, -2)", "(0, 2, 2, 2.67, 0.12, 1.0, 3, 1200.0, -1300.0)"),
            ("math.ceil(0.8 / layer_height), math.ceil(1), math.floor(-0.5), int(-2.7), int('4')", "(4, 1, -1, -2, 4)"),
            ("'a' if walls > 2 and on else 'b'", "a"), ("0 or 'x'", "x"), ("1 and 0.0", "0.0"), ("not on", "False"), ("not walls == 4", "True"),
            ("1 < walls <= 3", "True"), ("3 < walls < missing", "False"), ("pattern in ('grid', 'lines')", "True"), ("pattern not in ['cross']", "True"), ("'ri' in pattern", "True"), ("1 == 1.0, True == 1, '1' == 1", "(True, True, False)"),
            ("max(extruderValues('x')), min(3, 1.5, 2), sum([0.1] * 3), len('abc')", "(210, 1.5, 0.30000000000000004, 3)"),
            ("min(['skirt', 'brim'], key=('raft', 'brim', 'skirt').index)", "brim"), ("any(v > 205 for v in extruderValues('x'))", "True"), ("[v * 2 for v in [1, 2, 3] if v != 2]", "[2, 6]"),
            ("extruderValues('x')[1], extruderValues('x')[-2]", "(210, 200)"), ("list(map(float, extruderValues('x')))", "[200.0, 210.0]"), ("['a', \"it's\", 1.0, None, (1,)]", "['a', \"it's\", 1.0, None, (1,)]"),
            ("math.sqrt(2) * math.pi", "4.442882938158366"), ("math.degrees(math.atan(1))", "45.0"), ("on + 1, on * 2.5", "(2, 2.5)"), ("[] if on else [1]", "[]"), ("(1 + 2) * 3", "9"), ("5 if 1 else 6 if 0 else 7", "5"),
            // Python stops with an error.
            ("1 / 0", "!"), ("missing + 1", "!"), ("'a' + 1", "!"), ("1 < 'a'", "!"), ("max([])", "!"), ("extruderValues('x')[5]", "!"), ("math.sqrt(-1)", "!"),
            // Not a formula, or none for here.
            ("1 +", "?"), ("(1", "?"), ("a b", "?"), ("02", "?"), ("", "?"), ("'a", "?"), ("lambda x: x", "?"), ("open('x')", "strange open"), ("__import__('os')", "strange __import__"), ("math.gamma(1)", "strange math.gamma"),
        ] {
            assert_eq!(is(t), v, "{t}");
        }
        for long in ["(", "-", "not ", "[", "1+", "1 if 1 else ", "f("] {
            let _ = is(&long.repeat(50_000));
        }
        assert_eq!((is(&format!("{}1", "1+".repeat(300))), is(&format!("{}1", "1+".repeat(5_000)))), ("301".into(), "?".into()));
    }

    #[test]
    fn a_harmful_formula_ends_soon() {
        let began = std::time::Instant::now();
        let deep = |one: &str, n: usize| (0..n).fold("[1, 2, 3, 4, 5, 6, 7, 8, 9]".to_string(), |t, _| one.replace('@', &t));
        for t in [
            "'a' * 90000 * 90000".to_string(), "[1] * 90000 * 90000 * 90000".into(), deep("[@] * 99", 20), deep("(@ + @)", 5) + &" * 99".repeat(4),
            format!("[1{} if a]", " + sum([b for b in [1] * 9999 if b])".repeat(9)).replace("if a", "for a in [1] * 9999"), deep("str([@] * 50)", 12),
        ] {
            let got = is(&t);
            assert!(got == "?" || got.starts_with("strange"), "{}: {}", t.chars().take(80).collect::<String>(), got.chars().take(80).collect::<String>());
        }
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
    }

    #[test]
    fn plain_values() {
        let is = |t: &str| V::literal(t).map(|v| v.map(|v| v.to_string()));
        assert_eq!(is("[[1, 2.50], [-3, 4]]"), Some(Ok("[[1, 2.5], [-3, 4]]".into())));
        assert_eq!((is("True"), is("0.20")), (Some(Ok("True".into())), Some(Ok("0.2".into()))));
        assert_eq!((is("abc"), is("1 2"), is("")), (Some(Err(Wrong::Error)), None, None));
    }
}
