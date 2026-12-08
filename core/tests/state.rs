//! The worksheet's state as it travels to Typst and back (CBOR): every definition comes back exactly, and arrays
//! of numbers travel packed.
mod support;

use solveng_core::env::Env;

fn round_trip(env: &Env) -> (Env, usize) {
    let mut bytes = vec![];
    ciborium::into_writer(env, &mut bytes).unwrap();
    (ciborium::from_reader(&bytes[..]).unwrap(), bytes.len())
}

#[test]
fn definitions_come_back_exactly() {
    let mut env = Env::default();
    for line in [
        // whole numbers, beyond 64 bits, fractions, floats, negative zero
        "a := vec(1, -2, 3, 0)",
        "b := vec(170141183460469231731687303715884105727, -9223372036854775809, 1)",
        "c := vec(1/3, -7/2, 5)",
        "f := vec(sqrt(2), -0.5, 1/3)",
        "z := vec(-0.0, 0)",
        // a matrix, of numbers with a unit, with a unit as written and its spelling (kept as an expression)
        "M := mat(1, 2/3; sqrt(3), 4)",
        "L := vec([1 m], [2.5 m], [1/3 m])",
        "W := vec(7.20 kΩ, 3 kΩ)",
        // mixed units, symbols, complex numbers, an empty vector's neighbours: not packed, as they were
        "X := vec([1 m], [2 s])",
        "Y := vec(x, 2)",
        "Q := vec(sqrt(-4), 1)",
        "i := 0..4",
        "e[i] := i^2 / 7",
        "n := 3",
        "g(t) := t^2 + n",
    ] {
        support::run(&mut env, line);
    }
    let (back, _) = round_trip(&env);
    // Val's equality leaves out how a number is written: compare everything, as Debug shows it
    assert_eq!(format!("{back:?}"), format!("{env:?}"));
    assert_eq!(back, env);
}

#[test]
fn arrays_of_numbers_travel_packed() {
    // a 496×33 matrix of floats, as samples are: packed, a number takes 9 bytes and some for the shape
    let mut env = Env::default();
    support::run(&mut env, "k := 0..495");
    support::run(&mut env, "d := 0..32");
    support::run(&mut env, "G[k, d] := sin(k + d) / sqrt(496)");
    let (back, size) = round_trip(&env);
    assert_eq!(format!("{back:?}"), format!("{env:?}"));
    // k and d (exact whole numbers) and G
    assert!(size < (496 + 33 + 496 * 33) * 9 + 1000, "{size} bytes");
}
