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
    /// At least its magnitude, and its numerator's and denominator's where exact.
    fn size(self) -> f64 {
        match self {
            V::I(i) => i.unsigned_abs() as f64,
            V::Q(n, d) => (n.unsigned_abs() as f64).max(d as f64),
            V::F(x) => x.abs(),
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
            // with a float, as Num calculates it: both as floats (an exact 0 in a sum of samples, padding)
            (V::F(_), _) | (_, V::F(_)) => finite(self.f() + o.f()),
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
            (V::F(_), _) | (_, V::F(_)) => finite(self.f() * o.f()),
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
    /// Whether every value is exact.
    exact: bool,
    /// The greatest of their sizes (V::size).
    size: f64,
}

impl Values {
    fn get(&self, i: usize, j: usize) -> Option<V> {
        (i < self.rows && j < self.cols).then(|| self.a[i * self.cols + j])
    }
}

/// An array read by index: one with values, its row or column picked by an index, or the array being defined.
#[derive(Clone)]
enum Arr {
    Values(Rc<Values>),
    Row(Rc<Values>, Box<Node>),
    Col(Rc<Values>, Box<Node>),
    Target,
}

#[derive(Clone)]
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
    /// The sum's slot, bounds and body, and the body as a [`Plan`] where it is one.
    Sum(usize, Box<Node>, Box<Node>, Box<Node>, Option<Box<Plan>>),
}

/// A sum's body as a product of factors – each one independent of the sum's index, an element of an array at
/// indices affine in it (a·k + b, or mod(a·k + b, m)), or a comparison of such affine values (0 ≤ k − s < n) – run
/// as a loop over the index: the independent parts once per run, then per term integer arithmetic, the comparisons
/// and the reads. Correlations, convolutions, dot products, and their aperiodic forms with an indicator, are of
/// this form. The arithmetic of the values is the same, in the same order, as running the body term by term.
#[derive(Clone)]
struct Plan {
    factors: Vec<Factor>,
}

#[derive(Clone)]
enum Factor {
    Fixed(Node),
    Read(Read),
    /// 1 where the comparison of the values holds, 0 where not.
    Holds(Vec<Ix>, Vec<Rel>),
}

/// An element read at indices in the sum's index.
#[derive(Clone)]
struct Read {
    arr: Arr,
    i: Ix,
    j: Option<Ix>,
}

/// slope · k + the sum of `offset` (each independent of k), then mod `modulo` when there is one.
#[derive(Clone)]
struct Ix {
    slope: i64,
    offset: Vec<Node>,
    modulo: Option<Node>,
}

/// Whether `n` reads slot `s`.
fn reads(n: &Node, s: usize) -> bool {
    let arr = |a: &Arr| match a { Arr::Row(_, k) | Arr::Col(_, k) => reads(k, s), _ => false };
    match n {
        Node::K(_) => false,
        Node::Slot(x) => *x == s,
        Node::Add(v) | Node::Mul(v) | Node::Extreme(_, v) | Node::Cmp(v, _) => v.iter().any(|x| reads(x, s)),
        Node::Pow(a, b) | Node::Mod(a, b) => reads(a, s) || reads(b, s),
        Node::F(_, a) => reads(a, s),
        Node::Cases(v) => v.iter().any(|(a, b)| reads(a, s) || reads(b, s)),
        Node::At(a, i, j) => arr(a) || reads(i, s) || j.as_ref().is_some_and(|j| reads(j, s)),
        Node::Sum(_, lo, hi, body, _) => reads(lo, s) || reads(hi, s) || reads(body, s),
    }
}

impl Plan {
    /// The plan of a sum over slot `s` with this body, None where the body isn't of that form.
    fn of(body: &Node, s: usize) -> Option<Plan> {
        let factors: Vec<&Node> = match body { Node::Mul(fs) if !fs.is_empty() => fs.iter().collect(), n => vec![n] };
        let mut out = vec![];
        for f in factors {
            out.push(if !reads(f, s) {
                Factor::Fixed(f.clone())
            } else if let Node::Cmp(v, rs) = f {
                Factor::Holds(v.iter().map(|x| Ix::of(x, s)).collect::<Option<_>>()?, rs.clone())
            } else {
                let Node::At(arr, i, j) = f else { return None };
                if matches!(arr, Arr::Target) || matches!(arr, Arr::Row(_, k) | Arr::Col(_, k) if reads(k, s)) { return None; }
                Factor::Read(Read { arr: arr.clone(), i: Ix::of(i, s)?, j: match j { Some(j) => Some(Ix::of(j, s)?), None => None } })
            });
        }
        out.iter().any(|f| !matches!(f, Factor::Fixed(_))).then_some(Plan { factors: out })
    }

    /// The sum from `lo` to `hi`; None where the plan can't take this run (an offset that isn't a whole number, an
    /// index past 64 bits), and where the run fails: the caller then runs the body term by term, which decides.
    fn run(&self, s: usize, lo: i64, hi: i64, slots: &mut [V], target: &dyn Fn(usize, usize) -> Option<V>) -> Option<V> {
        // the parts without k, once
        let prepare = |ix: &Ix, slots: &mut [V]| -> Option<Prepared> {
            let mut offset: i64 = 0;
            for t in &ix.offset {
                let V::I(v) = run(t, slots, target)? else { return None };
                offset = offset.checked_add(v)?;
            }
            let modulo = match &ix.modulo { Some(m) => Some(run(m, slots, target)?), None => None };
            Some(Prepared { slope: ix.slope, offset, modulo })
        };
        let mut ready = Vec::with_capacity(self.factors.len());
        for f in &self.factors {
            ready.push(match f {
                Factor::Fixed(n) => Ready::Fixed(run(n, slots, target)?),
                Factor::Read(r) => {
                    let key = match &r.arr { Arr::Row(_, k) | Arr::Col(_, k) => Some(run(k, slots, target)?.index()?), _ => None };
                    let j = match &r.j { Some(j) => Some(prepare(j, slots)?), None => None };
                    Ready::Read(&r.arr, key, prepare(&r.i, slots)?, j)
                }
                Factor::Holds(v, rs) => Ready::Holds(v.iter().map(|x| prepare(x, slots)).collect::<Option<_>>()?, rs),
            });
        }
        // the slot as the term by term run leaves it
        if hi >= lo { slots[s] = V::I(hi); }
        // only the terms where the comparisons hold, where leaving the others out changes nothing. Each one left out
        // is 0 times its other factors: an exact zero where the arrays read are exact, which adds nothing to any sum
        // (a float factor without k makes every term a float); else possibly a float zero, which adds nothing to a
        // float sum (a sum from an exact 0 is never −0.0), so the terms in the window must be floats, or they all run
        if let Some((a, b)) = window(&ready, lo, hi) {
            let exact = ready.iter().all(|f| match f {
                Ready::Read(arr, ..) => match arr { Arr::Values(v) | Arr::Row(v, _) | Arr::Col(v, _) => v.exact, Arr::Target => false },
                Ready::Fixed(_) | Ready::Holds(..) => true,
            });
            let v = if exact { terms::<false>(&ready, a, b) } else { terms::<true>(&ready, a, b) };
            if v.is_some() { return v; }
        }
        terms::<false>(&ready, lo, hi)
    }
}

/// An index or compared value with the parts without the sum's index calculated.
struct Prepared { slope: i64, offset: i64, modulo: Option<V> }

impl Prepared {
    #[inline(always)]
    fn value(&self, k: i64) -> Option<V> {
        let x = V::I(self.slope.checked_mul(k)?.checked_add(self.offset)?);
        match self.modulo { Some(m) => v_modulo(x, m), None => Some(x) }
    }
    #[inline(always)]
    fn index(&self, k: i64) -> Option<usize> {
        let x = V::I(self.slope.checked_mul(k)?.checked_add(self.offset)?);
        match self.modulo { Some(m) => v_modulo(x, m)?.index(), None => x.index() }
    }
    /// Whether every value from `lo` to `hi` is a valid index below `n`.
    fn within(&self, lo: i64, hi: i64, n: usize) -> bool {
        match self.modulo {
            // the remainder of a whole number is from 0 to below m
            Some(V::I(m)) if m > 0 => usize::try_from(m).is_ok_and(|m| m <= n) && self.value(lo).is_some() && self.value(hi).is_some(),
            Some(_) => false,
            // affine: its least and greatest values are at the ends
            None => [lo, hi].iter().all(|&k| self.index(k).is_some_and(|i| i < n)),
        }
    }
}

/// A plan's factor ready for a run.
enum Ready<'a> {
    Fixed(V),
    Read(&'a Arr, Option<usize>, Prepared, Option<Prepared>),
    Holds(Vec<Prepared>, &'a [Rel]),
}

/// The sum of the terms from `lo` to `hi`; with FLOATS, None at a term that isn't a float.
#[inline(always)]
fn terms<const FLOATS: bool>(ready: &[Ready], lo: i64, hi: i64) -> Option<V> {
    let mut acc = V::I(0);
    for k in lo..=hi {
        let mut product: Option<V> = None;
        for f in ready {
            let v = match f {
                Ready::Fixed(v) => *v,
                Ready::Read(arr, key, i, j) => {
                    let i = i.index(k)?;
                    let j = match j { Some(j) => Some(j.index(k)?), None => None };
                    match (arr, j) {
                        (Arr::Values(a), None) if a.cols == 1 => a.get(i, 0)?,
                        (Arr::Values(a), Some(j)) => a.get(i, j)?,
                        (Arr::Col(a, _), None) => a.get(i, (*key)?)?,
                        (Arr::Row(a, _), None) => a.get((*key)?, i)?,
                        _ => return None,
                    }
                }
                // as Node::Cmp compares
                Ready::Holds(v, rs) => {
                    let mut a = v[0].value(k)?;
                    let mut holds = true;
                    for (r, x) in rs.iter().zip(&v[1..]) {
                        let b = x.value(k)?;
                        holds &= r.holds(a.cmp(b), a.same(b));
                        a = b;
                    }
                    V::I(holds as i64)
                }
            };
            product = Some(match product { None => v, Some(p) => p.mul(v)? });
        }
        let term = product?;
        if FLOATS && !matches!(term, V::F(_)) { return None; }
        acc = acc.add(term)?;
    }
    Some(acc)
}

/// The terms from `lo` to `hi` where every comparison holds, where that leaves some (not all) out, every read is
/// inside its array for every k, so leaving a term out leaves out no failure, the comparisons' values are affine in
/// k without a modulo, and the factors before a comparison are small: a term is multiplied from the left, and
/// those before its 0 are still multiplied, which past 64 bits would make a float and past the floats fail.
fn window(ready: &[Ready], lo: i64, hi: i64) -> Option<(i64, i64)> {
    if !ready.iter().any(|f| matches!(f, Ready::Holds(..))) { return None; }
    let (mut a, mut b) = (i128::from(lo), i128::from(hi));
    // at least the magnitude of the product so far, of its numerator and denominator where exact
    let mut size = 1.0f64;
    for f in ready {
        match f {
            Ready::Fixed(v) => size *= v.size().max(1.0),
            Ready::Read(arr, key, i, j) => {
                if let Arr::Values(v) | Arr::Row(v, _) | Arr::Col(v, _) = arr { size *= v.size.max(1.0); }
                let inside = match (arr, j) {
                    (Arr::Values(v), None) if v.cols == 1 => i.within(lo, hi, v.rows),
                    (Arr::Values(v), Some(j)) => i.within(lo, hi, v.rows) && j.within(lo, hi, v.cols),
                    (Arr::Col(v, _), None) => key.is_some_and(|c| c < v.cols) && i.within(lo, hi, v.rows),
                    (Arr::Row(v, _), None) => key.is_some_and(|r| r < v.rows) && i.within(lo, hi, v.cols),
                    _ => false,
                };
                if !inside { return None; }
            }
            Ready::Holds(v, rs) => {
                if size >= (1u64 << 62) as f64 || v.iter().any(|p| p.modulo.is_some() || p.value(lo).is_none() || p.value(hi).is_none()) { return None; }
                for (r, pair) in rs.iter().zip(v.windows(2)) {
                    // x − y = d·k + c compared with 0
                    let d = i128::from(pair[0].slope) - i128::from(pair[1].slope);
                    let c = i128::from(pair[0].offset) - i128::from(pair[1].offset);
                    let (below, above) = match r {
                        Rel::Lt => (None, Some(-1)),
                        Rel::Le => (None, Some(0)),
                        Rel::Gt => (Some(1), None),
                        Rel::Ge => (Some(0), None),
                        Rel::Eq => (Some(0), Some(0)),
                        Rel::Ne => return None,
                    };
                    // d·k + c ≥ t, and d·k + c ≤ t
                    for (t, at_least) in below.map(|t| (t, true)).into_iter().chain(above.map(|t| (t, false))) {
                        let n = t - c;
                        match d.cmp(&0) {
                            // the same for every k: no bound (each term in the window is compared anyway)
                            Ordering::Equal => {}
                            Ordering::Greater if at_least => a = a.max(-(-n).div_euclid(d)),
                            Ordering::Greater => b = b.min(n.div_euclid(d)),
                            Ordering::Less if at_least => b = b.min((-n).div_euclid(-d)),
                            Ordering::Less => a = a.max(-n.div_euclid(-d)),
                        }
                    }
                }
            }
        }
    }
    let narrower = a > i128::from(lo) || b < i128::from(hi);
    (narrower && a <= b).then(|| (a as i64, b as i64))
}

impl Ix {
    fn of(n: &Node, s: usize) -> Option<Ix> {
        let (n, modulo) = match n {
            Node::Mod(a, m) if !reads(m, s) => (&**a, Some((**m).clone())),
            n => (n, None),
        };
        let mut ix = Ix { slope: 0, offset: vec![], modulo };
        ix.add(n, s, 1)?;
        Some(ix)
    }
    /// Adds scale · n, None where n isn't affine in slot s with a whole slope.
    fn add(&mut self, n: &Node, s: usize, scale: i64) -> Option<()> {
        if !reads(n, s) {
            self.offset.push(if scale == 1 { n.clone() } else { Node::Mul(vec![Node::K(V::I(scale)), n.clone()]) });
            return Some(());
        }
        match n {
            Node::Slot(_) => self.slope = self.slope.checked_add(scale)?,
            Node::Add(ts) => for t in ts { self.add(t, s, scale)?; },
            Node::Mul(fs) => {
                let mut scale = scale;
                let mut inner = None;
                for f in fs {
                    match f {
                        Node::K(V::I(c)) => scale = scale.checked_mul(*c)?,
                        f if inner.is_none() => inner = Some(f),
                        _ => return None,
                    }
                }
                self.add(inner?, s, scale)?;
            }
            _ => return None,
        }
        Some(())
    }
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
            let exact = values.iter().all(|v| !matches!(v, V::F(_)));
            let size = values.iter().map(|v| v.size()).fold(0.0, f64::max);
            Some((Rc::new(Values { rows: a.rows, cols: a.cols, a: values, exact, size }), dim.unwrap_or(Dim::ONE)))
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
                let plan = Plan::of(&body, slot).map(Box::new);
                (Node::Sum(slot, Box::new(lo), Box::new(hi), Box::new(body), plan), d)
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
            // the first factor itself: 1 · x is x, exact or not
            let Some((first, rest)) = fs.split_first() else { return Some(V::I(1)) };
            let mut acc = run(first, slots, target)?;
            for f in rest {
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
        Node::Sum(s, lo, hi, body, plan) => {
            let (lo, hi) = (run(lo, slots, target)?, run(hi, slots, target)?);
            let whole = |v: V| match v { V::I(i) => Some(i), _ => v.num().as_int() };
            let (lo, hi) = (whole(lo)?, whole(hi)?);
            if i128::from(hi) - i128::from(lo) >= TERMS { return None; }
            if hi < lo { return Some(V::I(0)); }
            if let Some(v) = plan.as_ref().and_then(|p| p.run(*s, lo, hi, slots, target)) { return Some(v); }
            let mut acc = V::I(0);
            for k in lo..=hi {
                slots[*s] = V::I(k);
                acc = acc.add(run(body, slots, target)?)?;
            }
            acc
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{Expr, Val};

    fn strip(n: &mut Node) {
        match n {
            Node::Sum(_, lo, hi, body, plan) => {
                *plan = None;
                strip(lo);
                strip(hi);
                strip(body);
            }
            Node::Add(v) | Node::Mul(v) | Node::Extreme(_, v) | Node::Cmp(v, _) => v.iter_mut().for_each(strip),
            Node::Pow(a, b) | Node::Mod(a, b) => {
                strip(a);
                strip(b);
            }
            Node::F(_, a) => strip(a),
            Node::Cases(v) => v.iter_mut().for_each(|(a, b)| {
                strip(a);
                strip(b);
            }),
            Node::At(arr, i, j) => {
                if let Arr::Row(_, k) | Arr::Col(_, k) = arr { strip(k); }
                strip(i);
                if let Some(j) = j { strip(j); }
            }
            Node::K(_) | Node::Slot(_) => {}
        }
    }
    fn has_plan(n: &Node) -> bool {
        matches!(n, Node::Sum(_, _, _, _, Some(_))) || match n {
            Node::Sum(_, _, _, b, _) | Node::F(_, b) => has_plan(b),
            Node::Add(v) | Node::Mul(v) => v.iter().any(has_plan),
            _ => false,
        }
    }
    fn sym(n: &str) -> Expr { Expr::Sym(n.into()) }
    fn int(i: i128) -> Expr { Expr::C(Val::num(Num::int(i))) }
    fn num(n: Num) -> Expr { Expr::C(Val::num(n)) }
    fn at(a: Expr, i: Expr) -> Expr { Expr::Op(Op::At, vec![a, i]) }
    fn modulo(a: Expr, m: Expr) -> Expr { Expr::Op(Op::Mod, vec![a, m]) }
    fn sum(body: Expr, lo: Expr, hi: Expr) -> Expr { Expr::Sum(Box::new(body), "k".into(), Box::new(lo), Box::new(hi)) }
    fn add(v: Vec<Expr>) -> Expr { Expr::Add(v) }
    fn mul(v: Vec<Expr>) -> Expr { Expr::Mul(v) }
    fn cmp(v: Vec<Expr>, rs: Vec<Rel>) -> Expr { Expr::Cmp(v, rs) }
    fn vector(v: &[Num]) -> Expr { Expr::Vector(v.iter().map(|n| num(*n)).collect()) }
    fn same(a: &Option<Sc>, b: &Option<Sc>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => a.d == b.d && match (a.v, b.v) {
                (Num::R(x), Num::R(y)) => x == y,
                (Num::F(x), Num::F(y)) => x.to_bits() == y.to_bits(),
                _ => false,
            },
            (None, None) => true,
            _ => false,
        }
    }

    /// A sum run as a loop gives exactly what running its body term by term gives, bit for bit, and fails where
    /// that fails.
    #[test]
    fn plans_calculate_as_the_terms_do() {
        let n = 23i64;
        let floats: Vec<Num> = (0..n).map(|k| Num::F(((k * 37 % 11) as f64 - 5.3) / 7.1)).collect();
        let others: Vec<Num> = (0..n).map(|k| Num::F(((k * 13 % 7) as f64 + 0.25).sqrt())).collect();
        // exact zeros around floats, as a padded sequence
        let padded: Vec<Num> = (0..3 * n).map(|k| if k < n || k >= 2 * n { Num::ZERO } else { floats[(k - n) as usize] }).collect();
        let fractions: Vec<Num> = (0..n).map(|k| Num::R(Rat::new(k as i128 * 3 - 7, k as i128 % 5 + 2).unwrap())).collect();
        let big: Vec<Num> = (0..n).map(|k| Num::int(i64::MAX as i128 / 3 - k as i128)).collect();
        let (a, b, p, q, g) = (vector(&floats), vector(&others), vector(&padded), vector(&fractions), vector(&big));
        let m = vector(&(0..n).map(|k| if k < n / 2 { floats[k as usize] } else { fractions[k as usize] }).collect::<Vec<_>>());
        let w = vector(&(0..n).map(|k| Num::int(if k < 2 { 5_000_000_000 } else { k as i128 })).collect::<Vec<_>>());
        let h = vector(&(0..n).map(|k| Num::F(if k < 2 { 1e200 } else { k as f64 })).collect::<Vec<_>>());
        let z = vector(&(0..n + 4).map(|k| Num::F(if k % 2 == 0 { 0.5 } else { -0.5 })).collect::<Vec<_>>());
        let i = || sym("i");
        let bodies = vec![
            // the periodic correlation: mod(k − i, n)
            sum(mul(vec![at(a.clone(), modulo(add(vec![sym("k"), mul(vec![int(-1), i()])]), int(n as i128))), at(b.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // the aperiodic one over a padded sequence: exact zeros times floats
            sum(mul(vec![at(p.clone(), add(vec![sym("k"), mul(vec![int(-1), i()]), int(2 * n as i128 - 2)])), at(a.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // exact fractions, a factor without k, a slope of −2 and a negative modulus
            sum(mul(vec![num(Num::R(Rat::new(2, 3).unwrap())), at(q.clone(), modulo(add(vec![mul(vec![int(-2), sym("k")]), i()]), int(-(n as i128)))), at(q.clone(), sym("k"))]), int(0), i()),
            // products past 64 bits
            sum(mul(vec![at(g.clone(), sym("k")), at(g.clone(), modulo(add(vec![sym("k"), i()]), int(n as i128)))]), int(0), int(4)),
            // an index past the end for large i: fails both ways
            sum(at(a.clone(), add(vec![sym("k"), i()])), int(0), int(5)),
            // a sum in a sum's factor
            sum(mul(vec![at(b.clone(), sym("k")), sum(at(a.clone(), sym("k")), int(0), i())]), int(0), int(3)),
            // the aperiodic correlation with an indicator: the terms where it's 0 left out
            sum(mul(vec![cmp(vec![int(0), add(vec![sym("k"), mul(vec![int(-1), i()])]), int(n as i128)], vec![Rel::Le, Rel::Lt]), at(a.clone(), modulo(add(vec![sym("k"), mul(vec![int(-1), i()])]), int(n as i128))), at(b.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // over exact fractions (left out, the zeros would be exact) and over a padded sequence (some exact)
            sum(mul(vec![cmp(vec![sym("k"), i()], vec![Rel::Ge]), at(q.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            sum(mul(vec![at(p.clone(), add(vec![sym("k"), int(n as i128)])), cmp(vec![sym("k"), i()], vec![Rel::Lt]), at(b.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // reads past the end where the indicator is 0: fails both ways
            sum(mul(vec![cmp(vec![sym("k"), i()], vec![Rel::Le]), at(a.clone(), add(vec![sym("k"), int(n as i128 - 1), mul(vec![int(-1), i()])]))]), int(0), int(n as i128 - 1)),
            // a slope of −2 and =, >, ≠, and a comparison with a modulo (each term compared, none left out)
            sum(mul(vec![cmp(vec![mul(vec![int(-2), sym("k")]), mul(vec![int(-1), i()])], vec![Rel::Eq]), at(a.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            sum(mul(vec![at(b.clone(), sym("k")), cmp(vec![int(n as i128), mul(vec![int(2), sym("k")]), i()], vec![Rel::Gt, Rel::Ge])]), int(0), int(n as i128 - 1)),
            sum(mul(vec![cmp(vec![sym("k"), i()], vec![Rel::Ne]), at(a.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            sum(mul(vec![cmp(vec![modulo(add(vec![sym("k"), i()]), int(3)), int(0)], vec![Rel::Eq]), at(a.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // floats that cancel to 0 in the window
            sum(mul(vec![cmp(vec![sym("k"), int(2)], vec![Rel::Lt]), at(z.clone(), add(vec![sym("k"), i()]))]), int(0), int(3)),
            // a bound from a negative slope: i − k ≤ 2
            sum(mul(vec![cmp(vec![add(vec![i(), mul(vec![int(-1), sym("k")])]), int(2)], vec![Rel::Le]), at(a.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // a modulus past the end: reads where the indicator is 0 fail both ways
            sum(mul(vec![cmp(vec![sym("k"), i()], vec![Rel::Lt]), at(a.clone(), modulo(sym("k"), int(n as i128 + 3)))]), int(0), int(n as i128 + 2)),
            // exact everywhere: left out, the zeros are exact; and with a float factor without k
            sum(mul(vec![cmp(vec![int(0), add(vec![sym("k"), mul(vec![int(-1), i()])])], vec![Rel::Le]), at(q.clone(), sym("k")), at(q.clone(), modulo(add(vec![sym("k"), mul(vec![int(-1), i()])]), int(n as i128)))]), int(0), int(n as i128 - 1)),
            sum(mul(vec![num(Num::F(0.1)), cmp(vec![sym("k"), i()], vec![Rel::Gt]), at(q.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
            // reads before the indicator: in the terms where it's 0 they still run first, past 64 bits a float, past
            // the floats a failure
            sum(mul(vec![at(w.clone(), sym("k")), at(w.clone(), sym("k")), cmp(vec![sym("k"), i()], vec![Rel::Ge])]), int(0), int(n as i128 - 1)),
            sum(mul(vec![at(h.clone(), sym("k")), at(h.clone(), sym("k")), cmp(vec![sym("k"), i()], vec![Rel::Ge])]), int(0), int(n as i128 - 1)),
            // exact values in the window, floats outside: the float zeros left out would make the sum a float
            sum(mul(vec![cmp(vec![sym("k"), i()], vec![Rel::Ge]), at(m.clone(), sym("k"))]), int(0), int(n as i128 - 1)),
        ];
        let units = crate::units::Units::default();
        for (number, body) in bodies.iter().enumerate() {
            let program = compile(body, &["i".to_string()], None, &units, None).unwrap_or_else(|| panic!("body {number} doesn't compile"));
            assert!(has_plan(&program.node), "body {number} has no plan");
            let mut terms = Program { node: program.node.clone(), ..program };
            strip(&mut terms.node);
            let program = compile(body, &["i".to_string()], None, &units, None).unwrap();
            for i in 0..n as i128 {
                let (planned, termwise) = (program.run(&[i], &|_, _| None), terms.run(&[i], &|_, _| None));
                assert!(same(&planned, &termwise), "body {number} at {i}: {planned:?} as a loop, {termwise:?} term by term");
            }
        }
    }
}
