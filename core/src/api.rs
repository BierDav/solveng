//! What the Typst plugin calls: requests and answers as plain data.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::env::{Env, Kind, Lower};
use crate::eval::{complex_value, dim_of, eval_f, value};
use crate::expr::{Expr, simp};
use crate::format::{self, Cfg, pick, shown};
use crate::parse::{self, Ctx, ParamType};
use crate::render::R;
use crate::sheet::{Out, Sheet};
use crate::units::{UnitExpr, Units};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineReq {
    pub src: String,
    pub cfg: Cfg,
    #[serde(default = "yes")]
    pub listed: bool,
}

fn yes() -> bool {
    true
}

/// Calculates a line against the worksheet so far.
pub fn line(env: &mut Env, req: &LineReq) -> Out {
    match Sheet::new(env, &req.cfg, req.listed) {
        Ok(s) => s.run(&req.src),
        Err(e) => Out { errors: vec![e], ..Out::default() },
    }
}

/// `#value("…")`: the result of an expression alone, as markup, against the worksheet so far, which it leaves as
/// it is. An expression is shown like `… =` (a clause of its own picks the unit or form: `"t => min"`), a
/// function's name alone like its body. Nothing can be defined here.
pub fn show_value(env: &Env, req: &LineReq) -> Result<String, String> {
    let src = req.src.trim();
    let chars: Vec<char> = src.chars().collect();
    if let Ok(Some(n)) = solveng_names::scan(&chars, 0)
        && n.end == chars.len()
        && let Some(f) = env.funs.get(&n.value)
    {
        let units = Units::lexical(&req.cfg, env, "")?;
        return Ok(R { units: &units, cfg: &req.cfg, exact: true }.expr(&f.body).0);
    }
    let run = |src: &str| line(&mut env.clone(), &LineReq { src: src.into(), listed: false, ..req.clone() });
    // as written when it shows a result (t = min, x ->), else its value
    let written = run(src);
    // with a trailing = or -> of its own, its problems are its own: "U => mV" with U unknown is about U, not a
    // comparison with a variable mV
    let units = Units::lexical(&req.cfg, env, src)?;
    let ctx = Ctx { units: &units, is_fn: &|n| env.funs.contains_key(n), is_var: &|n| env.vars.contains_key(n) };
    let trailing = parse::parse_line(src, &ctx).is_ok_and(|l| l.trail.is_some());
    let out = if written.mark.is_some() || !written.defined.is_empty() || trailing { written } else { run(&format!("{src} =>")) };
    if !out.defined.is_empty() {
        let n = &out.defined[0];
        return Err(format!("nothing can be defined here – define {n} in the worksheet with :=, then #value(\"{n}\") shows it"));
    }
    if let Some(e) = out.errors.into_iter().next() {
        return Err(e);
    }
    out.result.ok_or_else(|| "this has no value to show – an expression like \"U / 2\" or \"f(2)\"".to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DefinedReq {
    pub cfg: Cfg,
    /// The values as markup too, as `defined` shows them; false leaves `values` empty: what editors read (the plain
    /// value) without rendering every array, which costs far more than the rest.
    #[serde(default = "yes")]
    pub markup: bool,
}

/// One definition, for defined() and editors.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub name: String,
    pub kind: Kind,
    pub listed: bool,
    /// The name as markup (with its parameters for a function).
    pub lhs: String,
    /// The value, and the SI value when asked for and different.
    pub values: Vec<String>,
    /// "=" or the relation of an inequality's boundary.
    pub rel: String,
    /// The value in plain text: "2.988 V", "(x: A): V = x [2 Ω]" (a function's return unit when its parameters
    /// have units).
    pub plain: String,
    /// The value in SI units and the unit it's shown in, when it has a value.
    pub si: Option<f64>,
    pub unit: Option<String>,
}

pub fn defined(env: &Env, req: &DefinedReq) -> Result<Vec<Row>, String> {
    let units = Units::lexical(&req.cfg, env, "")?;
    let cfg = &req.cfg;
    let r = R { units: &units, cfg, exact: true };
    let mut rows = vec![];
    for e in &env.order {
        if let Some(f) = env.funs.get(&e.name) {
            let ps: Vec<String> = f.params.iter().map(|p| format::name(&p.name)).collect();
            let ptext: Vec<String> = f
                .params
                .iter()
                .map(|p| match &p.ty {
                    Some(ParamType::Unit(u)) => format!("{}: {}", p.name, units.text(u)),
                    Some(ParamType::Any) => format!("{}: any", p.name),
                    None => p.name.clone(),
                })
                .collect();
            rows.push(Row {
                name: e.name.clone(),
                kind: Kind::Function,
                listed: e.listed,
                lhs: format!("{}({})", format::name(&e.name), ps.join(", ")),
                values: if req.markup { vec![r.expr(&f.body).0] } else { vec![] },
                rel: "=".into(),
                // what it returns, when every parameter has a unit: (x: Ω): A = x/R
                plain: match f.ret.clone() {
                    Some(d) => format!("({}): {} = {}", ptext.join(", "), if d.is_one() { "1".into() } else { units.text(&units.auto(&d)) }, f.src),
                    None => format!("({}) = {}", ptext.join(", "), f.src),
                },
                si: None,
                unit: None,
            });
            continue;
        }
        let Some(v) = env.vars.get(&e.name) else { continue };
        let bound = env.bind_with_units(&v.expr, &BTreeSet::new(), &units).unwrap_or(v.expr.clone());
        let mut si = None;
        let mut shown_unit = None;
        let complex = complex_value(&bound).ok().filter(|z| !z.is_real());
        let (values, plain) = match (complex, value(&bound)) {
            (Some(z), _) => {
                let values = if req.markup { vec![format::complex(&z, v.unit.as_ref(), None, &units, cfg)?.0] } else { vec![] };
                (values, format::complex_plain(&z, v.unit.as_ref(), &units, cfg))
            }
            (None, Ok(val)) => {
                si = Some(val.v.f());
                let s = pick(&val, v.unit.as_ref(), None, &units, cfg)?;
                shown_unit = Some(units.text(&s.u));
                let mut vs = if req.markup { vec![shown(&s, &units, cfg).0] } else { vec![] };
                if req.markup && cfg.show_si && !val.d.is_one() {
                    let si = units.auto(&val.d);
                    if si != s.u {
                        let s2 = pick(&val, Some(&si), None, &units, cfg)?;
                        vs.push(shown(&s2, &units, cfg).0);
                    }
                }
                (vs, format::plain(&val, v.unit.as_ref(), &units, cfg))
            }
            (None, Err(_)) => {
                fn vector_plain(e: &Expr, want: Option<&UnitExpr>, units: &Units, cfg: &Cfg) -> String {
                    if let Expr::Vector(v) = e {
                        return format!("[{}]", v.iter().map(|e| vector_plain(e, want, units, cfg)).collect::<Vec<_>>().join(", "));
                    }
                    value(e).map(|v| format::plain(&v, want, units, cfg)).unwrap_or_default()
                }
                let plain = if matches!(bound, Expr::Vector(_)) { vector_plain(&bound, v.unit.as_ref(), &units, cfg) } else { String::new() };
                (if req.markup { vec![r.expr(&simp(&bound)).0] } else { vec![] }, plain)
            },
        };
        rows.push(Row {
            name: e.name.clone(),
            kind: e.kind,
            listed: e.listed,
            lhs: format::name(&e.name),
            values,
            rel: v.rel.map(crate::render::rel).unwrap_or("=").to_string(),
            plain,
            si,
            unit: shown_unit,
        });
    }
    Ok(rows)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnitReq {
    pub cfg: Cfg,
    pub src: String,
}

/// Whether text reads as a unit (for restyling casts and types in an equation as written): its markup.
pub fn unit_markup(req: &UnitReq) -> Option<String> {
    // the unit bindings written in it, with their names
    let units = Units::lexical(&req.cfg, &Env::default(), &req.src).ok()?;
    let s = req.src.trim();
    if s == "⦅any⦆" {
        return Some(format::unit(&UnitExpr::one("any"), &units, &req.cfg));
    }
    let p = units.parse_simplified(&s.replace('"', " ")).ok()?;
    Some(format::unit(&p.u, &units, &req.cfg))
}

// ---------- compile ----------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompileReq {
    pub cfg: Cfg,
    pub src: String,
    pub params: Vec<String>,
    pub unit: Option<String>,
    #[serde(default)]
    pub units: IndexMap<String, String>,
}

/// An expression ready to evaluate: parameters in order, their unit factors, the result's factor.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Compiled {
    pub expr: Expr,
    pub params: Vec<String>,
    /// Factor to SI of plain numbers per parameter.
    pub factors: Vec<f64>,
    /// Dimension per parameter with a unit (as exponents ×60), for checking values passed as text.
    pub dims: Vec<Option<crate::dim::Dim>>,
    pub out: f64,
    /// Expected result dimension, retained for parameters whose dimension is known only at a call.
    #[serde(default)]
    pub out_dim: Option<crate::dim::Dim>,
    pub cfg: Cfg,
}

pub fn compile(env: &Env, req: &CompileReq) -> Result<Compiled, String> {
    let unit_sources = req.units.values().cloned().chain(req.unit.iter().cloned()).collect::<Vec<_>>().join(" ");
    let units = Units::lexical(&req.cfg, env, &format!("{} {unit_sources}", req.src))?;
    let is_fn = |n: &str| env.funs.contains_key(n);
    let is_var = |n: &str| env.vars.contains_key(n);
    let ctx = Ctx { units: &units, is_fn: &is_fn, is_var: &is_var };
    let line = parse::parse_line(&req.src, &ctx)?;
    let [parse::Stmt::Expr(a)] = line.stmts.as_slice() else { return Err("an expression, like \"U^2/R\"".into()) };
    let ps: Vec<String> = req.params.iter().map(|p| parse::greek(p)).collect();
    if ps.iter().enumerate().any(|(i, p)| ps[..i].contains(p)) {
        return Err("duplicate parameter names after normalization".into());
    }
    let mut lo = Lower::new(env, &units);
    lo.params = ps.iter().cloned().collect();
    let e = simp(&lo.expr(a)?);
    let mut pending = vec![&e];
    while let Some(part) = pending.pop() {
        if let Expr::Call(name, _) = part { return Err(format!("{name} isn't defined – define it before compiling")); }
        pending.extend(part.children());
    }
    let ps = if ps.is_empty() { e.syms() } else { ps };
    let miss: Vec<String> = e.syms().into_iter().filter(|s| !ps.contains(s)).collect();
    if !miss.is_empty() {
        return Err(format!("{} is neither defined nor a parameter", miss.iter().map(|m| format!("'{m}'")).collect::<Vec<_>>().join(", ")));
    }
    let mut factors = vec![];
    let mut dims = vec![];
    for p in &ps {
        match req.units.iter().find(|(k, _)| parse::greek(k) == *p) {
            Some((_, u)) => {
                let pu = units.parse(u, false).map_err(|e| format!("units: {e}"))?;
                factors.push(pu.f.f());
                dims.push(Some(pu.d));
            }
            None => {
                factors.push(1.0);
                dims.push(None);
            }
        }
    }
    for k in req.units.keys() {
        if !ps.contains(&parse::greek(k)) {
            return Err(format!("units: '{k}' is not a parameter (parameters: {})", ps.join(", ")));
        }
    }
    let pd = |n: &str| ps.iter().position(|p| p == n).and_then(|i| dims[i].clone());
    dim_of(&e, &pd)?;
    let mut out = 1.0;
    let mut out_dim = None;
    if let Some(u) = &req.unit {
        let pu = units.parse(u, false).map_err(|e| format!("unit: {e}"))?;
        out = pu.f.f();
        out_dim = Some(pu.d.clone());
        // with the units of all parameters known, the unit of the result can be checked now
        if dims.iter().all(|d| d.is_some()) {
            let pd = |n: &str| ps.iter().position(|p| p == n).and_then(|i| dims[i].clone());
            if let Some(d) = dim_of(&e, &pd)? {
                if d != pu.d {
                    return Err(format!("the result has unit {}, not {}", format::dim_text(&d, &units), described_source(u, &units)));
                }
            }
        }
    }
    Ok(Compiled { expr: e, params: ps, factors, dims, out, out_dim, cfg: req.cfg.clone() })
}

/// An argument: a number (in the parameter's unit) or a value as text ("5 V").
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Arg {
    Num(f64),
    Text(String),
}

pub fn compiled_eval(l: &Compiled, args: &[Arg]) -> Result<Option<f64>, String> {
    if args.len() != l.params.len() {
        return Err(format!("the function takes {} argument(s) ({}), got {}", l.params.len(), l.params.join(", "), args.len()));
    }
    let units = Units::configured(&l.cfg)?;
    let mut xs = vec![];
    let mut dims = l.dims.clone();
    for (i, a) in args.iter().enumerate() {
        xs.push(match a {
            Arg::Num(x) => x * l.factors[i],
            Arg::Text(s) => {
                let p = units.parse(s, true).map_err(|e| format!("{}: {}", l.params[i], described_source(&e, &units)))?;
                if let Some(d) = &l.dims[i] {
                    if *d != p.d {
                        return Err(format!("{} = {} doesn't have the unit of {}", l.params[i], described_source(s, &units), l.params[i]));
                    }
                }
                dims[i] = Some(p.d);
                p.f.f()
            }
        });
    }
    let result_dim = dim_of(&l.expr, &|n| l.params.iter().position(|p| p == n).and_then(|i| dims[i].clone()))?;
    if let (Some(actual), Some(expected)) = (&result_dim, &l.out_dim) {
        if actual != expected { return Err("the result does not have the requested result-unit".into()); }
    }
    let r = eval_f(&l.expr, &|n| l.params.iter().position(|p| p == n).map(|i| xs[i]));
    Ok(r.map(|v| v / l.out).filter(|v| v.is_finite()))
}

/// A value of an expression of defined names (for graph ranges): (SI value, dims) or a message.
pub fn quantity(env: &Env, cfg: &Cfg, src: &str) -> Result<(f64, crate::dim::Dim), String> {
    let units = Units::lexical(cfg, env, src)?;
    let is_fn = |n: &str| env.funs.contains_key(n);
    let is_var = |n: &str| env.vars.contains_key(n);
    let ctx = Ctx { units: &units, is_fn: &is_fn, is_var: &is_var };
    let line = parse::parse_line(src, &ctx)?;
    let [parse::Stmt::Expr(a)] = line.stmts.as_slice() else { return Err(format!("'{src}' isn't a value")) };
    let e = Lower::new(env, &units).expr(a)?;
    let v = value(&e).map_err(|e| e.message())?;
    Ok((v.v.f(), v.d))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClearReq {
    /// The names as written: `x`, `f`, `f(x)` (a function's parameters are ignored).
    pub names: Vec<String>,
}

/// Forgets the names; problems for what isn't a name or isn't defined.
pub fn clear(env: &mut Env, req: &ClearReq) -> Vec<String> {
    let mut errors = vec![];
    for src in &req.names {
        let name = match parse::lex(src).as_deref() {
            Ok([parse::Tok::Name(n) | parse::Tok::Quoted(n), rest @ ..])
                if rest.is_empty() || complete_call_tail(rest) =>
            {
                n.clone()
            }
            _ => {
                errors.push(format!("clear: '{}' isn't a name – clear(\"x\", \"f\") or clear(all: true)", src.trim()));
                continue;
            }
        };
        if !env.clear(&name) {
            errors.push(format!("clear: '{name}' isn't defined"));
        }
    }
    errors
}


fn complete_call_tail(tokens: &[parse::Tok]) -> bool {
    if tokens.first() != Some(&parse::Tok::Op("(")) { return false; }
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        match t {
            parse::Tok::Op("(") => depth += 1,
            parse::Tok::Op(")") => {
                if depth == 0 { return false; }
                depth -= 1;
                if depth == 0 { return i + 1 == tokens.len(); }
            }
            _ => {}
        }
    }
    false
}

// A diagnostic describes lexical values by their presentation, never by their transport encoding.
fn described_source(source: &str, units: &Units) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some((before, after)) = rest.split_once('⟦') {
        out.push_str(before);
        let Some((encoded, tail)) = after.split_once('⟧') else { out.push_str("[lexical value]"); return out; };
        let display = crate::bindings::Binding::decode(encoded).ok().map(|binding| {
            let mut local = units.clone();
            local.map.extend(binding.units);
            match binding.expr {
                Expr::C(v) => v.u.map(|u| local.text(&u)).unwrap_or_else(|| binding.identity.unwrap_or("value".into())),
                _ => binding.identity.unwrap_or("constant".into()),
            }
        }).unwrap_or_else(|| "[lexical value]".into());
        out.push_str(&display);
        rest = tail;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support as t;

    fn run(env: &mut Env, s: &str) {
        let src = t::src(s, env);
        let o = line(env, &LineReq { src, cfg: Cfg::default(), listed: true });
        assert!(o.errors.is_empty(), "{s}: {:?}", o.errors);
    }

    #[test]
    fn clear_forgets_values_and_functions() {
        let mut env = Env::default();
        run(&mut env, "x := 2");
        run(&mut env, "f(t) := t^2");
        run(&mut env, "tau := 3");
        let req = |names: &[&str]| ClearReq { names: names.iter().map(|n| n.to_string()).collect() };
        assert!(clear(&mut env, &req(&["x", "f(t)", "tau"])).is_empty());
        assert!(env.vars.is_empty() && env.funs.is_empty() && env.order.is_empty());
        assert_eq!(clear(&mut env, &req(&["x", "1 + y"])), ["clear: 'x' isn't defined", "clear: '1 + y' isn't a name – clear(\"x\", \"f\") or clear(all: true)"]);
        // a value and a function share a name: defining one replaces the other
        run(&mut env, "g(t) := t");
        run(&mut env, "g := 1");
        assert!(env.funs.is_empty());
        assert!(clear(&mut env, &req(&["g()"])).is_empty());
        assert!(env.vars.is_empty());
    }

    #[test]
    fn compile_works() {
        let mut env = Env::default();
        run(&mut env, "R := 50 Ω");
        let mut units = IndexMap::new();
        units.insert("U".to_string(), t::unit("V"));
        let l = compile(&env, &CompileReq { cfg: Cfg::default(), src: "U^2/R".into(), params: vec!["U".into()], unit: Some(t::unit("W")), units }).unwrap();
        assert_eq!(compiled_eval(&l, &[Arg::Num(10.0)]).unwrap(), Some(2.0));
        assert_eq!(compiled_eval(&l, &[Arg::Text(format!("20000 {}", t::unit("mV")))]).unwrap(), Some(8.0));
        // real values only: √−1 has none
        let l = compile(&env, &CompileReq { cfg: Cfg::default(), src: "⦇sqrt⦈(x)".into(), params: vec![], unit: None, units: IndexMap::new() }).unwrap();
        assert_eq!(compiled_eval(&l, &[Arg::Num(-1.0)]).unwrap(), None);
    }

    #[test]
    fn rows() {
        let mut env = Env::default();
        run(&mut env, "R := 7.2 kΩ");
        run(&mut env, "f(x) := x^2");
        let rs = defined(&env, &DefinedReq { cfg: Cfg::default(), markup: true }).unwrap();
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].plain, "7.2 kΩ");
        assert_eq!(rs[1].plain, "(x) = x^2");
    }

    #[test]
    fn rows_show_what_functions_return() {
        let mut env = Env::default();
        run(&mut env, "R := 2 Ω");
        run(&mut env, "o(x: Ω) := x");
        run(&mut env, "i(u: V) := u/R");
        run(&mut env, "p(u: V, t: s) := u^2/R t");
        run(&mut env, "q(x: m, y: m) := x/y");
        run(&mut env, "a(x: ⦅any⦆) := 2 x");
        run(&mut env, "n(x) := x");
        let rs = defined(&env, &DefinedReq { cfg: Cfg::default(), markup: true }).unwrap();
        let plain = |name: &str| rs.iter().find(|r| r.name == name).unwrap().plain.clone();
        assert_eq!(plain("o"), "(x: Ω): Ω = x");
        assert_eq!(plain("i"), "(u: V): A = u / R");
        assert_eq!(plain("p"), "(u: V, t: s): J = u^2 / R t");
        assert_eq!(plain("q"), "(x: m, y: m): 1 = x / y");
        // a type that follows what's passed, or none, leaves the result's unit open
        assert_eq!(plain("a"), "(x: any) = 2 x");
        assert_eq!(plain("n"), "(x) = x");
    }

    #[test]
    fn rows_without_markup_are_the_same_rows_without_values() {
        let mut env = Env::default();
        run(&mut env, "R := 7.2 kΩ");
        run(&mut env, "f(x) := x^2");
        run(&mut env, "v := vec(1, 2, 3)");
        run(&mut env, "M := mat(1, 2; 3, 4)");
        run(&mut env, "z := sqrt(-4)");
        run(&mut env, "s := y + 1");
        let cfg = Cfg { show_si: true, ..Cfg::default() };
        let full = defined(&env, &DefinedReq { cfg: cfg.clone(), markup: true }).unwrap();
        let bare = defined(&env, &DefinedReq { cfg, markup: false }).unwrap();
        assert_eq!(full.len(), bare.len());
        for (f, b) in full.iter().zip(&bare) {
            assert!(!f.values.is_empty() && b.values.is_empty(), "{}", f.name);
            assert_eq!((&f.name, f.kind, f.listed, &f.lhs, &f.rel, &f.plain, f.si, &f.unit), (&b.name, b.kind, b.listed, &b.lhs, &b.rel, &b.plain, b.si, &b.unit));
        }
        // an older request without the field still gets the markup
        let r: DefinedReq = serde_json::from_str(&format!("{{\"cfg\": {}}}", serde_json::to_string(&Cfg::default()).unwrap())).unwrap();
        assert!(r.markup);
    }
}
