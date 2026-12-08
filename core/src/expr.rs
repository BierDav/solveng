//! Symbolic expressions: constants with units, free symbols, sums, products, powers, functions, comparisons;
//! kept in a canonical form by `simp`.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dim::Dim;
use crate::linalg::{self, Op};
use crate::num::{Num, Rat};
use crate::parse::Rel;
use crate::units::UnitExpr;

/// A constant: a number (in SI) with its dimension, and how it likes to be shown.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Val {
    pub v: Num,
    // left out where empty: worksheets hold many plain numbers (vectors of samples), and travel as bytes
    #[serde(default, skip_serializing_if = "Dim::is_one")]
    pub d: Dim,
    /// The unit it was written in (7.2 kΩ), for showing it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub u: Option<UnitExpr>,
    /// The number as written in that unit ("7.20").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

impl PartialEq for Val {
    fn eq(&self, o: &Val) -> bool {
        self.d == o.d && self.v.same(o.v)
    }
}

impl Val {
    pub fn num(v: Num) -> Val {
        Val { v, d: Dim::ONE, u: None, raw: None }
    }
    pub fn new(v: Num, d: Dim) -> Val {
        Val { v, d, u: None, raw: None }
    }
    pub fn int(n: i128) -> Val {
        Val::num(Num::int(n))
    }
    pub fn is_zero(&self) -> bool {
        self.v.is_zero()
    }
    pub fn is_one(&self) -> bool {
        self.v.is_one() && self.d.is_one()
    }
    pub fn mul(&self, o: &Val) -> Val {
        let u = match (&self.u, &o.u) {
            (Some(a), None) if o.d.is_one() => Some(a.clone()),
            (None, Some(b)) if self.d.is_one() => Some(b.clone()),
            _ => None,
        };
        Val { v: self.v.mul(o.v), d: self.d.mul(&o.d), u, raw: None }
    }
    /// None for different dimensions.
    pub fn add(&self, o: &Val) -> Option<Val> {
        if self.d != o.d {
            return None;
        }
        let u = if self.u == o.u { self.u.clone() } else { None };
        Some(Val { v: self.v.add(o.v), d: self.d.clone(), u, raw: None })
    }
    pub fn neg(&self) -> Val {
        Val { v: self.v.neg(), d: self.d.clone(), u: self.u.clone(), raw: None }
    }
    /// self^e for a dimensionless rational or float e.
    pub fn pow(&self, e: Num) -> Option<Val> {
        let d = if self.d.is_one() {
            Dim::ONE
        } else {
            match e {
                Num::R(r) => self.d.pow(r)?,
                Num::F(x) if x.fract() == 0.0 => self.d.pow(Rat::approx(x, 1)?)?,
                _ => return None,
            }
        };
        let u = match (&self.u, e.as_int()) {
            (Some(u), Some(k)) if (k as i32) as i64 == k => Some(UnitExpr(u.0.iter().map(|(n, p)| (n.clone(), p * k as i32)).collect())),
            _ => None,
        };
        Some(Val { v: self.v.pow(e)?, d, u, raw: None })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Func {
    Exp,
    Ln,
    Log,
    Sin,
    Cos,
    Tan,
    Sinc,
    Cosc,
    Tanc,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Abs,
    Rect,
    Tri,
    Sgn,
    Floor,
    Ceil,
    /// The nearest whole number, halves away from zero: round(2.5) = 3, round(-2.5) = −3.
    Round,
    Factorial,
    /// Real part, imaginary part, complex conjugate and argument (angle) of a complex number.
    Re,
    Im,
    Conj,
    Arg,
    /// Dirac distribution; never evaluated as a pointwise function.
    Dirac,
}

impl Func {
    pub fn of(n: &str) -> Option<Func> {
        Some(match n {
            "exp" => Func::Exp,
            "ln" => Func::Ln,
            "log" => Func::Log,
            "sin" => Func::Sin,
            "cos" => Func::Cos,
            "tan" => Func::Tan,
            "sinc" => Func::Sinc,
            "cosc" => Func::Cosc,
            "tanc" => Func::Tanc,
            "asin" | "arcsin" => Func::Asin,
            "acos" | "arccos" => Func::Acos,
            "atan" | "arctan" => Func::Atan,
            "sinh" => Func::Sinh,
            "cosh" => Func::Cosh,
            "tanh" => Func::Tanh,
            "abs" => Func::Abs,
            "rect" => Func::Rect,
            "tri" => Func::Tri,
            "sgn" => Func::Sgn,
            "floor" => Func::Floor,
            "ceil" => Func::Ceil,
            "round" => Func::Round,
            "factorial" => Func::Factorial,
            "Re" | "re" => Func::Re,
            "Im" | "im" => Func::Im,
            "conj" => Func::Conj,
            "arg" => Func::Arg,
            "dirac" => Func::Dirac,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Func::Exp => "exp",
            Func::Ln => "ln",
            Func::Log => "log",
            Func::Sin => "sin",
            Func::Cos => "cos",
            Func::Tan => "tan",
            Func::Sinc => "sinc",
            Func::Cosc => "cosc",
            Func::Tanc => "tanc",
            Func::Asin => "arcsin",
            Func::Acos => "arccos",
            Func::Atan => "arctan",
            Func::Sinh => "sinh",
            Func::Cosh => "cosh",
            Func::Tanh => "tanh",
            Func::Abs => "abs",
            Func::Rect => "rect",
            Func::Tri => "tri",
            Func::Sgn => "sgn",
            Func::Floor => "floor",
            Func::Ceil => "ceil",
            Func::Round => "round",
            Func::Factorial => "factorial",
            Func::Re => "Re",
            Func::Im => "Im",
            Func::Conj => "conj",
            Func::Arg => "arg",
            Func::Dirac => "dirac",
        }
    }
    pub fn inverse(self) -> Option<Func> {
        Some(match self {
            Func::Exp => Func::Ln,
            Func::Ln => Func::Exp,
            Func::Sin => Func::Asin,
            Func::Cos => Func::Acos,
            Func::Tan => Func::Atan,
            Func::Asin => Func::Sin,
            Func::Acos => Func::Cos,
            Func::Atan => Func::Tan,
            _ => return None,
        })
    }
    /// The value at x, None outside the domain.
    pub fn eval(self, x: f64) -> Option<f64> {
        let r = match self {
            Func::Exp => x.exp(),
            Func::Ln if x > 0.0 => x.ln(),
            Func::Log if x > 0.0 => x.log10(),
            Func::Sinc | Func::Cosc | Func::Tanc => crate::eval::cardinal(self, crate::complex::Z::real(x)).0.re,
            Func::Sin => x.sin(),
            Func::Cos => x.cos(),
            Func::Tan if x.cos() != 0.0 => x.tan(),
            Func::Asin if x.abs() <= 1.0 => x.asin(),
            Func::Acos if x.abs() <= 1.0 => x.acos(),
            Func::Atan => x.atan(),
            Func::Sinh => x.sinh(),
            Func::Cosh => x.cosh(),
            Func::Tanh => x.tanh(),
            Func::Abs => x.abs(),
            Func::Rect => if x.abs() < 0.5 { 1.0 } else if x.abs() == 0.5 { 0.5 } else { 0.0 },
            Func::Tri => (1.0 - x.abs()).max(0.0),
            Func::Sgn => if x == 0.0 { 0.0 } else { x.signum() },
            Func::Floor => x.floor(),
            Func::Ceil => x.ceil(),
            Func::Round => x.round(),
            Func::Factorial if (0.0..=170.0).contains(&x) && x.fract() == 0.0 => (1..=x as u32).fold(1.0, |a, b| a * b as f64),
            Func::Re | Func::Conj => x,
            Func::Im => 0.0,
            Func::Arg if x < 0.0 => std::f64::consts::PI,
            Func::Arg if x > 0.0 => 0.0,
            _ => return None,
        };
        (r.is_finite()).then_some(r)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    C(Val),
    Sym(String),
    Pi,
    E,
    /// The imaginary unit.
    I,
    /// A constant of an identity the engine knows nothing more about: kept by its identity, calculated with its
    /// expression (speed-of-light, 299792458 m/s).
    Const(String, Box<Expr>),
    Vector(Vec<Expr>),
    /// A matrix of more than one column, row by row (one column is a `Vector`).
    Matrix(Vec<Vec<Expr>>),
    /// A matrix operation, evaluated once its arguments are matrices: det(A), A^T, lsolve(A, b).
    Op(Op, Vec<Expr>),
    Add(Vec<Expr>),
    Mul(Vec<Expr>),
    Pow(Box<Expr>, Box<Expr>),
    F(Func, Box<Expr>),
    /// Ordered value/condition pairs; only the first matching value is evaluated.
    Cases(Vec<(Expr, Expr)>),
    /// An unspecified function, resolved when its definition becomes available.
    Call(String, Vec<Expr>),
    /// a = b < c: 1 where all hold, else 0.
    Cmp(Vec<Expr>, Vec<Rel>),
    /// number(e, u): e's value in the unit u as a plain number (u's factor, its dimension, which e must have,
    /// and u as written).
    Number(Box<Expr>, Num, Dim, UnitExpr),
    Sum(Box<Expr>, String, Box<Expr>, Box<Expr>),
    Integral(Box<Expr>, String, Box<Expr>, Box<Expr>),
    Derivative(Box<Expr>, String),
    /// An unresolved primitive in a local variable, evaluated at the third argument.
    Antiderivative(Box<Expr>, String, Box<Expr>),
    /// Substitute after a formal derivative has been resolved, preserving its variable.
    Subs(Box<Expr>, String, Box<Expr>),
    /// An algorithmically evaluable causal inverse, with a bound transform variable.
    InverseLaplace(Box<Expr>, String, Box<Expr>),
    /// A numerical calculation with local names in its first argument only.
    Numerical(crate::numerics::NumericOp, Vec<String>, Vec<Expr>),
}

pub fn c(v: Num) -> Expr {
    Expr::C(Val::num(v))
}
pub fn int(n: i128) -> Expr {
    c(Num::int(n))
}
pub fn rat(n: i128, d: i128) -> Expr {
    c(Num::R(Rat::new(n, d).unwrap()))
}
pub fn sym(n: &str) -> Expr {
    Expr::Sym(n.to_string())
}
pub fn add(v: Vec<Expr>) -> Expr {
    Expr::Add(v)
}
pub fn mul(v: Vec<Expr>) -> Expr {
    Expr::Mul(v)
}
pub fn pow(a: Expr, b: Expr) -> Expr {
    Expr::Pow(Box::new(a), Box::new(b))
}
pub fn neg(a: Expr) -> Expr {
    mul(vec![int(-1), a])
}
pub fn sub(a: Expr, b: Expr) -> Expr {
    add(vec![a, neg(b)])
}
pub fn div(a: Expr, b: Expr) -> Expr {
    mul(vec![a, pow(b, int(-1))])
}
pub fn sqrt(a: Expr) -> Expr {
    pow(a, rat(1, 2))
}
pub fn func(f: Func, a: Expr) -> Expr {
    Expr::F(f, Box::new(a))
}

impl Expr {
    pub fn is_zero(&self) -> bool {
        matches!(self, Expr::C(v) if v.is_zero())
    }
    pub fn is_one(&self) -> bool {
        matches!(self, Expr::C(v) if v.is_one())
    }
    pub fn as_c(&self) -> Option<&Val> {
        match self {
            Expr::C(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_num(&self) -> Option<Num> {
        match self {
            Expr::C(v) if v.d.is_one() => Some(v.v),
            _ => None,
        }
    }
    pub fn children(&self) -> Vec<&Expr> {
        match self {
            Expr::Numerical(_, _, args) => args.iter().collect(),
            Expr::Cases(v) => v.iter().flat_map(|(value, condition)| [value, condition]).collect(),
            Expr::Vector(v) | Expr::Add(v) | Expr::Mul(v) | Expr::Cmp(v, _) | Expr::Call(_, v) | Expr::Op(_, v) => v.iter().collect(),
            Expr::Matrix(rs) => rs.iter().flatten().collect(),
            Expr::Pow(a, b) | Expr::Subs(a, _, b) | Expr::InverseLaplace(a, _, b) | Expr::Antiderivative(a, _, b) => vec![a, b],
            Expr::Integral(body, _, lo, hi) | Expr::Sum(body, _, lo, hi) => vec![body, lo, hi],
            Expr::F(_, a) | Expr::Number(a, ..) | Expr::Derivative(a, _) => vec![a],
            _ => vec![],
        }
    }
    pub fn map(&self, f: &mut impl FnMut(&Expr) -> Expr) -> Expr {
        match self {
            Expr::Cases(v) => Expr::Cases(v.iter().map(|(value, condition)| (f(value), f(condition))).collect()),
            Expr::Numerical(op, vars, args) => Expr::Numerical(*op, vars.clone(), args.iter().map(&mut *f).collect()),
            Expr::Call(n, v) => Expr::Call(n.clone(), v.iter().map(&mut *f).collect()),
            Expr::Vector(v) => Expr::Vector(v.iter().map(&mut *f).collect()),
            Expr::Matrix(rs) => Expr::Matrix(rs.iter().map(|r| r.iter().map(&mut *f).collect()).collect()),
            Expr::Op(op, v) => Expr::Op(*op, v.iter().map(&mut *f).collect()),
            Expr::Add(v) => Expr::Add(v.iter().map(&mut *f).collect()),
            Expr::Mul(v) => Expr::Mul(v.iter().map(&mut *f).collect()),
            Expr::Cmp(v, r) => Expr::Cmp(v.iter().map(&mut *f).collect(), r.clone()),
            Expr::Pow(a, b) => pow(f(a), f(b)),
            Expr::F(g, a) => func(*g, f(a)),
            Expr::Derivative(a, x) => Expr::Derivative(Box::new(f(a)), x.clone()),
            Expr::Subs(a, x, by) => Expr::Subs(Box::new(f(a)), x.clone(), Box::new(f(by))),
            Expr::InverseLaplace(a, x, by) => Expr::InverseLaplace(Box::new(f(a)), x.clone(), Box::new(f(by))),
            Expr::Antiderivative(a, x, by) => Expr::Antiderivative(Box::new(f(a)), x.clone(), Box::new(f(by))),
            Expr::Number(a, k, d, u) => Expr::Number(Box::new(f(a)), *k, d.clone(), u.clone()),
            Expr::Sum(a, v, lo, hi) => Expr::Sum(Box::new(f(a)), v.clone(), Box::new(f(lo)), Box::new(f(hi))),
            Expr::Integral(a, v, lo, hi) => Expr::Integral(Box::new(f(a)), v.clone(), Box::new(f(lo)), Box::new(f(hi))),
            e => e.clone(),
        }
    }
    /// Free symbols, in the order they first appear.
    pub fn syms(&self) -> Vec<String> {
        let mut out = vec![];
        self.syms_into(&mut out);
        out
    }
    fn syms_into(&self, out: &mut Vec<String>) {
        if let Expr::Numerical(_, vars, args) = self {
            for n in args[0].syms().into_iter().filter(|n| !vars.contains(n)).chain(args[1..].iter().flat_map(Expr::syms)) {
                if !out.contains(&n) { out.push(n); }
            }
            return;
        }
        if let Expr::Subs(body, var, by) | Expr::InverseLaplace(body, var, by) | Expr::Antiderivative(body, var, by) = self {
            for n in body.syms().into_iter().filter(|n| n != var).chain(by.syms()) {
                if !out.contains(&n) { out.push(n); }
            }
            return;
        }
        if let Expr::Integral(body, var, lo, hi) | Expr::Sum(body, var, lo, hi) = self {
            for n in body.syms().into_iter().filter(|n| n != var).chain(lo.syms()).chain(hi.syms()) {
                if !out.contains(&n) { out.push(n); }
            }
            return;
        }
        if let Expr::Sym(n) = self {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        for c in self.children() {
            c.syms_into(out);
        }
    }
    pub fn has(&self, x: &str) -> bool {
        match self {
            Expr::Numerical(..) | Expr::Sum(..) | Expr::Integral(..) | Expr::Subs(..) | Expr::InverseLaplace(..) | Expr::Antiderivative(..) => self.syms().iter().any(|n| n == x),
            Expr::Sym(n) => n == x,
            _ => self.children().iter().any(|c| c.has(x)),
        }
    }
    pub fn subst(&self, x: &str, by: &Expr) -> Expr {
        match self {
            Expr::Numerical(..) | Expr::Sum(..) | Expr::Integral(..) | Expr::Derivative(..) | Expr::Subs(..) | Expr::InverseLaplace(..) | Expr::Antiderivative(..) => self.subst_all(&BTreeMap::from([(x.to_string(), by.clone())])),
            Expr::Sym(n) if n == x => by.clone(),
            _ => self.map(&mut |c| c.subst(x, by)),
        }
    }
    pub fn subst_all(&self, m: &BTreeMap<String, Expr>) -> Expr {
        match self {
            Expr::Numerical(op, vars, args) => {
                // Reuse the integral's capture-avoiding substitution for a
                // nested scope over every local variable. Bounds remain outer.
                let mut scope = args[0].clone();
                for v in vars.iter().rev() { scope = Expr::Integral(Box::new(scope), v.clone(), Box::new(int(0)), Box::new(int(0))); }
                scope = scope.subst_all(m);
                let mut names = vec![];
                for _ in vars {
                    let Expr::Integral(body, v, _, _) = scope else { unreachable!() };
                    names.push(v); scope = *body;
                }
                let mut values = vec![scope];
                values.extend(args[1..].iter().map(|a| a.subst_all(m)));
                Expr::Numerical(*op, names, values)
            }
            Expr::Sum(a, v, lo, hi) => {
                let scope = Expr::Integral(a.clone(), v.clone(), lo.clone(), hi.clone()).subst_all(m);
                let Expr::Integral(a, v, lo, hi) = scope else { unreachable!() };
                Expr::Sum(a, v, lo, hi)
            }
            Expr::Integral(a, v, lo, hi) => {
                let mut local = m.clone();
                local.remove(v);
                let mut body = (**a).clone();
                let mut var = v.clone();
                if local.iter().any(|(key, by)| body.has(key) && by.has(v)) {
                    let mut i = 0;
                    loop {
                        let fresh = format!("{v}_integral{i}");
                        if !self.has(&fresh) && !local.values().any(|by| by.has(&fresh)) {
                            body = body.subst(v, &sym(&fresh));
                            var = fresh;
                            break;
                        }
                        i += 1;
                    }
                }
                Expr::Integral(Box::new(body.subst_all(&local)), var, Box::new(lo.subst_all(m)), Box::new(hi.subst_all(m)))
            }
            Expr::Derivative(_, var) if m.contains_key(var) => {
                // Differentiate first, substitute the evaluation point afterwards.
                let mut local = m.clone();
                let by = local.remove(var).unwrap();
                let scope = Expr::Integral(Box::new(self.clone()), var.clone(), Box::new(int(0)), Box::new(int(0))).subst_all(&local);
                let Expr::Integral(body, var, _, _) = scope else { unreachable!() };
                Expr::Subs(body, var, Box::new(by))
            }
            Expr::Antiderivative(body, var, by) => {
                let scope = Expr::Integral(body.clone(), var.clone(), Box::new(int(0)), by.clone()).subst_all(m);
                let Expr::Integral(body, var, _, by) = scope else { unreachable!() };
                Expr::Antiderivative(body, var, by)
            }
            Expr::InverseLaplace(body, var, by) => {
                let scope = Expr::Integral(body.clone(), var.clone(), Box::new(int(0)), by.clone()).subst_all(m);
                let Expr::Integral(body, var, _, by) = scope else { unreachable!() };
                Expr::InverseLaplace(body, var, by)
            }
            Expr::Subs(body, var, by) => {
                // The same capture-avoiding scope as an integral, with `by` outside it.
                let scope = Expr::Integral(body.clone(), var.clone(), Box::new(int(0)), by.clone()).subst_all(m);
                let Expr::Integral(body, var, _, by) = scope else { unreachable!() };
                Expr::Subs(body, var, by)
            }
            Expr::Sym(n) => m.get(n).cloned().unwrap_or_else(|| self.clone()),
            _ => self.map(&mut |c| c.subst_all(m)),
        }
    }
    /// How big it is, for picking the simpler of two forms.
    pub fn size(&self) -> usize {
        1 + self.children().iter().map(|c| c.size()).sum::<usize>()
            + match self {
                // a fraction written out costs: 1/3 is bigger than 3
                Expr::C(v) => match v.v {
                    Num::R(r) if !r.is_int() => 1,
                    _ => 0,
                },
                Expr::Pow(_, b) if b.as_num().is_some_and(|x| x.is_neg()) => 1,
                _ => 0,
            }
    }
    pub fn contains(&self, p: &impl Fn(&Expr) -> bool) -> bool {
        p(self) || self.children().iter().any(|c| c.contains(p))
    }
    /// The symbolic derivative by x (simplified).
    pub fn diff(&self, x: &str) -> Expr {
        simp(&self.d(x))
    }
    fn d(&self, x: &str) -> Expr {
        if let Expr::Vector(_) | Expr::Matrix(_) = self { return self.map(&mut |e| e.d(x)); }
        if !self.has(x) {
            return int(0);
        }
        match self {
            Expr::Sym(_) => int(1),
            Expr::Add(v) => add(v.iter().map(|t| t.d(x)).collect()),
            Expr::Mul(v) => add(
                (0..v.len())
                    .map(|i| mul(v.iter().enumerate().map(|(j, f)| if i == j { f.d(x) } else { f.clone() }).collect()))
                    .collect(),
            ),
            Expr::Pow(a, b) => {
                // Differentiation uses a real independent variable. Extract
                // complete rational powers before applying a singular chain
                // rule, e.g. sqrt(x^4)=x^2 at the otherwise removable origin.
                if let (Expr::Pow(inner, exponent), Some(outer)) = (a.as_ref(), b.as_num().and_then(Num::rat)) {
                    if let Some(n) = exponent.as_num().and_then(Num::as_int) {
                        let names = [x.to_string()].into_iter().collect();
                        if outer.denom() > 1 && n % outer.denom() as i64 == 0
                            && crate::complex::assuming_real(&func(Func::Im, (**inner).clone()), &names).is_zero() {
                            if let Some(power) = (n as i128 / outer.denom()).checked_mul(outer.numer()) {
                                let base = if outer.denom() % 2 == 0 { func(Func::Abs, (**inner).clone()) } else { (**inner).clone() };
                                return pow(base, int(power)).diff(x);
                            }
                        }
                    }
                }
                if !b.has(x) {
                    mul(vec![(**b).clone(), pow((**a).clone(), add(vec![(**b).clone(), int(-1)])), a.d(x)])
                } else {
                    // a^b = exp(b ln a)
                    mul(vec![self.clone(), add(vec![mul(vec![b.d(x), func(Func::Ln, (**a).clone())]), mul(vec![(**b).clone(), a.d(x), pow((**a).clone(), int(-1))])])])
                }
            }
            Expr::Antiderivative(body, var, by) if var == x || !body.has(x) => mul(vec![body.subst(var, by), by.d(x)]),
            Expr::Op(crate::linalg::Op::Atan2, args) if args.len() == 2 => {
                let (y, x_arg) = (&args[0], &args[1]);
                let num = add(vec![
                    mul(vec![neg(y.clone()), x_arg.d(x)]),
                    mul(vec![x_arg.clone(), y.d(x)]),
                ]);
                let den = add(vec![
                    pow(x_arg.clone(), int(2)),
                    pow(y.clone(), int(2)),
                ]);
                div(num, den)
            }
            Expr::Cases(branches) => {
                if branches.iter().all(|(value, _)| !value.has(x)) {
                    return Expr::Derivative(Box::new(self.clone()), x.into());
                }
                piecewise_derivative(self, branches, x)
            },
            Expr::Op(crate::linalg::Op::BesselJ, args) if !args[0].has(x) => mul(vec![rat(1,2), sub(Expr::Op(crate::linalg::Op::BesselJ, vec![sub(args[0].clone(), int(1)), args[1].clone()]), Expr::Op(crate::linalg::Op::BesselJ, vec![add(vec![args[0].clone(), int(1)]), args[1].clone()])), args[1].d(x)]),
            Expr::Op(crate::linalg::Op::Erf, args) => mul(vec![div(int(2), sqrt(Expr::Pi)), func(Func::Exp, neg(pow(args[0].clone(), int(2)))), args[0].d(x)]),
            Expr::Numerical(..) | Expr::Call(..) | Expr::Op(..) | Expr::Derivative(..) | Expr::Subs(..) | Expr::InverseLaplace(..) | Expr::Antiderivative(..) => return Expr::Derivative(Box::new(self.clone()), x.into()),
            Expr::F(f, a) => {
                let a0 = (**a).clone();
                let inner = match f {
                    Func::Exp => func(Func::Exp, a0),
                    Func::Ln => pow(a0, int(-1)),
                    Func::Log => pow(mul(vec![a0, func(Func::Ln, int(10))]), int(-1)),
                    Func::Sinc | Func::Cosc | Func::Tanc => {
                        let numerator = match f {
                            Func::Sinc => sub(func(Func::Cos, a0.clone()), func(*f, a0.clone())),
                            Func::Cosc => sub(func(Func::Sin, a0.clone()), func(*f, a0.clone())),
                            _ => sub(pow(func(Func::Cos, a0.clone()), int(-2)), func(*f, a0.clone())),
                        };
                        Expr::Cases(vec![
                            (if *f == Func::Cosc { rat(1, 2) } else { int(0) }, Expr::Cmp(vec![a0.clone(), int(0)], vec![Rel::Eq])),
                            (div(numerator, a0), int(1)),
                        ])
                    }
                    Func::Sin => func(Func::Cos, a0),
                    Func::Cos => neg(func(Func::Sin, a0)),
                    Func::Tan => pow(func(Func::Cos, a0), int(-2)),
                    Func::Asin => pow(sub(int(1), pow(a0, int(2))), rat(-1, 2)),
                    Func::Acos => neg(pow(sub(int(1), pow(a0, int(2))), rat(-1, 2))),
                    Func::Atan => pow(add(vec![int(1), pow(a0, int(2))]), int(-1)),
                    Func::Sinh => func(Func::Cosh, a0),
                    Func::Cosh => func(Func::Sinh, a0),
                    Func::Tanh => pow(func(Func::Cosh, a0), int(-2)),
                    Func::Tri => {
                        // The pulse is continuous, so its first derivative has no impulses.
                        // Strict intervals leave its three corners undefined, unless a
                        // stationary inner function smooths the corner (tri is Lipschitz).
                        let below = |n| Expr::Cmp(vec![a0.clone(), int(n)], vec![Rel::Lt]);
                        let between = |lo, hi| Expr::Cmp(vec![int(lo), a0.clone(), int(hi)], vec![Rel::Lt, Rel::Lt]);
                        Expr::Cases(vec![
                            (int(0), Expr::Cmp(vec![a.d(x), int(0)], vec![Rel::Eq])),
                            (int(0), below(-1)),
                            (int(1), between(-1, 0)),
                            (int(-1), between(0, 1)),
                            (int(0), Expr::Cmp(vec![a0.clone(), int(1)], vec![Rel::Gt])),
                        ])
                    }
                    // linear: the part (or conjugate) of the derivative, for a real variable
                    Func::Re | Func::Im | Func::Conj => return func(*f, a.d(x)),
                    Func::Rect | Func::Sgn | Func::Floor | Func::Ceil | Func::Round | Func::Factorial | Func::Arg | Func::Dirac => return Expr::Derivative(Box::new(self.clone()), x.into()),
                    Func::Abs => {
                        // A real parameter differentiates |z| through its real and imaginary parts.
                        let names = [x.to_string()].into_iter().collect();
                        let re = crate::complex::assuming_real(&func(Func::Re, a0.clone()), &names);
                        let im = crate::complex::assuming_real(&func(Func::Im, a0.clone()), &names);
                        if im.is_zero() {
                            if let Expr::Pow(_, exponent) = &a0 {
                                if exponent.as_num().and_then(Num::as_int).is_some_and(|n| n > 0 && n % 2 == 0) {
                                    return a.d(x);
                                }
                            }
                        }
                        let numerator = add(vec![mul(vec![re.clone(), re.d(x)]), mul(vec![im.clone(), im.d(x)])]);
                        // The modulus is Lipschitz: a stationary inner path has
                        // derivative zero even when that path passes through 0.
                        return Expr::Cases(vec![
                            (int(0), Expr::Cmp(vec![func(Func::Abs, a.d(x)), int(0)], vec![Rel::Eq])),
                            (div(numerator, func(Func::Abs, a0)), int(1)),
                        ]);
                    },
                };
                mul(vec![inner, a.d(x)])
            }
            // linear: the derivative over the unit, d/dx (e / u)
            Expr::Number(a, k, d, _) => mul(vec![a.d(x), pow(Expr::C(Val::new(*k, d.clone())), int(-1))]),
            Expr::Sum(..) => Expr::Derivative(Box::new(self.clone()), x.into()),
            Expr::Integral(a, v, lo, hi) => {
                // Leibniz: a bound that doesn't move has no term; the body at a fixed (or infinite) bound isn't needed
                let at = |b: &Expr| if b.has(x) { mul(vec![a.subst(v, b), b.d(x)]) } else { int(0) };
                let boundary = sub(at(hi), at(lo));
                if v == x || !a.has(x) { boundary } else { add(vec![boundary, Expr::Integral(Box::new(a.d(x)), v.clone(), lo.clone(), hi.clone())]) }
            }
            _ => int(0),
        }
    }
}

// A removable isolated branch is differentiated through its neighboring limit;
// ordinary branch boundaries require both continuity and matching derivatives.
fn piecewise_derivative(original: &Expr, branches: &[(Expr, Expr)], x: &str) -> Expr {
    use crate::convolution::{breakpoints, inside, resolve, sorted};
    let mut points = vec![];
    if breakpoints(original, x, &mut points).is_none() {
        return Expr::Derivative(Box::new(original.clone()), x.into());
    }
    let points = sorted(points);
    let mut exceptions = vec![];
    for (i, point) in points.iter().enumerate() {
        let at = Expr::C(point.clone());
        let sides = inside(i.checked_sub(1).and_then(|j| points.get(j)), Some(point), point.d.clone())
            .zip(inside(Some(point), points.get(i+1), point.d.clone()))
            .and_then(|(left, right)| Some((resolve(original, x, &left)?, resolve(original, x, &right)?)));
        let derivative = sides.and_then(|(left, right)| {
            let left = analytic_quotients(&left);
            let right = analytic_quotients(&right);
            let lv = local_limit(&left, x, &at)?;
            let rv = local_limit(&right, x, &at)?;
            let pv = simp(&original.subst(x, &at));
            if !simp(&sub(lv.clone(), rv)).is_zero() || !simp(&sub(lv, pv)).is_zero() { return None; }
            let ld = local_limit(&left.diff(x), x, &at)?;
            let rd = local_limit(&right.diff(x), x, &at)?;
            simp(&sub(ld.clone(), rd)).is_zero().then_some(ld)
        });
        exceptions.push((derivative.unwrap_or_else(|| Expr::Cases(vec![])), Expr::Cmp(vec![sym(x), at], vec![Rel::Eq])));
    }
    exceptions.extend(branches.iter().map(|(value, guard)| (value.d(x), guard.clone())));
    Expr::Cases(exceptions)
}

fn analytic_quotients(expression: &Expr) -> Expr {
    let mapped = expression.map(&mut analytic_quotients);
    match mapped {
        Expr::F(f @ (Func::Sinc | Func::Cosc | Func::Tanc), a) => {
            let numerator = match f {
                Func::Sinc => func(Func::Sin, (*a).clone()),
                Func::Cosc => sub(int(1), func(Func::Cos, (*a).clone())),
                _ => func(Func::Tan, (*a).clone()),
            };
            div(numerator, *a)
        }
        other => other,
    }
}

fn local_limit(expression: &Expr, x: &str, at: &Expr) -> Option<Expr> {
    let direct = simp(&expression.subst(x, at));
    if crate::eval::complex_value(&direct).is_ok() { return Some(direct); }
    let (mut numerator, mut denominator) = crate::poly::together(expression);
    // Repeated l'Hopital for removable analytic quotients. Unresolved and
    // nonanalytic limits are kept unsupported rather than guessed numerically.
    for _ in 0..16 {
        let n = simp(&numerator.subst(x, at));
        let d = simp(&denominator.subst(x, at));
        if !d.is_zero() {
            let result = simp(&div(n, d));
            return crate::eval::complex_value(&result).is_ok().then_some(result);
        }
        if !n.is_zero() { return None; }
        numerator = numerator.diff(x); denominator = denominator.diff(x);
    }
    None
}

// ---------- canonical order ----------

fn kind_rank(e: &Expr) -> u8 {
    match e {
        Expr::C(_) => 0,
        Expr::Pi | Expr::E | Expr::I | Expr::Const(..) => 1,
        Expr::Sym(_) => 2,
        Expr::Pow(b, _) if matches!(**b, Expr::Sym(_)) => 2,
        Expr::Pow(..) => 3,
        Expr::F(..) => 4,
        Expr::Add(_) => 5,
        _ => 6,
    }
}

/// The base and exponent of a factor: x^2 → (x, 2), x → (x, 1).
pub fn base_exp(e: &Expr) -> (Expr, Expr) {
    match e {
        Expr::Pow(b, x) => ((**b).clone(), (**x).clone()),
        _ => (e.clone(), int(1)),
    }
}

fn sym_name(e: &Expr) -> Option<&str> {
    match e {
        Expr::Sym(n) => Some(n),
        Expr::Pow(b, _) => sym_name(b),
        _ => None,
    }
}

/// Order of factors in a product: numbers, constants, symbols by name, the rest.
pub fn factor_cmp(a: &Expr, b: &Expr) -> Ordering {
    kind_rank(a).cmp(&kind_rank(b)).then_with(|| match (sym_name(a), sym_name(b)) {
        (Some(x), Some(y)) => name_cmp(x, y),
        _ => format!("{a:?}").cmp(&format!("{b:?}")),
    })
}

fn name_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b))
}

/// The symbols of a term with their (numeric) exponents, for ordering sums.
fn degrees(e: &Expr) -> Vec<(String, f64)> {
    let fs: Vec<&Expr> = match e {
        Expr::Mul(v) => v.iter().collect(),
        _ => vec![e],
    };
    let mut out: Vec<(String, f64)> = vec![];
    for f in fs {
        let (b, x) = base_exp(f);
        if let Expr::Sym(n) = b {
            out.push((n, x.as_num().map(|n| n.f()).unwrap_or(1.0)));
        }
    }
    out.sort_by(|a, b| name_cmp(&a.0, &b.0));
    out
}

/// Order of terms in a sum: like a polynomial, x² + 2x + 1, x + y² + 1 (lexicographic in the symbols' names),
/// constants last.
pub fn term_cmp(a: &Expr, b: &Expr) -> Ordering {
    let (da, db) = (degrees(a), degrees(b));
    let ca = matches!(strip_coef(a).1, None);
    let cb = matches!(strip_coef(b).1, None);
    if ca != cb {
        return ca.cmp(&cb);
    }
    let mut names: Vec<&String> = da.iter().chain(db.iter()).map(|x| &x.0).collect();
    names.sort_by(|a, b| name_cmp(a, b));
    names.dedup();
    for n in names {
        let ea = da.iter().find(|x| &x.0 == n).map(|x| x.1).unwrap_or(0.0);
        let eb = db.iter().find(|x| &x.0 == n).map(|x| x.1).unwrap_or(0.0);
        if ea != eb {
            return eb.total_cmp(&ea);
        }
    }
    format!("{a:?}").cmp(&format!("{b:?}"))
}

/// A term split into its constant factor and the rest (None if it's only a constant).
pub fn strip_coef(e: &Expr) -> (Val, Option<Expr>) {
    match e {
        Expr::C(v) => (v.clone(), None),
        Expr::Mul(fs) => {
            let mut coef = Val::int(1);
            let mut rest = vec![];
            for f in fs {
                match f {
                    Expr::C(v) => coef = coef.mul(v),
                    _ => rest.push(f.clone()),
                }
            }
            let rest = match rest.len() {
                0 => None,
                1 => rest.pop(),
                _ => Some(Expr::Mul(rest)),
            };
            (coef, rest)
        }
        _ => (Val::int(1), Some(e.clone())),
    }
}

fn with_coef(c: Val, rest: Option<Expr>) -> Expr {
    match rest {
        None => Expr::C(c),
        Some(r) if c.is_one() => r,
        Some(Expr::Mul(mut fs)) => {
            fs.insert(0, Expr::C(c));
            Expr::Mul(fs)
        }
        Some(r) => Expr::Mul(vec![Expr::C(c), r]),
    }
}

// ---------- simplification ----------

/// The canonical form: flat sums and products, numbers folded exactly, like terms and equal bases combined,
/// sorted.
pub fn simp(e: &Expr) -> Expr {
    match e {
        Expr::Cases(v) => {
            let mut branches = vec![];
            for (value, condition) in v {
                let condition = simp(condition);
                if let Some(n) = condition.as_num() {
                    if n.is_zero() { continue; }
                    if branches.is_empty() { return simp(value); }
                    branches.push((simp(value), int(1)));
                    break;
                }
                branches.push((simp(value), condition));
            }
            Expr::Cases(branches)
        }
        Expr::C(_) | Expr::Sym(_) | Expr::Pi | Expr::E | Expr::I | Expr::Const(..) => e.clone(),
        Expr::Subs(body, var, by) => {
            let body = simp(body);
            let by = simp(by);
            // a closed form guarded against a removable singularity, at a number: kept, so that the number is
            // evaluated as the variable's value (near the singularity the closed form's parts cancel)
            let guarded = by.syms().is_empty() && crate::calculus::guarded_in(&body, var) && !crate::calculus::at_singularity(&body, var, &by);
            if guarded || body.contains(&|e| matches!(e, Expr::Derivative(..))) {
                Expr::Subs(Box::new(body), var.clone(), Box::new(by))
            } else {
                simp(&body.subst(var, &by))
            }
        }
        Expr::Numerical(op,vars,args) => Expr::Numerical(*op,vars.clone(),args.iter().map(simp).collect()),
        Expr::Call(n, v) => Expr::Call(n.clone(), v.iter().map(simp).collect()),
        Expr::Derivative(a, x) => Expr::Derivative(Box::new(simp(a)), x.clone()),
        Expr::InverseLaplace(a, x, by) => Expr::InverseLaplace(Box::new(simp(a)), x.clone(), Box::new(simp(by))),
        Expr::Antiderivative(a, x, by) => crate::calculus::antiderivative_at(simp(a), x.clone(), simp(by)),
        Expr::Sum(a, v, lo, hi) => crate::calculus::sum(simp(a), v.clone(), simp(lo), simp(hi)),
        Expr::Integral(a, v, lo, hi) => crate::calculus::integral(simp(a), v.clone(), simp(lo), simp(hi)),
        Expr::Vector(v) => Expr::Vector(v.iter().map(simp).collect()),
        Expr::Matrix(rs) => linalg::matrix(rs.iter().map(|r| r.iter().map(simp).collect()).collect()),
        // under the arrow, arithmetic on arrays is elementwise: the body isn't simplified as written
        Expr::Op(linalg::Op::Vectorize, v) => linalg::vectorize(&v[0]),
        Expr::Op(op, v) => linalg::apply(*op, v.iter().map(simp).collect()),
        Expr::Add(v) => simp_add(v.iter().map(simp).collect()),
        Expr::Mul(v) => simp_mul(linalg::factors(v)),
        Expr::Pow(a, b) => simp_pow(simp(a), simp(b)),
        Expr::F(f, a) => simp_f(*f, simp(a)),
        Expr::Cmp(v, r) => simp_cmp(v.iter().map(simp).collect(), r.clone()),
        Expr::Number(a, k, d, u) => {
            let a = simp(a);
            match &a {
                Expr::C(v) if v.d == *d && !k.is_zero() => Expr::C(Val::num(v.v.div(*k).unwrap())),
                _ => Expr::Number(Box::new(a), *k, d.clone(), u.clone()),
            }
        }
    }
}

// Keep known undefined operands visible to evaluation, even under annihilating identities.
fn undefined(e: &Expr) -> bool {
    e.contains(&|e| match e {
        Expr::Pow(b, x) => x.as_num().is_some_and(|n| n.is_neg())
            && (b.is_zero() || (linalg::is_array(b) && linalg::problem(e).is_some())),
        Expr::F(Func::Ln | Func::Log, a) => a.is_zero(),
        _ => false,
    })
}

fn simp_add(v: Vec<Expr>) -> Expr {
    if v.iter().any(undefined) { return Expr::Add(v); }
    let mut flat = vec![];
    for t in v {
        match t {
            Expr::Add(ts) => flat.extend(ts),
            t => flat.push(t),
        }
    }
    if flat.iter().any(linalg::is_array) {
        return linalg::add(flat);
    }
    // like terms: equal rest, coefficients of one dimension
    let mut groups: Vec<(Option<Expr>, Val)> = vec![];
    for t in flat {
        let (c, r) = strip_coef(&t);
        match groups.iter_mut().find(|g| g.0 == r && g.1.d == c.d) {
            Some(g) => g.1 = g.1.add(&c).unwrap(),
            None => groups.push((r, c)),
        }
    }
    // constants of one unit that cancel are 0 of that unit (1 s − 1 s is 0 s, not a plain 0)
    let zero = match groups.first() {
        Some((None, c)) if groups.iter().all(|(r, g)| r.is_none() && g.d == c.d && g.is_zero()) && !c.d.is_one() => Some(c.d.clone()),
        _ => None,
    };
    if let Some(d) = zero {
        return Expr::C(Val::new(Num::ZERO, d));
    }
    let mut ts: Vec<Expr> = groups
        .into_iter()
        // Dimensioned zeros still participate in unit validation.
        .filter(|(_, c)| !c.is_zero() || !c.d.is_one())
        .map(|(r, c)| match r {
            None => Expr::C(c),
            Some(r) => simp_mul(vec![Expr::C(c), r]),
        })
        .collect();
    ts.sort_by(term_cmp);
    match ts.len() {
        0 => int(0),
        1 => ts.pop().unwrap(),
        _ => Expr::Add(ts),
    }
}

fn simp_mul(v: Vec<Expr>) -> Expr {
    if v.iter().any(undefined) { return Expr::Mul(v); }
    let mut flat = vec![];
    for f in v {
        match f {
            Expr::Mul(fs) => flat.extend(fs),
            f => flat.push(f),
        }
    }
    // arrays don't commute: they're multiplied in their order before anything is sorted
    if flat.iter().any(linalg::is_array) {
        return linalg::mul(flat);
    }
    let mut coef = Val::int(1);
    // base → exponent
    let mut bases: Vec<(Expr, Expr)> = vec![];
    for f in flat {
        if let Expr::C(v) = &f {
            coef = coef.mul(v);
            continue;
        }
        let (b, x) = base_exp(&f);
        // a number to a power that isn't exact stays: √2
        match bases.iter_mut().find(|g| g.0 == b) {
            Some(g) => g.1 = simp_add(vec![g.1.clone(), x]),
            None => bases.push((b, x)),
        }
    }
    let mut fs = vec![];
    for (b, x) in bases {
        match simp_pow(b, x) {
            Expr::C(v) => coef = coef.mul(&v),
            Expr::Mul(inner) => {
                for f in inner {
                    match f {
                        Expr::C(v) => coef = coef.mul(&v),
                        f => fs.push(f),
                    }
                }
            }
            f => fs.push(f),
        }
    }
    if coef.is_zero() {
        // Binding-backed units are factors too: 0 · m retains the meter dimension.
        let product = Expr::Mul(std::iter::once(Expr::C(coef.clone())).chain(fs.iter().cloned()).collect());
        if let Ok(Some(d)) = crate::eval::dim_of(&product, &|_| None) {
            return Expr::C(Val::new(Num::ZERO, d));
        }
        return product;
    }
    // equal bases may have come together again (√2·√2): one more round if anything repeats
    let n = fs.len();
    let mut seen: Vec<Expr> = vec![];
    let mut again = false;
    for f in &fs {
        let b = base_exp(f).0;
        if seen.contains(&b) {
            again = true;
        }
        seen.push(b);
    }
    if again && n > 1 {
        let mut v = vec![Expr::C(coef)];
        v.extend(fs);
        return simp_mul(v);
    }
    // complex constants are numbers: (1 + 2i)(3 − i) is 5 + 5i, 2i·3i is −6; not with an infinite or NaN factor
    // (∞·i has no parts: ∞·0 is NaN, and the product would be folded again and again)
    if coef.v.f().is_finite() && fs.iter().any(crate::complex::is_complex) {
        let mut z = crate::complex::CVal::real(coef);
        fs.retain(|f| match crate::complex::parts(f).filter(|_| crate::complex::is_complex(f)) {
            Some(p) => { z = z.mul(&p); false }
            None => true,
        });
        if fs.is_empty() {
            return crate::complex::expr(z);
        }
        if z.re.v.is_zero() {
            coef = z.im;
            fs.push(Expr::I);
        } else if z.im.v.is_zero() {
            coef = z.re;
        } else {
            coef = Val::int(1);
            fs.push(crate::complex::expr(z));
        }
    }
    fs.sort_by(factor_cmp);
    if fs.is_empty() {
        return Expr::C(coef);
    }
    // a constant times a sum stays a product: 2 (x + 1)
    with_coef(coef, Some(if fs.len() == 1 { fs.pop().unwrap() } else { Expr::Mul(fs) }))
}

fn simp_pow(b: Expr, x: Expr) -> Expr {
    if undefined(&b) || undefined(&x) { return pow(b, x); }
    if linalg::is_array(&b) {
        return linalg::pow(b, x);
    }
    if x.is_zero() {
        return int(1);
    }
    if x.is_one() {
        return b;
    }
    if b.is_one() {
        return b;
    }
    // whole powers of i and of complex constants, exactly: i² = −1, (1 + i)² = 2i, 1/(1 + i) = (1 − i)/2
    if let Some(n) = x.as_num().filter(|n| n.is_int()).and_then(Num::as_int) {
        if b == Expr::I {
            return match n.rem_euclid(4) {
                0 => int(1),
                1 => Expr::I,
                2 => int(-1),
                _ => Expr::Mul(vec![int(-1), Expr::I]),
            };
        }
        if crate::complex::is_complex(&b) && n.abs() <= 256 {
            if let Some(z) = crate::complex::parts(&b).and_then(|z| z.powi(n)) {
                return crate::complex::expr(z);
            }
        }
    }
    // a negative number to a power of halves has no real value: (−a)^(p/2) = a^(p/2) · i^p, √−4 = 2i
    if let (Expr::C(bv), Some(Num::R(xr))) = (&b, x.as_num()) {
        if bv.v.is_neg() && xr.denom() == 2 {
            let i = simp_pow(Expr::I, int(xr.numer()));
            return simp_mul(vec![simp_pow(Expr::C(bv.neg()), x.clone()), i]);
        }
    }
    // the principal square root of a complex constant, where it is exact: √(2i) = 1 + i
    if x.as_num().is_some_and(|n| n.same(Num::R(Rat::new(1, 2).unwrap()))) && crate::complex::is_complex(&b) {
        if let Some(z) = crate::complex::parts(&b).and_then(|z| z.sqrt()) {
            return crate::complex::expr(z);
        }
    }
    // e^(iθ) on the axes: e^(iπ) = −1, e^(iπ/2) = i
    if b == Expr::E {
        if let Some(z) = euler(&x) {
            return z;
        }
    }
    if let (Expr::C(bv), Some(xn)) = (&b, x.as_num()) {
        if bv.is_zero() && !xn.is_neg() {
            return b;
        }
        // exact, or a float base: the value; a rational base to a non-exact power stays (√2)
        if let Some(r) = bv.pow(xn) {
            if r.v.is_exact() || !bv.v.is_exact() || !xn.is_exact() || (bv.v.is_neg() && xn.rat().is_some_and(|r| r.denom() % 2 == 1)) {
                return Expr::C(r);
            }
        }
        // √8 = 2√2: the largest exact factor comes out
        if let (Num::R(br), Num::R(xr)) = (bv.v, xn) {
            if bv.d.is_one() && !xr.is_int() && br.numer() > 0 && br.is_int() && xr.denom() == 2 {
                let n = br.numer();
                let mut k = 1i128;
                let mut i = 2i128;
                while i * i <= n && i < 10000 {
                    if (n / k) % (i * i) == 0 {
                        k *= i * i;
                    } else {
                        i += 1;
                    }
                }
                if k > 1 {
                    let out = simp_pow(Expr::C(Val::num(Num::R(Rat::int(k)))), x.clone());
                    let rest = simp_pow(Expr::C(Val::num(Num::R(Rat::int(n / k)))), x);
                    return simp_mul(vec![out, rest]);
                }
            }
        }
    }
    match b {
        // (x^a)^b = x^(ab) for whole b, or when a·b keeps the sign (√(x²) is |x|, left alone)
        Expr::Pow(bb, a) if x.as_num().is_some_and(|n| n.is_int()) => {
            simp_pow(*bb, simp_mul(vec![*a, x]))
        }
        // (a b)^n = a^n b^n for whole n
        Expr::Mul(fs) if x.as_num().is_some_and(|n| n.is_int()) => simp_mul(fs.into_iter().map(|f| simp_pow(f, x.clone())).collect()),
        // a constant with a unit to a whole power
        Expr::F(Func::Exp, a) => simp_f(Func::Exp, simp_mul(vec![*a, x])),
        b => pow(b, x),
    }
}

fn simp_f(f: Func, a: Expr) -> Expr {
    if linalg::is_array(&a) {
        return linalg::func(f, a);
    }
    if let Expr::F(Func::Asin, inner) = &a {
        if f == Func::Sin { return (**inner).clone(); }
    }
    if f == Func::Exp {
        if let Some(z) = euler(&a) {
            return z;
        }
    }
    if let Some(q) = pi_multiple(&a) {
        if matches!(f, Func::Tan | Func::Tanc) && q.denom() == 2 {
            return div(int(1), int(0));
        }
        if matches!(f, Func::Sin | Func::Cos | Func::Tan) {
            if let Some(v) = unit_circle(f, q) {
                return v;
            }
        }
        match f {
            Func::Sinc => {
                if q.is_int() && !q.is_zero() {
                    return int(0);
                }
                if q == Rat::new(1, 2).unwrap() || q == Rat::new(-1, 2).unwrap() {
                    return simp(&div(int(2), Expr::Pi));
                }
            }
            Func::Tanc => {
                if q.is_int() {
                    return if q.is_zero() { int(1) } else { int(0) };
                }
            }
            Func::Cosc => {
                if q.is_zero() {
                    return int(0);
                }
            }
            _ => {}
        }
    }
    // parts of constants, exactly: Re(1 + 2i) = 1, |3 + 4i| = 5, arg(−2) = π
    if let Some(z) = crate::complex::parts(&a) {
        let zero = Val::new(Num::ZERO, z.re.d.clone());
        match f {
            Func::Re => return Expr::C(z.re),
            Func::Im => return Expr::C(z.im),
            Func::Conj => return crate::complex::expr(crate::complex::CVal { re: z.re, im: z.im.neg() }),
            Func::Abs if !z.is_real() => {
                let m2 = z.re.mul(&z.re).add(&z.im.mul(&z.im)).unwrap_or(zero);
                return simp_pow(Expr::C(m2), rat(1, 2));
            }
            Func::Arg => {
                let (re, im) = (z.re.v, z.im.v);
                let axis = if im.is_zero() && !re.is_zero() {
                    Some(if re.is_neg() { Expr::Pi } else { int(0) })
                } else if re.is_zero() && !im.is_zero() {
                    Some(mul(vec![rat(if im.is_neg() { -1 } else { 1 }, 2), Expr::Pi]))
                } else { None };
                if let Some(v) = axis {
                    return simp(&v);
                }
            }
            _ => {}
        }
    }
    if matches!(f, Func::Re | Func::Im | Func::Conj) {
        return crate::complex::projection(f, &a);
    }
    // exp(ln x) = x for nonzero x; ln(exp x) has a principal-branch restriction.
    if let Expr::F(g, inner) = &a {
        if f == Func::Exp && *g == Func::Ln && !inner.is_zero() {
            return (**inner).clone();
        }
        if f == Func::Abs && *g == Func::Abs {
            return a;
        }
    }
    // the principal logarithm of a negative number: ln(−a) = ln a + iπ
    if f == Func::Ln {
        if let Expr::C(v) = &a {
            if v.v.is_neg() && v.d.is_one() {
                return simp(&add(vec![func(Func::Ln, Expr::C(v.neg())), mul(vec![Expr::I, Expr::Pi])]));
            }
        }
    }
    if f == Func::Ln && a == Expr::E {
        return int(1);
    }
    if f == Func::Ln {
        if let Expr::Pow(b, x) = &a {
            if **b == Expr::E {
                return (**x).clone();
            }
        }
    }
    if let Some(n) = a.as_num() {
        let exact = |r: Num| Expr::C(Val::num(r));
        if let Some(r) = n.rat() {
            match (f, r.numer(), r.denom()) {
                (Func::Asin, 0, 1) => return exact(Num::ZERO),
                (Func::Asin, 1, 1) => return simp(&mul(vec![rat(1, 2), Expr::Pi])),
                (Func::Asin, -1, 1) => return simp(&mul(vec![rat(-1, 2), Expr::Pi])),
                (Func::Asin, 1, 2) => return simp(&mul(vec![rat(1, 6), Expr::Pi])),
                (Func::Asin, -1, 2) => return simp(&mul(vec![rat(-1, 6), Expr::Pi])),

                (Func::Acos, 1, 1) => return exact(Num::ZERO),
                (Func::Acos, 0, 1) => return simp(&mul(vec![rat(1, 2), Expr::Pi])),
                (Func::Acos, -1, 1) => return Expr::Pi,
                (Func::Acos, 1, 2) => return simp(&mul(vec![rat(1, 3), Expr::Pi])),
                (Func::Acos, -1, 2) => return simp(&mul(vec![rat(2, 3), Expr::Pi])),

                (Func::Atan, 0, 1) => return exact(Num::ZERO),
                (Func::Atan, 1, 1) => return simp(&mul(vec![rat(1, 4), Expr::Pi])),
                (Func::Atan, -1, 1) => return simp(&mul(vec![rat(-1, 4), Expr::Pi])),
                _ => {}
            }
        }
        match (f, n) {
            (Func::Cosc | Func::Sin | Func::Tan | Func::Asin | Func::Atan | Func::Sinh | Func::Tanh, x) if x.is_zero() => return exact(Num::ZERO),
            (Func::Sinc | Func::Tanc | Func::Cos | Func::Cosh | Func::Exp, x) if x.is_zero() => return exact(Num::ONE),
            (Func::Ln, x) if x.is_one() => return exact(Num::ZERO),
            (Func::Log, Num::R(r)) if r.is_int() && r.numer() > 0 => {
                let mut k = r.numer();
                let mut e = 0;
                while k % 10 == 0 {
                    k /= 10;
                    e += 1;
                }
                if k == 1 {
                    return exact(Num::int(e));
                }
            }
            (Func::Abs, x) => return exact(x.abs()),
            (Func::Rect, x) => return exact(if x.abs().cmp(Num::R(Rat::new(1, 2).unwrap())) == Ordering::Less { Num::ONE } else if x.abs().cmp(Num::R(Rat::new(1, 2).unwrap())) == Ordering::Equal { Num::R(Rat::new(1, 2).unwrap()) } else { Num::ZERO }),
            (Func::Tri, x) => return exact(if x.abs().cmp(Num::ONE) == Ordering::Less { Num::ONE.sub(x.abs()) } else { Num::ZERO }),
            (Func::Sgn, x) => return exact(if x.is_zero() { Num::ZERO } else if x.is_neg() { Num::int(-1) } else { Num::ONE }),
            (Func::Floor, Num::R(r)) => return int(r.numer().div_euclid(r.denom())),
            (Func::Ceil, Num::R(r)) => {
                let q = r.numer().div_euclid(r.denom());
                return int(q + i128::from(r.numer().rem_euclid(r.denom()) != 0));
            },
            // halves away from zero: the floor of |x| + 1/2, with the sign of x
            (Func::Round, Num::R(r)) => {
                let (n, d) = (r.numer().unsigned_abs(), r.denom().unsigned_abs());
                if let Some(q) = n.checked_mul(2).and_then(|n2| n2.checked_add(d)).map(|t| t / (2 * d)).and_then(|q| i128::try_from(q).ok()) {
                    return int(if r.is_neg() { -q } else { q });
                }
            }
            (Func::Factorial, x) if x.as_int().is_some_and(|k| (0..=33).contains(&k)) => return int((1..=x.as_int().unwrap() as i128).product()),
            (_, Num::F(x)) => {
                if let Some(y) = f.eval(x) {
                    return exact(Num::F(y));
                }
            }
            _ => {}
        }
    }
    if f == Func::Abs {
        // |z^n| = |z|^n for integer n, including reciprocals (z != 0).
        // Keep complex exponents inside: their magnitude also depends on arg(z).
        if let Expr::Pow(base, exponent) = &a {
            if exponent.as_num().is_some_and(|n| n.is_int()) {
                return simp_pow(simp_f(Func::Abs, (**base).clone()), (**exponent).clone());
            }
        }
        if let Expr::C(v) = &a {
            return Expr::C(Val { v: v.v.abs(), ..v.clone() });
        }
    }
    func(f, a)
}

/// q for an angle q·π with q rational: π, π/2, 3π/4.
fn pi_multiple(e: &Expr) -> Option<Rat> {
    match e {
        Expr::Pi => Some(Rat::ONE),
        Expr::Mul(fs) if fs.len() == 2 && fs[1] == Expr::Pi => fs[0].as_num()?.rat(),
        _ => None,
    }
}

/// sin, cos and tan exactly at multiples of 30° and 45°: sin(π/6) = 1/2, cos(π/4) = √2/2, tan(π) = 0.
fn unit_circle(f: Func, q: Rat) -> Option<Expr> {
    // the angle in steps of 15°
    let steps = q.mul(Rat::int(12))?;
    if !steps.is_int() {
        return None;
    }
    let sin = |n: i128| -> Option<Expr> {
        let n = n.rem_euclid(24);
        let sign = if n >= 12 { -1 } else { 1 };
        let m = n % 12;
        let r = if m > 6 { 12 - m } else { m };
        let v = match r {
            0 => int(0),
            2 => rat(1, 2),
            3 => mul(vec![rat(1, 2), sqrt(int(2))]),
            4 => mul(vec![rat(1, 2), sqrt(int(3))]),
            6 => int(1),
            _ => return None,
        };
        Some(simp(&mul(vec![int(sign), v])))
    };
    let n = steps.numer();
    match f {
        Func::Sin => sin(n),
        Func::Cos => sin(n + 6),
        Func::Tan => {
            let c = sin(n + 6)?;
            if c.is_zero() { return None; }
            Some(simp(&div(sin(n)?, c)))
        }
        _ => None,
    }
}

/// e^(iθ) for θ a multiple of π/2, where it's a plain number: e^(iπ) = −1, e^(iπ/2) = i.
fn euler(x: &Expr) -> Option<Expr> {
    let Expr::Mul(fs) = x else { return None };
    let at = fs.iter().position(|f| *f == Expr::I)?;
    if fs.iter().filter(|f| **f == Expr::I).count() != 1 {
        return None;
    }
    let mut rest = fs.clone();
    rest.remove(at);
    let q = pi_multiple(&simp_mul(rest))?;
    if !q.mul(Rat::int(2))?.is_int() {
        return None;
    }
    let (c, s) = (unit_circle(Func::Cos, q)?, unit_circle(Func::Sin, q)?);
    Some(simp(&add(vec![c, mul(vec![s, Expr::I])])))
}

fn simp_cmp(v: Vec<Expr>, r: Vec<Rel>) -> Expr {
    // all known: 1 where every relation holds; values of different units are never equal (and not ordered)
    // complex constants are equal when both parts are; they have no order
    if v.iter().any(crate::complex::is_complex) {
        let zs: Option<Vec<crate::complex::CVal>> = v.iter().map(crate::complex::parts).collect();
        if let Some(zs) = zs {
            if r.iter().all(|rel| matches!(rel, Rel::Eq | Rel::Ne)) {
                let ok = r.iter().enumerate().all(|(i, rel)| {
                    let (a, b) = (&zs[i], &zs[i + 1]);
                    let same = a.d() == b.d() && a.re.v.same(b.re.v) && a.im.v.same(b.im.v);
                    same == (*rel == Rel::Eq)
                });
                return int(ok as i128);
            }
        }
        return Expr::Cmp(v, r);
    }
    if v.iter().all(|e| matches!(e, Expr::C(_))) {
        let ok = r.iter().enumerate().all(|(i, rel)| {
            let (a, b) = (v[i].as_c().unwrap(), v[i + 1].as_c().unwrap());
            if a.d != b.d {
                return *rel == Rel::Ne;
            }
            rel.holds(a.v.cmp(b.v), a.v.same(b.v))
        });
        return int(ok as i128);
    }
    Expr::Cmp(v, r)
}

// ---------- expanding ----------

/// Products of sums multiplied out, whole powers of sums too (up to a size limit).
pub fn expand(e: &Expr) -> Expr {
    let e = simp(e);
    simp(&exp_(&e))
}

fn exp_(e: &Expr) -> Expr {
    match e {
        Expr::Add(v) => simp_add(v.iter().map(exp_).collect()),
        Expr::Mul(v) => {
            let fs: Vec<Expr> = v.iter().map(exp_).collect();
            let mut acc = vec![int(1)];
            for f in fs {
                let ts = match f {
                    Expr::Add(ts) => ts,
                    f => vec![f],
                };
                if acc.len() * ts.len() > 4096 {
                    return simp_mul(v.clone());
                }
                let mut next = vec![];
                for a in &acc {
                    for t in &ts {
                        next.push(simp_mul(vec![a.clone(), t.clone()]));
                    }
                }
                acc = next;
            }
            simp_add(acc)
        }
        Expr::Pow(b, x) => {
            let b = exp_(b);
            if let (Expr::Add(_), Some(n)) = (&b, x.as_num().and_then(|n| n.as_int())) {
                if (2..=12).contains(&n) {
                    return exp_(&Expr::Mul(vec![b; n as usize]));
                }
            }
            simp_pow(b, (**x).clone())
        }
        _ => e.clone(),
    }
}

/// Numerator and denominator of a term: x^-1 and powers with negative exponents go below.
pub fn num_den(e: &Expr) -> (Expr, Expr) {
    let fs: Vec<Expr> = match e {
        Expr::Mul(v) => v.clone(),
        _ => vec![e.clone()],
    };
    let (mut n, mut d) = (vec![], vec![]);
    for f in fs {
        match &f {
            Expr::Pow(b, x) if x.as_num().is_some_and(|k| k.is_neg()) => d.push(simp_pow((**b).clone(), simp_mul(vec![int(-1), (**x).clone()]))),
            Expr::C(v) if v.d.is_one() && matches!(v.v, Num::R(r) if !r.is_int()) => {
                let r = v.v.rat().unwrap();
                n.push(int(r.numer()));
                d.push(int(r.denom()));
            }
            _ => n.push(f),
        }
    }
    (simp_mul(n), simp_mul(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x() -> Expr {
        sym("x")
    }
    fn y() -> Expr {
        sym("y")
    }

    #[test]
    fn folding() {
        // 1 + 3/3 x + y^2 = x + y² + 1
        let e = add(vec![int(1), mul(vec![div(int(3), int(3)), x()]), pow(y(), int(2))]);
        assert_eq!(simp(&e), add(vec![x(), pow(y(), int(2)), int(1)]));
        // x·x = x², x/x = 1
        assert_eq!(simp(&mul(vec![x(), x()])), pow(x(), int(2)));
        assert_eq!(simp(&div(x(), x())), int(1));
        // √8 = 2√2, √2·√2 = 2
        assert_eq!(simp(&sqrt(int(8))), mul(vec![int(2), sqrt(int(2))]));
        assert_eq!(simp(&mul(vec![sqrt(int(2)), sqrt(int(2))])), int(2));
        // 2x + 3x = 5x
        assert_eq!(simp(&add(vec![mul(vec![int(2), x()]), mul(vec![int(3), x()])])), mul(vec![int(5), x()]));
        // a·b/a = b
        assert_eq!(simp(&div(mul(vec![sym("a"), sym("b")]), sym("a"))), sym("b"));
    }

    #[test]
    fn order() {
        let e = simp(&add(vec![int(1), mul(vec![int(2), x()]), pow(x(), int(2))]));
        assert_eq!(e, add(vec![pow(x(), int(2)), mul(vec![int(2), x()]), int(1)]));
    }

    #[test]
    fn comparisons() {
        let eq = |a, b| simp(&Expr::Cmp(vec![a, b], vec![Rel::Eq]));
        assert_eq!(eq(int(1), int(2)), int(0));
        assert_eq!(eq(rat(1, 2), rat(2, 4)), int(1));
        let amp = Expr::C(Val::new(Num::ONE, Dim::base(3)));
        let volt = Expr::C(Val::new(Num::int(2), Dim::si([2, 1, -3, -1, 0, 0, 0])));
        assert_eq!(eq(amp, volt), int(0));
    }

    #[test]
    fn expanding() {
        let e = expand(&pow(add(vec![x(), int(1)]), int(2)));
        assert_eq!(e, add(vec![pow(x(), int(2)), mul(vec![int(2), x()]), int(1)]));
    }

    #[test]
    fn derivative() {
        let e = add(vec![pow(x(), int(3)), func(Func::Sin, x())]);
        assert_eq!(e.diff("x"), add(vec![mul(vec![int(3), pow(x(), int(2))]), func(Func::Cos, x())]));
    }
}
