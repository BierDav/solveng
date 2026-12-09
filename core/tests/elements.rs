//! Element definitions as Mathcad calculates them (one index at a time, earlier elements in place), their speed,
//! vectorize (arrow), mod and round.
mod support;

use std::time::{Duration, Instant};

use solveng_core::env::Env;
use solveng_core::eval::value;
use solveng_core::expr::{Expr, simp};
use solveng_core::num::{Num, Rat};

fn ok(env: &mut Env, src: &str) {
    support::run(env, src);
}
fn err(env: &mut Env, src: &str) -> String {
    support::fails(env, src)
}
fn bound(env: &Env, n: &str) -> Expr {
    simp(&support::bind(env, &env.vars[n].expr))
}
fn num(env: &Env, n: &str) -> f64 {
    value(&bound(env, n)).unwrap_or_else(|e| panic!("{n}: {e:?}")).v.f()
}
fn elements(e: &Expr) -> Vec<Expr> {
    match e {
        Expr::Vector(v) => v.clone(),
        Expr::Matrix(rs) => rs.concat(),
        e => panic!("no vector or matrix: {e:?}"),
    }
}
/// The SI values of a vector or matrix, row by row.
fn nums(env: &Env, n: &str) -> Vec<f64> {
    elements(&bound(env, n)).iter().map(|e| value(e).unwrap_or_else(|x| panic!("{n}: {e:?}: {x:?}")).v.f()).collect()
}
fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9 * (1.0 + y.abs()))
}
fn rat(n: i128, d: i128) -> Num {
    Num::R(Rat::new(n, d).unwrap())
}
/// ±1 chips from a linear congruential generator, as `vec(…)`, and as numbers.
fn chips(n: usize, seed: u64) -> (String, Vec<f64>) {
    let mut s = seed;
    let v: Vec<f64> = (0..n).map(|_| {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        if (s >> 33) & 1 == 1 { 1.0 } else { -1.0 }
    }).collect();
    (format!("vec({})", v.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(", ")), v)
}
/// The periodic cross-correlation R[l] = Σ a[(m − l) mod N] b[m], for l from 0 to N.
fn correlation(a: &[f64], b: &[f64]) -> Vec<f64> {
    let n = a.len() as i64;
    (0..=n).map(|l| (0..n).map(|m| a[(m - l).rem_euclid(n) as usize] * b[m as usize]).sum()).collect()
}

#[test]
fn recurrences_read_the_elements_defined_so_far() {
    let mut env = Env::default();
    ok(&mut env, "a[0] := 1");
    ok(&mut env, "a[1] := 0");
    ok(&mut env, "n := 2..9");
    ok(&mut env, "a[n] := a[n-1] + a[n-2]");
    assert!(close(&nums(&env, "a"), &[1.0, 0.0, 1.0, 1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 21.0]));
    // a difference equation with fractions stays exact
    ok(&mut env, "y[0] := 1");
    ok(&mut env, "k := 1..9");
    ok(&mut env, "y[k] := y[k-1]/2 + 1");
    assert_eq!(value(&elements(&bound(&env, "y"))[3]).unwrap().v, rat(15, 8));
    // with units: the elements are read in the unit the body gives
    ok(&mut env, "s[0] := [2 m]");
    ok(&mut env, "s[k] := s[k-1] + [3 m]");
    assert!(close(&nums(&env, "s"), &(0..10).map(|i| 2.0 + 3.0 * i as f64).collect::<Vec<_>>()));
    // elements not defined yet are 0
    ok(&mut env, "z[5] := 1");
    ok(&mut env, "j := 1..5");
    ok(&mut env, "z[j] := z[j-1] + j");
    assert!(close(&nums(&env, "z"), &[0.0, 1.0, 3.0, 6.0, 10.0, 15.0]));
    // a matrix, row by row: each element reads the row above
    ok(&mut env, "r := 1..3");
    ok(&mut env, "c := 0..2");
    ok(&mut env, "P[0, c] := 1");
    ok(&mut env, "P[r, c] := P[r-1, c] (c + 1)");
    assert!(close(&nums(&env, "P"), &[1.0, 1.0, 1.0, 1.0, 2.0, 3.0, 1.0, 4.0, 9.0, 1.0, 8.0, 27.0]));
    // reading past the elements defined so far is a problem at that element
    let e = err(&mut env, "q[n] := q[n-1] + 1");
    assert!(e.contains("q[2]") && e.contains("outside"), "{e}");
}

#[test]
fn the_body_is_calculated_with_the_index_standing_for_its_value() {
    let mut env = Env::default();
    ok(&mut env, "n := 0..4");
    ok(&mut env, "C := mat(1, 1; 0, 1)");
    ok(&mut env, "s := vec(1, 2)");
    // matrix powers and products whose bounds are the index
    ok(&mut env, "r[n] := at(C^n s, 0)");
    assert!(close(&nums(&env, "r"), &[1.0, 3.0, 5.0, 7.0, 9.0]));
    ok(&mut env, "p[n] := at(prod(C, k, 1, n + 1) s, 0)");
    assert!(close(&nums(&env, "p"), &[3.0, 5.0, 7.0, 9.0, 11.0]));
    ok(&mut env, "f(m) := sum_(k=0)^m k");
    // sums side by side and nested, each with an index k of its own
    ok(&mut env, "g[n] := f(n) + sum_(k=0)^n k");
    ok(&mut env, "h2[n] := sum_(k=0)^n sum_(k=0)^k 1");
    assert!(close(&nums(&env, "h2"), &[1.0, 3.0, 6.0, 10.0, 15.0]));
    assert!(close(&nums(&env, "g"), &[0.0, 2.0, 6.0, 12.0, 20.0]));
    // names without a value: symbolic elements, calculated once the name has one
    ok(&mut env, "τ[n] := n T");
    ok(&mut env, "T := [10 ms]");
    assert!(close(&nums(&env, "τ"), &[0.0, 0.01, 0.02, 0.03, 0.04]));
    // exact while rational, a float where it isn't
    ok(&mut env, "h[n] := n/3");
    assert_eq!(value(&elements(&bound(&env, "h"))[2]).unwrap().v, rat(2, 3));
    ok(&mut env, "w[n] := sqrt(n)");
    assert!(close(&nums(&env, "w"), &[0.0, 1.0, 2f64.sqrt(), 3f64.sqrt(), 2.0]));
    assert!(err(&mut env, "e[n] := vec(n, n)").contains("single value"));
}

#[test]
fn a_long_correlation_is_fast() {
    // R[l] = Σ a[mod(m − l, N)] b[m]: 497 lags of 496 terms, about 250 000 terms
    for normalized in [false, true] {
        let n = 496;
        let ((va, a), (vb, b)) = (chips(n, 1), chips(n, 2));
        let mut env = Env::default();
        ok(&mut env, &format!("N := {n}"));
        let scale = if normalized { " / sqrt(N)" } else { "" };
        ok(&mut env, &format!("a := {va}{scale}"));
        ok(&mut env, &format!("b := {vb}{scale}"));
        ok(&mut env, "l := 0..N");
        let start = Instant::now();
        ok(&mut env, "R[l] := sum_(m=0)^(N-1) a[mod(m - l, N)] b[m]");
        let took = start.elapsed();
        // generous: a debug build, a busy machine; the symbolic calculation took minutes
        assert!(took < Duration::from_secs(20), "{took:?}");
        let want: Vec<f64> = correlation(&a, &b).iter().map(|r| if normalized { r / n as f64 } else { *r }).collect();
        assert!(close(&nums(&env, "R"), &want));
        if !normalized {
            // whole numbers stay exact
            assert!(elements(&bound(&env, "R")).iter().all(|e| matches!(e, Expr::C(v) if v.v.is_exact())));
        }
        // one lag as a function, evaluated directly
        ok(&mut env, "K(x, y, l) := sum_(m=0)^(rows(y) - 1) x[mod(m - l, rows(x))] y[m]");
        ok(&mut env, "q := K(a, b, 3)");
        assert!((num(&env, "q") - want[3]).abs() < 1e-9);
    }
}

#[test]
fn an_aperiodic_correlation_with_extremes_in_its_bounds_is_fast() {
    // S[s] = Σ a[k − s + N − 1] b[k] over the overlap, k from max(0, s − N + 1) to N − 1 + min(0, s − N + 1): the
    // 2N − 1 lags of kkf_aper, 991 for 496 samples
    let n = 496;
    let ((va, a), (vb, b)) = (chips(n, 5), chips(n, 6));
    let mut env = Env::default();
    ok(&mut env, &format!("N := {n}"));
    ok(&mut env, &format!("a := {va}"));
    ok(&mut env, &format!("b := {vb}"));
    ok(&mut env, "s := 0..2 N - 2");
    let start = Instant::now();
    ok(&mut env, "S[s] := sum_(k=max(0, s - N + 1))^(N - 1 + min(0, s - N + 1)) a[k - s + N - 1] b[k]");
    let took = start.elapsed();
    // generous: a debug build, a busy machine; element by element symbolically it took seconds natively
    assert!(took < Duration::from_secs(20), "{took:?}");
    let n = n as i64;
    let want: Vec<f64> = (0..2 * n - 1).map(|s| {
        let sigma = s - n + 1;
        (sigma.max(0)..n + sigma.min(0)).map(|k| a[(k - sigma) as usize] * b[k as usize]).sum()
    }).collect();
    assert!(close(&nums(&env, "S"), &want));
    // calculated, not kept as formulas: every element is a number, exact for whole numbers
    assert!(elements(&env.vars["S"].expr).iter().all(|e| matches!(e, Expr::C(v) if v.v.is_exact())));
    // max and min of values with different units are a problem, as they are symbolically
    ok(&mut env, "t := 0..2");
    assert!(err(&mut env, "u[t] := max(t, [1 m])").contains("matching units"));
}

#[test]
fn an_aperiodic_correlation_with_an_indicator_is_fast() {
    // the same lags as a periodic sum with an indicator for the overlap: S[s] = Σ (0 ≤ k − s + N − 1 < N)
    // a[(k − s + N − 1) mod N] b[k] over all k, of exact chips and of float samples
    let n = 496;
    let ((va, a), (vb, b)) = (chips(n, 5), chips(n, 6));
    let mut env = Env::default();
    ok(&mut env, &format!("N := {n}"));
    ok(&mut env, &format!("a := {va}"));
    ok(&mut env, &format!("b := {vb}"));
    ok(&mut env, "f := a / sqrt(N)");
    ok(&mut env, "s := 0..2 N - 2");
    let start = Instant::now();
    ok(&mut env, "S[s] := sum_(k=0)^(N - 1) (0 <= k - s + N - 1 < N) a[mod(k - s + N - 1, N)] b[k]");
    ok(&mut env, "F[s] := sum_(k=0)^(N - 1) (0 <= k - s + N - 1 < N) f[mod(k - s + N - 1, N)] b[k]");
    let took = start.elapsed();
    // about 150 ms in a debug build (12 ms in release); term by term it took 0.6 s
    assert!(took < Duration::from_millis(450), "{took:?}");
    let n = n as i64;
    let want: Vec<f64> = (0..2 * n - 1).map(|s| {
        let sigma = s - n + 1;
        (sigma.max(0)..n + sigma.min(0)).map(|k| a[(k - sigma) as usize] * b[k as usize]).sum()
    }).collect();
    assert!(close(&nums(&env, "S"), &want));
    assert!(elements(&env.vars["S"].expr).iter().all(|e| matches!(e, Expr::C(v) if v.v.is_exact())));
    let scaled: Vec<f64> = want.iter().map(|x| x / (n as f64).sqrt()).collect();
    assert!(close(&nums(&env, "F"), &scaled));
}

#[test]
fn a_function_in_a_sum_of_an_element_definition_is_fast() {
    // find_pairs: T[l, w] are the periodic correlations of every pair of 6 columns of ±1 chips (31 lags + 1), and
    // P[p, q] := (p ≠ q)(Σ g(T[l, 6 p + q])^2 = 0) with a polynomial g. The sum (32 terms, short enough to be
    // expanded symbolically elsewhere) is calculated term by term for each element, not expanded first with p and
    // q unknown
    let (n, k) = (31usize, 6usize);
    let cols: Vec<Vec<f64>> = (0..k).map(|j| chips(n, 10 + j as u64).1).collect();
    let mut env = Env::default();
    let m = (0..n).map(|i| (0..k).map(|j| format!("{}", cols[j][i])).collect::<Vec<_>>().join(", ")).collect::<Vec<_>>().join("; ");
    ok(&mut env, &format!("C := mat({m})"));
    ok(&mut env, &format!("N := {n}"));
    ok(&mut env, "l := 0..N");
    ok(&mut env, "w := 0..35");
    ok(&mut env, "T[l, w] := sum_(n=0)^(N - 1) C[mod(n - l, N), floor(w/6)] C[n, mod(w, 6)]");
    ok(&mut env, "t := 8");
    ok(&mut env, "g(v) := (v + 1)(v + t + 1)(v - t + 1)");
    ok(&mut env, "p := 0..5");
    ok(&mut env, "q := 0..5");
    let start = Instant::now();
    ok(&mut env, "P[p, q] := (p != q) (sum_(l=0)^N g(T[l, 6 p + q])^2 = 0)");
    ok(&mut env, "S[p, q] := sum_(l=0)^N g(T[l, 6 p + q])^2");
    let took = start.elapsed();
    // about 10 ms in a debug build; expanding the sums first took about 1 s
    assert!(took < Duration::from_millis(300), "{took:?}");
    let g = |v: f64| (v + 1.0) * (v + 9.0) * (v - 7.0);
    let sums: Vec<f64> = (0..k).flat_map(|p| (0..k).map(move |q| (p, q))).map(|(p, q)| {
        let r = correlation(&cols[p], &cols[q]);
        r.iter().map(|x| g(*x).powi(2)).sum()
    }).collect();
    assert!(close(&nums(&env, "S"), &sums));
    let pairs: Vec<f64> = sums.iter().enumerate().map(|(i, s)| if i / k != i % k && *s == 0.0 { 1.0 } else { 0.0 }).collect();
    assert!(close(&nums(&env, "P"), &pairs));
    // whole numbers stay exact
    assert!(elements(&env.vars["S"].expr).iter().all(|e| matches!(e, Expr::C(v) if v.v.is_exact())));
    // a sum whose terms fold exactly when expanded is expanded, as before: cos(k π/2) is 1, 0, −1, 0
    ok(&mut env, "v := vec(3, -1, 4, 1, -5, 9, 2, -6)");
    ok(&mut env, "M := 3");
    ok(&mut env, "i := 0..3");
    ok(&mut env, "x[i] := sum_(k=0)^M cos(k π/2) v[i + k]");
    assert!(elements(&env.vars["x"].expr).iter().all(|e| matches!(e, Expr::C(v) if v.v.is_exact())));
    assert_eq!(nums(&env, "x"), [-1.0, -2.0, 9.0, -8.0]);
}

#[test]
fn vectorize_calculates_element_by_element() {
    let mut env = Env::default();
    ok(&mut env, "R := vec(1, 2, 3)");
    ok(&mut env, "S := vectorize(R^2)");
    assert!(close(&nums(&env, "S"), &[1.0, 4.0, 9.0]));
    ok(&mut env, "m := mean(vectorize(R^2))");
    assert!((num(&env, "m") - 14.0 / 3.0).abs() < 1e-12);
    // a product of vectors is elementwise under the arrow, the dot product without it
    ok(&mut env, "p := vectorize(R R)");
    assert!(close(&nums(&env, "p"), &[1.0, 4.0, 9.0]));
    ok(&mut env, "d := R R");
    assert_eq!(num(&env, "d"), 14.0);
    // functions of numbers, scalars for every element, matrices
    ok(&mut env, "t := vectorize(2 sqrt(R) + 1)");
    assert!(close(&nums(&env, "t"), &[3.0, 1.0 + 2.0 * 2f64.sqrt(), 1.0 + 2.0 * 3f64.sqrt()]));
    ok(&mut env, "M := vectorize(mat(1, 2; 3, 4)^2)");
    assert!(close(&nums(&env, "M"), &[1.0, 4.0, 9.0, 16.0]));
    // what takes whole arrays keeps them: the array an index selects from, rows
    ok(&mut env, "u := vectorize(R[2 - range(0, 3)] + rows(R))");
    assert!(close(&nums(&env, "u"), &[6.0, 5.0, 4.0]));
    // with units
    ok(&mut env, "L := vec([1 m], [2 m])");
    ok(&mut env, "A := vectorize(L^2)");
    assert!(close(&nums(&env, "A"), &[1.0, 4.0]));
    // a scalar is itself
    ok(&mut env, "x := vectorize(3^2)");
    assert_eq!(num(&env, "x"), 9.0);
    assert!(err(&mut env, "y := vectorize(R + vec(1, 2))").contains("same size"));
    // operations on numbers too; min and max of several values, but min(v) takes the vector
    ok(&mut env, "g := vectorize(gamma(R) + max(R, 2))");
    assert!(close(&nums(&env, "g"), &[3.0, 3.0, 5.0]));
    ok(&mut env, "h := vectorize(max(R))");
    assert_eq!(num(&env, "h"), 3.0);
}

#[test]
fn vectorize_lets_a_function_return_a_computed_vector() {
    let mut env = Env::default();
    ok(&mut env, "KKF(x, y, l) := sum_(k=0)^(rows(y) - 1) x[mod(k - l, rows(x))] y[k]");
    // the range's end depends on a parameter: it waits for the call
    ok(&mut env, "K(a, b) := vectorize(KKF(a, b, range(0, rows(a) + 1)))");
    ok(&mut env, "c := K(vec(1, -1, 1), vec(1, 1, -1))");
    assert!(close(&nums(&env, "c"), &[-1.0, 3.0, -1.0, -1.0]));
    let ((va, a), (vb, b)) = (chips(496, 3), chips(496, 4));
    ok(&mut env, &format!("a := {va}"));
    ok(&mut env, &format!("b := {vb}"));
    let start = Instant::now();
    ok(&mut env, "C := K(a, b)");
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    assert!(close(&nums(&env, "C"), &correlation(&a, &b)));
    // range in a function on its own
    ok(&mut env, "f(n) := range(0, n)");
    ok(&mut env, "v := f(3)");
    assert!(close(&nums(&env, "v"), &[0.0, 1.0, 2.0]));
}

#[test]
fn mod_is_the_remainder_with_the_sign_of_the_divisor() {
    let mut env = Env::default();
    for (src, want) in [
        ("mod(7, 3)", rat(1, 1)), ("mod(-3, 5)", rat(2, 1)), ("mod(5, -3)", rat(-1, 1)), ("mod(-7, -3)", rat(-1, 1)),
        ("mod(7, 0)", rat(7, 1)), ("mod(7/2, 1)", rat(1, 2)), ("mod(-1/3, 1)", rat(2, 3)), ("mod(0, 4)", rat(0, 1)),
    ] {
        ok(&mut env, &format!("x := {src}"));
        assert_eq!(value(&bound(&env, "x")).unwrap().v, want, "{src}");
    }
    ok(&mut env, "x := mod(-0.5, 2)");
    assert_eq!(num(&env, "x"), 1.5);
    // beyond 64 bits and at their edge: exact
    for (src, want) in [("mod(2^63, 3)", 2), ("mod(10^20, 3)", 1), ("mod(-2^63, -1)", 0)] {
        ok(&mut env, &format!("x := {src}"));
        assert_eq!(value(&bound(&env, "x")).unwrap().v, rat(want, 1), "{src}");
    }
    ok(&mut env, "i := 0..1");
    ok(&mut env, "y[i] := mod(-2^63 + i, -1) + ceil((-2^63 + i) / 2)");
    assert_eq!(nums(&env, "y"), [-(2f64.powi(62)); 2]);
    assert!(err(&mut env, "x := mod([0 s], [3 m]) =>").contains("same unit"));
    // beyond 128 bits: as floats
    ok(&mut env, "x := mod(10^25, 10^(-15))");
    assert!(num(&env, "x") >= 0.0 && num(&env, "x") < 1e-15);
    ok(&mut env, "x := mod([7 m], [3 m])");
    assert_eq!(num(&env, "x"), 1.0);
    assert!(err(&mut env, "x := mod([7 m], 3) =>").contains("same unit"));
    // symbolic until it has values
    ok(&mut env, "g(a) := mod(a, 4)");
    ok(&mut env, "x := g(-1)");
    assert_eq!(num(&env, "x"), 3.0);
}

#[test]
fn round_halves_away_from_zero() {
    let mut env = Env::default();
    for (src, want) in [("2.5", 3.0), ("-2.5", -3.0), ("2.4", 2.0), ("-2.6", -3.0), ("5/2", 3.0), ("-5/2", -3.0), ("0.49999", 0.0), ("7", 7.0)] {
        ok(&mut env, &format!("x := round({src})"));
        assert_eq!(num(&env, "x"), want, "round({src})");
    }
    ok(&mut env, "x := round(sqrt(2) + 0.5)");
    assert_eq!(num(&env, "x"), 2.0);
    // Typst writes round(x) as ⌊x⌉
    let out = support::line_raw(&mut env, "x := ⌊-3/2⌉");
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(num(&env, "x"), -2.0);
    assert!(err(&mut env, "x := round([2 m]) =>").contains("unitless"));
}

#[test]
fn plain_numbers_travel_compactly() {
    // the state goes back and forth as bytes for every line: plain numbers leave out empty units and spellings
    let mut env = Env::default();
    ok(&mut env, "v := vec(1, 2, 3)");
    ok(&mut env, "w := [7.20 kΩ]");
    let mut bytes = vec![];
    ciborium::into_writer(&env, &mut bytes).unwrap();
    let back: Env = ciborium::from_reader(bytes.as_slice()).unwrap();
    assert_eq!(back, env);
    let plain = solveng_core::expr::Val::int(1);
    let mut one = vec![];
    ciborium::into_writer(&plain, &mut one).unwrap();
    assert!(one.len() < 20, "{} bytes", one.len());
}

#[test]
fn sums_over_vectors_with_bounds_below_256() {
    let mut env = Env::default();
    // in an element definition (written out term by term, a known limit of speed, not of the result)
    let (va, a) = chips(257, 5);
    ok(&mut env, &format!("a := {va}"));
    ok(&mut env, "l := 0..256");
    ok(&mut env, "R[l] := sum_(m=0)^255 a[mod(m - l, 256)] a[m]");
    let want: Vec<f64> = (0..=256).map(|l: i64| (0..256).map(|m: i64| a[(m - l).rem_euclid(256) as usize] * a[m as usize]).sum()).collect();
    assert!(close(&nums(&env, "R"), &want));
    // sums of vectors' elements elsewhere, and of vectors
    ok(&mut env, "v := vec(1, 2, 3)");
    assert_eq!(support::result(&mut env, "sum_(k=0)^2 v[k] ->"), "\"6\"");
    ok(&mut env, "x := range(0, 64)");
    ok(&mut env, "X := sum_(k=0)^63 x[k] gamma(1 + k/64)");
    assert!(num(&env, "X").is_finite() && num(&env, "X") > 0.0);
    ok(&mut env, "M := identity(30)");
    ok(&mut env, "S := sum_(k=0)^5 k M");
    assert_eq!(nums(&env, "S")[0], 15.0);
}

#[test]
fn elements_are_calculated_as_the_expression_would_be() {
    let mut env = Env::default();
    // a name whose definition uses the sum's index reads it there, as a sum on its own does
    ok(&mut env, "y := m + 1");
    ok(&mut env, "m := 100");
    ok(&mut env, "k := 0..2");
    ok(&mut env, "x[k] := sum_(m=0)^k y");
    assert!(close(&nums(&env, "x"), &[1.0, 3.0, 6.0]));
    // a function's matrix product keeps its order
    ok(&mut env, "M_1 := mat(1, 2; 3, 4)");
    ok(&mut env, "M_2 := mat(0, 1; 1, 0)");
    ok(&mut env, "g(B, A) := B A");
    ok(&mut env, "i := 0..1");
    ok(&mut env, "z[i] := at(g(M_1, M_2), i, 0)");
    assert!(close(&nums(&env, "z"), &[2.0, 4.0]));
    // a missing first element is a problem, not a crash; so is a row outside a column picked by an index
    ok(&mut env, "r := 1..2");
    assert!(err(&mut env, "A[r, k] := A[r - 1, k] + 1").contains("outside"));
    assert!(err(&mut env, "w[i] := rows(M_1[:, 99 + i])").contains("outside"));
    ok(&mut env, "e := range(0, 0)");
    ok(&mut env, "E[e, 0] := 1");
    support::run(&mut env, "E =>");
    support::run(&mut env, "F := 2 E =>");
    // a function's checks see the values of the names given to it
    ok(&mut env, "u := [1 m]");
    ok(&mut env, "f(t: s) := t");
    assert!(err(&mut env, "q[i] := f(u)").contains("in s"));
    ok(&mut env, "o := 0");
    ok(&mut env, "h(t) := t/t");
    assert!(err(&mut env, "q[i] := h(o)").contains("division by zero"));
}

#[test]
fn direct_elements_agree_with_the_symbolic_calculation() {
    // each body as elements x[i] (calculated directly) and as a function F(i) (calculated symbolically)
    let mut env = Env::default();
    ok(&mut env, "i := 0..7");
    ok(&mut env, "v := vec(3, -1, 4, 1, -5, 9, 2, -6)");
    ok(&mut env, "A := mat(1, 2, 3; 4, 5, 6)");
    ok(&mut env, "L := vec([1 m], [2 m], [3 m], [5 m], [8 m], [13 m], [21 m], [34 m])");
    for body in [
        "i^2 - 3 i + 1/7", "(i - 3)^3 / (i + 1)", "2^(-i)", "sqrt(i) + i^(1/3)", "(i - 4)^(1/3)",
        "floor(i/3) + ceil(i/3) - round(i/2 - 3/4)", "mod(3 i - 5, 4) + mod(i, -3) + mod(i/2, 1)",
        "abs(i - 3) sgn(i - 2) + rect(i/8 - 1/2) + tri(i/4 - 1)", "sin(i) cos(i/2) + exp(-i) + ln(i + 1)",
        "(i > 2) + (i <= 5) 2 + (i = 3) 4 + (i != 4)", "cases(i, i < 3, -i, i < 6, 100)",
        "v[i] v[mod(i + 1, 8)] - v[7 - i]", "sum_(k=0)^i v[k]", "sum_(k=0)^7 v[k] v[mod(k - i, 8)] / 8",
        "sum_(k=0)^i sum_(j=0)^k (j - i)", "A[mod(i, 2), mod(i, 3)] + rows(A) + cols(A)", "A[1, :][0, mod(i, 3)] + A[:, mod(i, 3)][1]",
        "L[i] / [1 m] + i", "number(L[i]^2 / L[0], [1 m])", "sum_(k=0)^i L[k] / [1 m]",
        "max(i - 3, 0) + min(2, i/3, 5 - i)", "max(v[i], v[7 - i]) - min(v[i], 1/2)", "max(L[i], [5 m]) / [1 m]",
        "sum_(k=max(0, i - 3))^(min(7, i + 2)) v[k]",
        // sums of products of elements at indices affine in the sum's index, as loops
        "sum_(k=0)^3 A[mod(k + i, 2), mod(k, 3)] v[mod(7 - k, 8)]", "sum_(k=0)^1 A[:, mod(i, 3)][k] (i + 1)",
        "sum_(k=0)^2 A[:, k][mod(i, 2)]", "sum_(k=0)^3 v[mod(3 - 2 k + i, 8)] L[k] / [1 m]", "sum_(k=0)^(i - 1) v[i - 1 - k] / 3",
        "sum_(k=0)^7 v[mod(k - i, 8)] v[k] / 7 + sum_(k=0)^3 2 v[2 k] / 5",
        // with indicators, as loops over where they hold
        "sum_(k=0)^7 (0 <= k - i + 3 < 5) v[mod(k - i, 8)] v[k]", "sum_(k=0)^7 (2 k >= i) (k != 3) v[k] / sqrt(2)",
        "sum_(k=0)^7 (i - k <= 2) L[k] / [1 m] (k < 6)",
    ] {
        ok(&mut env, &format!("x[i] := {body}"));
        ok(&mut env, &format!("F(i) := {body}"));
        let direct = nums(&env, "x");
        for (k, d) in direct.iter().enumerate() {
            ok(&mut env, &format!("y := F({k})"));
            let symbolic = num(&env, "y");
            assert!((d - symbolic).abs() <= 1e-9 * (1.0 + symbolic.abs()), "{body} at {k}: {d} directly, {symbolic} symbolically");
        }
        support::run(&mut env, "x := 0");
    }
}
