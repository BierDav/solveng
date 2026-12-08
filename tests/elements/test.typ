// Element definitions as Mathcad calculates them, vectorize (the arrow), mod and round, literal, problems with
// cases and how an element of a subscripted name is shown.
#import "/lib.typ": *
#import "/src/engine.typ": _restyle
#import "/src/config.typ": _cf
#import "/tests/util.typ": expect, passes, reported
#import operations: at, rows, mean, range, round, floor, prod
#import units: m
#set page(width: 18cm, height: auto)
#show: math.with(errors: "panic")

// a recurrence reads the elements defined so far
$a[0] := 1$ $a[1] := 0$ $n := 2..9$
$a[n] := a[n-1] + a[n-2]$
#passes()
$"a9" := a[9] =>$ #expect("a9", 21)
// the index stands for its value: a matrix power, a product with the index as its bound
$C := mat(1, 1; 0, 1)$ $s := vec(1, 2)$
$r[n] := at(C^n s, 0)$ $"r4" := r[4] =>$ #expect("r4", 9)
$p[n] := at(prod(C, k, 1, n) s, 0)$ $"p5" := p[5] =>$ #expect("p5", 11)
// with units
$x[0] := 2 #m$ $j := 1..9$ $x[j] := x[j-1] + 3 #m$ $"x9" := x[9] =>$ #expect("x9", 29)

// the periodic cross-correlation: one lag per element, the vectors read in place
$N := 31$ $l := 0..N$
$c := vec(1, -1, 1, 1, -1, -1, -1, 1, -1, 1, 1, 1, -1, -1, 1, 1, -1, 1, -1, -1, 1, -1, 1, 1, 1, 1, -1, -1, -1, 1, -1) / sqrt(N)$
$R[l] := sum_(m=0)^(N-1) c[mod(m - l, N)] c[m]$
#passes()
$"R0" := R[0] =>$ #expect("R0", 1)
$"R31" := R[31] =>$ #expect("R31", 1)

// vectorize: element by element
$v := vec(1, 2, 3)$
$"ms" := mean(arrow(v^2)) =>$ #expect("ms", 14 / 3)
$"dot" := v v =>$ #expect("dot", 14)
$w := arrow(v v)$ $"w2" := w[2] =>$ #expect("w2", 9)
$"KKF"(x, y, l) := sum_(k=0)^(rows(y) - 1) x[mod(k - l, rows(x))] y[k]$
$K(x, y) := arrow("KKF"(x, y, range(0, rows(x) + 1)))$
$q := K(vec(1, -1, 1), vec(1, 1, -1))$
$"q1" := q[1] =>$ #expect("q1", 3)
$"qn" := rows(q) =>$ #expect("qn", 4)

// mod and round as MATLAB has them
$"m1" := mod(-3, 5) =>$ #expect("m1", 2)
$"m2" := mod(5, -3) =>$ #expect("m2", -1)
$"r1" := round(-2.5) =>$ #expect("r1", -3)
$"r2" := round(2.5) =>$ #expect("r2", 3)
// Typst's own round(x), written ⌊x⌉
$"r3" := std.math.round(-1.5) =>$ #expect("r3", -2)

// Typst values as math
#let bits = (1, 0, 0, 1, 1)
$b := #literal(bits)$
$"ones" := sum_(k=0)^4 b[k] =>$ #expect("ones", 3)
$B := #literal(((1, 0), (0, 1), (1, 1)))$
$"b12" := B[1, 2] =>$ #expect("b12", 1) $"b01" := B[0, 1] =>$ #expect("b01", 0)
#let (P, Q) = (31, 16)
$"root" := sqrt(#literal(P * Q)) =>$ #expect("root", calc.sqrt(496))
$"tiny" := #literal(1.5e-7) =>$ #expect("tiny", 1.5e-7)
// raised as a whole
$"sq" := #literal(-3)^2 =>$ #expect("sq", 9)
$"tiny2" := #literal(1.5e-7)^2 =>$ #expect("tiny2", 2.25e-14)

// an element of a subscripted name is shown after the name
#context {
  for e in ($y_g[:, 6]$, $R_"per"[l]$, $y_g[k_g, j_g]$) {
    let r = _restyle(e.body, _cf.get())
    let parts = if r.has("children") { r.children } else { (r,) }
    assert(parts.any(p => p.func() == std.math.lr), message: repr(r))
    assert(parts.filter(p => p.func() == std.math.attach).all(x => not repr(x.at("b", default: none)).contains("[")), message: repr(r))
  }
}

// cases without its & is a problem at the definition, not a silent prose equation
#math(errors: "document")[
  $Y[l] := cases(1 "if" l = 1, -1 "otherwise") / sqrt(N)$
  $Z := cases(1 & "if" N = 31, -1 "otherwise")$
  $W := cases(1 "if" N = 31, 0)$
  $V := cases(1 & "if" N > 0, 0 "if" N <= 0)$
  $U := cases(1 & N > 0, infinity "otherwise")$
]
#reported("& separates each value from its condition")
// a name of several letters ends the last value, after an operator: no label
$"foo" := 5$ $"cs" := cases(1 & N = 0, 1 + "foo") =>$ #expect("cs", 6)
$t""2 := 4$ $"cg" := cases(1 & N = 0, t""2) =>$ #expect("cg", 4)
#context assert.eq(query(<solveng>).map(it => it.value).filter(x => x.kind == "error").len(), 5)
