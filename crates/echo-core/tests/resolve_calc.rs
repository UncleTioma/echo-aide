use echo_core::resolve::*;
#[test]
fn evaluate_calc_math_engine_cases() {
    let cases: &[(&str, f64, &str)] = &[
        ("2 + 2", 4.0, "4"),
        ("100 / 4", 25.0, "25"),
        ("5 * (3 + 2)", 25.0, "25"),
        ("2 ^ 8", 256.0, "256"),
        ("sqrt(16)", 4.0, "4"),
        ("sin(0.5)", 0.5_f64.sin(), "0,479426"),
        ("log(100)", 2.0, "2"),
        ("min(5, 10)", 5.0, "5"),
        ("= 42 * 2", 84.0, "84"),
        ("= sqrt(9) + 5", 8.0, "8"),
        ("2 + 3 * 4", 14.0, "14"),
        ("(10 - 4) / 2", 3.0, "3"),
        ("2 ^ 4", 16.0, "16"),
        ("20% of 200", 40.0, "40"),
        ("50% * 80", 40.0, "40"),
        ("sqrt(25)", 5.0, "5"),
        ("abs(-42)", 42.0, "42"),
        ("max(10, 20)", 20.0, "20"),
        ("скільки буде 2+2", 4.0, "4"),
        ("2 плюс 2", 4.0, "4"),
        ("15% від 200", 30.0, "30"),
        ("=sqrt(16)", 4.0, "4"),
        ("10 мінус 3", 7.0, "7"),
        ("6 помножити на 7", 42.0, "42"),
        ("20 поділити на 4", 5.0, "5"),
        ("2 у степені 5", 32.0, "32"),
        ("2 × 3 ÷ 2", 3.0, "3"),
    ];
    for &(input, want, formatted) in cases {
        let (_, actual, value) = evaluate_calc(input).unwrap_or_else(|| panic!("{input}"));
        assert!((value - want).abs() < 1e-9, "{input}: {value} != {want}");
        assert_eq!(actual, formatted, "{input}");
    }
    assert_eq!(evaluate_calc("Скільки буде 24 плюс 8?"), Some(("24 + 8".into(), "32".into(), 32.0)));
    for input in [
        "",
        "/settings",
        "відкрий калькулятор",
        "яка сьогодні погода",
        "курс долара usd",
        "10 / 0",
        "2 + * 3",
        "скільки буде коштувати ремонт",
        "порахуй калорії в борщі",
        "42",
        "-5",
        "pi",
    ] {
        assert!(evaluate_calc(input).is_none(), "{input}");
    }
}
#[test]
fn format_math_result_go_cases() {
    assert_eq!(format_math_result(1234.0), "1\u{a0}234");
    assert_eq!(format_math_result(1e15), "1.0000e+15");
    assert_eq!(format_math_result(f64::NAN), "NaN");
}
#[test]
fn resolve_calc_no_candidate_for_non_expression() {
    assert!(resolve("скільки буде коштувати ремонт", None, &Options::default())
        .items
        .iter()
        .all(|c| c.kind != Kind::Calc));
}
