//! Direct calculation of an expression whose names have values, for many values of a few index names: the
//! elements of `x[i] := …`, the terms of a long sum, the elements of a vectorized expression.
//!
//! The expression is compiled once. The index names (and the index of every sum in it) become slots; a part
//! that depends on none of them is calculated once, symbolically, and becomes its value; vectors and matrices
//! are read in place by their indices; units are checked once, at compiling. A run then costs a few arithmetic
//! operations per term, where substituting the index into the expression and simplifying it would copy every
//! vector the expression reads for every term. Numbers stay exact while the arithmetic is rational (whole
//! numbers, fractions) and become floats where it isn't (roots, sin, …), as `=>` shows them.
//!
//! What can't be calculated this way – complex values, operations on whole arrays (max(v) of a vector; max(a, b)
//! of values is calculated here), integrals, names without a
//! value, arrays whose elements have different units – makes [`compile`] return None; a run that can't finish
//! – an index outside an array, a division by zero – returns None. The caller then calculates symbolically,
//! which reports the problem.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use crate::dim::Dim;
use crate::env::Env;
use crate::expr::{Expr, Func, Val, simp};
use crate::linalg::{Array, Op};
use crate::num::{Num, Rat, close};
use crate::parse::Rel;
use crate::units::Units;

/// A real number with its dimension: what a run gives, and what the array being defined holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Sc {
    pub v: Num,
    pub d: Dim,
}

impl Sc {
    /// A value with its dimension: None for one that isn't finite.
    pub fn of_val(v: &Val) -> Option<Sc> {
        v.v.f().is_finite().then(|| Sc { v: v.v, d: v.d.clone() })
    }
    pub fn val(self) -> Val {
        Val::new(self.v, self.d)
    }
}

// ---------- numbers ----------

/// A number while running: a whole number, a fraction in lowest terms (denominator > 1), both of 64 bits, or
/// a float. An exact number past 64 bits continues as a float.
#[derive(Clone, Copy, Debug)]
enum V {
    I(i64),
    Q(i64, i64),
    F(f64),
}

impl V {
    fn of(n: Num) -> Option<V> {
        Some(match n {
            Num::R(r) => match (i64::try_from(r.numer()), i64::try_from(r.denom())) {
                (Ok(n), Ok(1)) => V::I(n),
                (Ok(n), Ok(d)) => V::Q(n, d),
                _ => V::F(r.to_f64()),
            },
            Num::F(x) if x.is_finite() => V::F(x),
            Num::F(_) => return None,
        })
    }
    /// An exact number as a fraction of 64-bit whole numbers in lowest terms, denominator > 0.
    fn small(self) -> Option<(i64, i64)> {
        match self {
            V::I(i) => Some((i, 1)),
            V::Q(n, d) => Some((n, d)),
            V::F(_) => None,
        }
    }
    /// n/m in lowest terms, m > 0.
    fn fraction(n: i64, m: i64) -> Option<V> {
        Some(if m == 1 { V::I(n) } else { V::Q(n, m) })
    }
    fn num(self) -> Num {
        match self {
            V::I(i) => Num::int(i.into()),
            V::Q(n, d) => Num::R(Rat::reduced(n.into(), d.into())),
            V::F(x) => Num::F(x),
        }
    }
    fn f(self) -> f64 {
        match self {
            V::I(i) => i as f64,
            V::Q(n, d) => n as f64 / d as f64,
            V::F(x) => x,
        }
    }
    fn is_zero(self) -> bool {
        self.f() == 0.0
    }
    /// A whole number from 0: an index.
    fn index(self) -> Option<usize> {
        match self {
            V::I(i) => usize::try_from(i).ok(),
            _ => self.num().as_int().and_then(|i| usize::try_from(i).ok()),
        }
    }
    /// The result of a `Num` operation, None where it isn't finite.
    fn from(n: Num) -> Option<V> {
        V::of(n)
    }
    fn add(self, o: V) -> Option<V> {
        match (self, o) {
            (V::I(a), V::I(b)) => a.checked_add(b).map(V::I).or_else(|| V::from(self.num().add(o.num()))),
            (V::F(a), V::F(b)) => finite(a + b),
            _ => match (self.small(), o.small()) {
                (Some((a, b)), Some((c, d))) => {
                    let g = gcd(b as u64, d as u64) as i64;
                    let m = (b / g).checked_mul(d);
                    let n = m.and_then(|m| a.checked_mul(m / b)?.checked_add(c.checked_mul(m / d)?));
                    n.zip(m).map(|(n, m)| {
                        let g = gcd(n.unsigned_abs(), m as u64).max(1) as i64;
                        V::fraction(n / g, m / g)
                    }).unwrap_or_else(|| V::from(self.num().add(o.num())))
                }
                _ => V::from(self.num().add(o.num())),
            },
        }
    }
    fn mul(self, o: V) -> Option<V> {
        match (self, o) {
            (V::I(a), V::I(b)) => a.checked_mul(b).map(V::I).or_else(|| V::from(self.num().mul(o.num()))),
            (V::F(a), V::F(b)) => finite(a * b),
            _ => match (self.small(), o.small()) {
                (Some((a, b)), Some((c, d))) => {
                    let (g1, g2) = (gcd(a.unsigned_abs(), d as u64) as i64, gcd(c.unsigned_abs(), b as u64) as i64);
                    let n = (a / g1).checked_mul(c / g2);
                    let m = (b / g2).checked_mul(d / g1);
                    n.zip(m).map(|(n, m)| V::fraction(n, m)).unwrap_or_else(|| V::from(self.num().mul(o.num())))
                }
                _ => V::from(self.num().mul(o.num())),
            },
        }
    }
    fn cmp(self, o: V) -> Ordering {
        match (self, o) {
            (V::I(a), V::I(b)) => a.cmp(&b),
            _ => self.num().cmp(o.num()),
        }
    }
    fn same(self, o: V) -> bool {
        match (self, o) {
            (V::I(a), V::I(b)) => a == b,
            (V::F(_), _) | (_, V::F(_)) => close(self.f(), o.f()),
            _ => self.num().same(o.num()),
        }
    }
}

/// The greatest common divisor, without divisions (binary).
fn gcd(mut a: u64, mut b: u64) -> u64 {
    if a == 0 { return b; }
    if b == 0 { return a; }
    let shift = (a | b).trailing_zeros();
    a >>= a.trailing_zeros();
    loop {
        b >>= b.trailing_zeros();
        if a > b { std::mem::swap(&mut a, &mut b); }
        b -= a;
        if b == 0 { return a << shift; }
    }
}

fn finite(x: f64) -> Option<V> {
    x.is_finite().then_some(V::F(x))
}

/// A function of a unitless real number: exact where the result is rational, a float otherwise.
fn function(f: Func, x: V) -> Option<V> {
    if let V::I(i) = x {
        match f {
            Func::Floor | Func::Ceil | Func::Round | Func::Re | Func::Conj => return Some(x),
            Func::Abs => return i.checked_abs().map(V::I),
            Func::Sgn => return Some(V::I(i.signum())),
            Func::Im => return Some(V::I(0)),
            _ => {}
        }
    }
    if let V::Q(n, d) = x {
        match f {
            Func::Floor => return Some(V::I(n.div_euclid(d))),
            Func::Ceil => return Some(V::I(n.div_euclid(d) + i64::from(n.rem_euclid(d) != 0))),
            Func::Round => return Some(V::I(n.signum() * ((2 * n.unsigned_abs() as i128 + d as i128) / (2 * d as i128)) as i64)),
            _ => {}
        }
    }
    if let V::I(_) | V::Q(..) = x {
        let Num::R(r) = x.num() else { unreachable!() };
        let half = Rat::new(1, 2)?;
        let whole = |n: i128| V::of(Num::int(n));
        match f {
            Func::Abs => return V::of(Num::R(r.abs())),
            Func::Sgn => return whole(r.numer().signum()),
            Func::Rect => return V::of(match r.abs().cmp(&half) { Ordering::Less => Num::ONE, Ordering::Equal => Num::R(half), _ => Num::ZERO }),
            Func::Tri => return V::of(if r.abs() < Rat::ONE { Num::ONE.sub(Num::R(r.abs())) } else { Num::ZERO }),
            Func::Re | Func::Conj => return Some(x),
            Func::Im => return Some(V::I(0)),
            Func::Factorial if r.is_int() && (0..=20).contains(&r.numer()) => return whole((1..=r.numer()).product()),
            Func::Sin | Func::Tan | Func::Sinh | Func::Tanh | Func::Asin | Func::Atan if r.is_zero() => return Some(V::I(0)),
            Func::Exp | Func::Cos | Func::Cosh | Func::Sinc if r.is_zero() => return Some(V::I(1)),
            Func::Ln if r == Rat::ONE => return Some(V::I(0)),
            _ => {}
        }
    }
    finite(f.eval(x.f())?)
}

/// a mod m: a − m⌊a/m⌋, with the sign of m (MATLAB's mod); a mod 0 is a.
pub fn modulo(a: Num, m: Num) -> Option<Num> {
    if let (Num::R(x), Num::R(y)) = (a, m) {
        if y.is_zero() { return Some(a); }
        // beyond 128 bits: as floats
        if let Some(r) = exact_modulo(x, y) { return Some(Num::R(r)); }
    }
    v_modulo(V::of(a)?, V::of(m)?).map(V::num)
}

fn exact_modulo(x: Rat, y: Rat) -> Option<Rat> {
    let q = x.div(y)?;
    y.mul(Rat::int(q.numer().div_euclid(q.denom()))).and_then(|p| x.sub(p))
}

fn v_modulo(a: V, m: V) -> Option<V> {
    if m.is_zero() { return Some(a); }
    if let (V::I(x), V::I(y)) = (a, m) {
        if let Some(r) = x.checked_rem_euclid(y) {
            return Some(V::I(if y < 0 && r != 0 { r + y } else { r }));
        }
    }
    if let (Num::R(x), Num::R(y)) = (a.num(), m.num()) {
        if let Some(r) = exact_modulo(x, y) { return V::of(Num::R(r)); }
    }
    let (x, y) = (a.f(), m.f());
    // the remainder with the sign of m; % keeps the precision a − m⌊a/m⌋ loses for a large a/m
    let mut r = x % y;
    if r != 0.0 && (r < 0.0) != (y < 0.0) { r += y; }
    // rounding can leave m itself
    finite(if r == y { 0.0 } else { r })
}

fn power(b: V, x: V) -> Option<V> {
    if let (V::I(b), V::I(k)) = (b, x) {
        if let Ok(k) = u32::try_from(k) {
            if let Some(p) = b.checked_pow(k) { return Some(V::I(p)); }
        }
    }
    if let (V::F(b), V::I(k)) = (b, x) {
        if let Ok(k) = i32::try_from(k) { return finite(crate::num::float_powi(b, k)); }
    }
    V::from(b.num().pow(x.num())?)
}

// ---------- programs ----------

/// A vector or matrix of values, row by row, all of one dimension.
struct Values {
    rows: usize,
    cols: usize,
    a: Vec<V>,
}

impl Values {
    fn get(&self, i: usize, j: usize) -> Option<V> {
        (i < self.rows && j < self.cols).then(|| self.a[i * self.cols + j])
    }
}

/// An array read by index: one with values, its row or column picked by an index, or the array being defined.
enum Arr {
    Values(Rc<Values>),
    Row(Rc<Values>, Box<Node>),
    Col(Rc<Values>, Box<Node>),
    Target,
}

enum Node {
    K(V),
    Slot(usize),
    Add(Vec<Node>),
    Mul(Vec<Node>),
    Pow(Box<Node>, Box<Node>),
    F(Func, Box<Node>),
    Mod(Box<Node>, Box<Node>),
    /// max(a, b, …) (true) or min(a, b, …) of values: the first of equal ones.
    Extreme(bool, Vec<Node>),
    Cmp(Vec<Node>, Vec<Rel>),
    Cases(Vec<(Node, Node)>),
    At(Arr, Box<Node>, Option<Box<Node>>),
    Sum(usize, Box<Node>, Box<Node>, Box<Node>),
}

/// At most this many terms in one run of a sum.
const TERMS: i128 = 50_000_000;

/// The elements defined so far of the array being defined: element (i, j), None where it has no value yet.
pub type Target<'a> = &'a dyn Fn(usize, usize) -> Option<Sc>;

/// An expression compiled for its index names.
pub struct Program {
    node: Node,
    slots: usize,
    /// How many of the slots are the index names given to [`compile`]; the others are sums'.
    given: usize,
    /// The dimension of the result.
    dim: Dim,
    /// The dimension the elements of the array being defined are read in.
    target: Dim,
}

impl Program {
    /// The value for these values of the index names, in the order [`compile`] got them.
    pub fn run(&self, values: &[i128], target: Target) -> Option<Sc> {
        let mut slots = vec![V::I(0); self.slots];
        for (s, v) in slots.iter_mut().zip(values.iter().take(self.given)) {
            *s = V::I(i64::try_from(*v).ok()?);
        }
        let read = |i: usize, j: usize| -> Option<V> {
            let x = target(i, j)?;
            // a plain 0 is an element not defined yet: 0 in any unit
            if x.d != self.target && !(x.v.is_zero() && x.d.is_one()) { return None; }
            V::of(x.v)
        };
        let v = run(&self.node, &mut slots, &read)?;
        Some(Sc { v: v.num(), d: self.dim.clone() })
    }
}

/// Compiles `e` for the index names `indices` (slots, set by each run). Other names are looked up in `env`
/// (an expression with its values put in needs none); `target` is the array being defined, read element by
/// element as the run's target gives it.
pub fn compile(e: &Expr, indices: &[String], env: Option<&Env>, units: &Units, target: Option<&str>) -> Option<Program> {
    let scope: Vec<(String, usize)> = indices.iter().cloned().zip(0..).collect();
    let mut c = Compiler { env, units, scope: scope.clone(), slots: indices.len(), target, target_dim: Dim::ONE, reads_target: false, arrays: HashMap::new() };
    let (node, dim) = c.node(e)?;
    // the array being defined holds what the body gives: read it in that unit
    if c.reads_target && !dim.is_one() {
        c = Compiler { scope, slots: indices.len(), target_dim: dim.clone(), reads_target: false, ..c };
        let (node, again) = c.node(e)?;
        return (again == dim).then(|| Program { node, slots: c.slots, given: indices.len(), target: dim.clone(), dim });
    }
    Some(Program { node, slots: c.slots, given: indices.len(), dim, target: Dim::ONE })
}

struct Compiler<'a> {
    env: Option<&'a Env>,
    units: &'a Units,
    /// The index names in scope with their slots, innermost last.
    scope: Vec<(String, usize)>,
    slots: usize,
    target: Option<&'a str>,
    target_dim: Dim,
    reads_target: bool,
    arrays: HashMap<String, Option<(Rc<Values>, Dim)>>,
}

/// The dimension of a sum's terms: they agree, or are a plain 0, which fits any unit.
fn common(a: Option<Dim>, b: &Dim, zero: bool) -> Option<Option<Dim>> {
    match a {
        None => Some(Some(b.clone())),
        Some(a) if a == *b => Some(Some(a)),
        Some(a) if zero && b.is_one() => Some(Some(a)),
        Some(_) => None,
    }
}

impl Compiler<'_> {
    fn slot(&self, n: &str) -> Option<usize> {
        self.scope.iter().rev().find(|(s, _)| s == n).map(|(_, slot)| *slot)
    }
    /// Whether `e` depends on an index or on the array being defined.
    fn depends(&self, e: &Expr) -> bool {
        e.syms().iter().any(|n| self.slot(n).is_some() || self.target == Some(n.as_str()))
    }
    /// What `e` is with the values of its names put in, simplified.
    fn bound(&self, e: &Expr) -> Option<Expr> {
        let b = match self.env {
            Some(env) => env.bind_with_units(e, &BTreeSet::new(), self.units).ok()?,
            None => e.clone(),
        };
        Some(simp(&b))
    }
    /// A part without indices: its value, calculated once.
    fn value(&self, e: &Expr) -> Option<(V, Dim)> {
        let b = self.bound(e)?;
        let v = match &b {
            Expr::C(v) => v.clone(),
            _ if !b.syms().is_empty() || crate::linalg::is_array(&b) => return None,
            _ => crate::eval::value(&b).ok()?,
        };
        Some((V::of(v.v)?, v.d))
    }
    /// The values of an array without indices, and their dimension.
    fn values(&mut self, e: &Expr) -> Option<(Rc<Values>, Dim)> {
        let key = match e { Expr::Sym(n) => Some(n.clone()), _ => None };
        if let Some(k) = &key {
            if let Some(v) = self.arrays.get(k) { return v.clone(); }
        }
        let v = self.bound(e).and_then(|b| {
            let a = Array::of(&b)?;
            let mut dim: Option<Dim> = None;
            let mut values = Vec::with_capacity(a.a.len());
            for x in &a.a {
                let v = match x { Expr::C(v) => v.clone(), x => crate::eval::value(x).ok()? };
                dim = common(dim, &v.d, v.v.is_zero())?;
                values.push(V::of(v.v)?);
            }
            Some((Rc::new(Values { rows: a.rows, cols: a.cols, a: values }), dim.unwrap_or(Dim::ONE)))
        });
        if let Some(k) = key { self.arrays.insert(k, v.clone()); }
        v
    }
    /// An array read by index, and the dimension of its elements.
    fn array(&mut self, e: &Expr) -> Option<(Arr, Dim)> {
        if let Expr::Sym(n) = e {
            if self.target == Some(n.as_str()) {
                self.reads_target = true;
                return Some((Arr::Target, self.target_dim.clone()));
            }
        }
        if !self.depends(e) {
            return self.values(e).map(|(v, d)| (Arr::Values(v), d));
        }
        match e {
            Expr::Op(op @ (Op::Row | Op::Col), args) if !self.depends(&args[0]) => {
                let (a, d) = self.values(&args[0])?;
                let (k, kd) = self.node(&args[1])?;
                if !kd.is_one() { return None; }
                Some((if *op == Op::Row { Arr::Row(a, Box::new(k)) } else { Arr::Col(a, Box::new(k)) }, d))
            }
            _ => None,
        }
    }
    fn unitless(&mut self, e: &Expr) -> Option<Node> {
        let (n, d) = self.node(e)?;
        d.is_one().then_some(n)
    }
    fn node(&mut self, e: &Expr) -> Option<(Node, Dim)> {
        if !self.depends(e) {
            // a sum is calculated here, once: its value would come back here through the numerical evaluation
            if let Expr::Sum(..) = e {
                let (n, d) = self.structure(e)?;
                let mut slots = vec![V::I(0); self.slots];
                return Some(match run(&n, &mut slots, &|_, _| None) {
                    Some(v) => (Node::K(v), d),
                    None => (n, d),
                });
            }
            return self.value(e).map(|(v, d)| (Node::K(v), d));
        }
        self.structure(e)
    }
    fn structure(&mut self, e: &Expr) -> Option<(Node, Dim)> {
        Some(match e {
            Expr::Sym(n) => (Node::Slot(self.slot(n)?), Dim::ONE),
            Expr::Add(ts) => {
                let mut dim = None;
                let mut nodes = vec![];
                for t in ts {
                    let (n, d) = self.node(t)?;
                    dim = common(dim, &d, matches!(n, Node::K(v) if v.is_zero()))?;
                    nodes.push(n);
                }
                (Node::Add(nodes), dim.unwrap_or(Dim::ONE))
            }
            Expr::Mul(fs) => {
                let mut dim = Dim::ONE;
                let mut nodes = vec![];
                for f in fs {
                    let (n, d) = self.node(f)?;
                    if !d.is_one() { dim = dim.mul(&d); }
                    nodes.push(n);
                }
                (Node::Mul(nodes), dim)
            }
            Expr::Pow(b, x) => {
                let (b, bd) = self.node(b)?;
                let x = self.unitless(x)?;
                // a unit to a power: the power is known now
                let d = if bd.is_one() { Dim::ONE } else {
                    let Node::K(k) = x else { return None };
                    match k.num() { Num::R(r) => bd.pow(r)?, Num::F(_) => return None }
                };
                (Node::Pow(Box::new(b), Box::new(x)), d)
            }
            Expr::F(Func::Dirac | Func::Arg, _) => return None,
            Expr::F(Func::Abs, a) => {
                let (a, d) = self.node(a)?;
                (Node::F(Func::Abs, Box::new(a)), d)
            }
            Expr::F(f, a) => (Node::F(*f, Box::new(self.unitless(a)?)), Dim::ONE),
            Expr::Op(Op::Mod, args) => {
                let (a, ad) = self.node(&args[0])?;
                let (m, md) = self.node(&args[1])?;
                if ad != md { return None; }
                (Node::Mod(Box::new(a), Box::new(m)), md)
            }
            // of values of one unit; max(v) of an array, a vector argument and other units: symbolically
            Expr::Op(op @ (Op::Max | Op::Min), args) => {
                let mut dim: Option<Dim> = None;
                let mut nodes = vec![];
                for a in args {
                    let (n, d) = self.node(a)?;
                    if dim.as_ref().is_some_and(|p| *p != d) { return None; }
                    dim = Some(d);
                    nodes.push(n);
                }
                (Node::Extreme(*op == Op::Max, nodes), dim?)
            }
            Expr::Cmp(v, rs) => {
                let mut dim = None;
                let mut nodes = vec![];
                for x in v {
                    let (n, d) = self.node(x)?;
                    // values of different units are never equal: left to the symbolic calculation
                    if dim.as_ref().is_some_and(|p| *p != d) { return None; }
                    dim = Some(d);
                    nodes.push(n);
                }
                (Node::Cmp(nodes, rs.clone()), Dim::ONE)
            }
            Expr::Cases(v) => {
                // a closed form guarded against its removable singularity needs the careful evaluation
                if v.iter().any(|(_, c)| crate::calculus::guard(c).is_some()) { return None; }
                let mut dim = None;
                let mut branches = vec![];
                for (x, c) in v {
                    let c = self.unitless(c)?;
                    let (x, d) = self.node(x)?;
                    dim = common(dim, &d, matches!(x, Node::K(v) if v.is_zero()))?;
                    branches.push((x, c));
                }
                (Node::Cases(branches), dim.unwrap_or(Dim::ONE))
            }
            Expr::Op(Op::At, args) => {
                let (a, d) = self.array(&args[0])?;
                let i = Box::new(self.unitless(&args[1])?);
                let j = match args.get(2) { Some(j) => Some(Box::new(self.unitless(j)?)), None => None };
                (Node::At(a, i, j), d)
            }
            Expr::Op(op @ (Op::Rows | Op::Cols), args) => {
                let n = match (self.array(&args[0])?.0, op) {
                    (Arr::Values(a), Op::Rows) => a.rows,
                    (Arr::Values(a), _) => a.cols,
                    // a row or column picked by an index: the symbolic path checks the index
                    _ => return None,
                };
                (Node::K(V::I(n as i64)), Dim::ONE)
            }
            Expr::Sum(body, var, lo, hi) => {
                let (lo, hi) = (self.unitless(lo)?, self.unitless(hi)?);
                let slot = self.slots;
                self.slots += 1;
                self.scope.push((var.clone(), slot));
                let body = self.node(body);
                self.scope.pop();
                let (body, d) = body?;
                (Node::Sum(slot, Box::new(lo), Box::new(hi), Box::new(body)), d)
            }
            _ => return None,
        })
    }
}

fn run(n: &Node, slots: &mut [V], target: &dyn Fn(usize, usize) -> Option<V>) -> Option<V> {
    Some(match n {
        Node::K(v) => *v,
        Node::Slot(s) => slots[*s],
        Node::Add(ts) => {
            let mut acc = V::I(0);
            for t in ts {
                acc = acc.add(run(t, slots, target)?)?;
            }
            acc
        }
        Node::Mul(fs) => {
            let mut acc = V::I(1);
            for f in fs {
                acc = acc.mul(run(f, slots, target)?)?;
            }
            acc
        }
        Node::Pow(b, x) => power(run(b, slots, target)?, run(x, slots, target)?)?,
        Node::F(f, a) => function(*f, run(a, slots, target)?)?,
        Node::Mod(a, m) => v_modulo(run(a, slots, target)?, run(m, slots, target)?)?,
        Node::Extreme(max, v) => {
            let mut best = run(&v[0], slots, target)?;
            for x in &v[1..] {
                let b = run(x, slots, target)?;
                let order = b.cmp(best);
                if (*max && order.is_gt()) || (!*max && order.is_lt()) { best = b; }
            }
            best
        }
        Node::Cmp(v, rs) => {
            let mut a = run(&v[0], slots, target)?;
            let mut holds = true;
            for (r, x) in rs.iter().zip(&v[1..]) {
                let b = run(x, slots, target)?;
                holds &= r.holds(a.cmp(b), a.same(b));
                a = b;
            }
            V::I(holds as i64)
        }
        Node::Cases(v) => {
            for (value, condition) in v {
                if !run(condition, slots, target)?.is_zero() { return run(value, slots, target); }
            }
            return None;
        }
        Node::At(a, i, j) => {
            let i = run(i, slots, target)?.index()?;
            let j = match j { Some(j) => Some(run(j, slots, target)?.index()?), None => None };
            match (a, j) {
                (Arr::Values(a), None) if a.cols == 1 => a.get(i, 0)?,
                (Arr::Values(a), Some(j)) => a.get(i, j)?,
                (Arr::Col(a, k), None) => { let k = run(k, slots, target)?.index()?; a.get(i, k)? }
                (Arr::Row(a, k), None) => { let k = run(k, slots, target)?.index()?; a.get(k, i)? }
                (Arr::Target, j) => target(i, j.unwrap_or(0))?,
                _ => return None,
            }
        }
        Node::Sum(s, lo, hi, body) => {
            let (lo, hi) = (run(lo, slots, target)?, run(hi, slots, target)?);
            let whole = |v: V| match v { V::I(i) => Some(i), _ => v.num().as_int() };
            let (lo, hi) = (whole(lo)?, whole(hi)?);
            if i128::from(hi) - i128::from(lo) >= TERMS { return None; }
            let mut acc = V::I(0);
            for k in lo..=hi {
                slots[*s] = V::I(k);
                acc = acc.add(run(body, slots, target)?)?;
            }
            acc
        }
    })
}
