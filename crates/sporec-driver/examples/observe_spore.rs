//! Run the same linked Spore evaluator on each checked binding.
#[cfg(test)]
mod native;
mod observation;

use spore_bootstrap::evaluate;

fn main() -> std::io::Result<()> {
    observation::run(|image, name| evaluate(image, name, 4096))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sporec_driver::Host;

    #[test]
    fn three_backends_agree_on_captures_operand_order_and_wide_integers() {
        let module = sporec_parser::parse(
            r#"
            fn offset(x: Int) -> (Int -> Int) { y => x - y }
            fn apply(x: Int, f: Int -> Int) -> Int { f(x) }
            fn captured() -> Int { let f = offset(50); let x = 8; apply(x, f) }
            static selected = if false { 0 > 2 } else { captured() == 42 };
            static wide = -1000000000000000000000000 * 3;
        "#,
        )
        .unwrap();
        let image = sporec_typeck::check(&[module]).unwrap().image;
        for (name, expected) in [
            ("captured", "42"),
            ("selected", "true"),
            ("wide", "-3000000000000000000000000"),
        ] {
            let native = sporec_codegen::aot::standalone(&image, name, Host::Pure).unwrap();
            assert_eq!(native::execute(native).unwrap(), expected, "native: {name}");
            assert_eq!(
                sporec_interp::run(&image, name).unwrap(),
                expected,
                "interp-rust: {name}"
            );
            assert_eq!(
                evaluate(&image, name, 4096).unwrap().as_deref(),
                Some(expected),
                "interp-spore: {name}"
            );
        }
    }

    #[test]
    fn unsupported_and_exhausted_bindings_never_fall_back() {
        let request = json!({
            "stage":"dynamic", "bindings":["limit", "text", "effect"],
            "source":r#"static limit = 1 + 2; static text = "ok"; fn effect() ~> Int { Ref.get(Ref.new(7)) }"#,
        });
        let reply = observation::observe(&request, |image, name| evaluate(image, name, 1));
        assert_eq!(reply["values"], json!({}));
        assert_eq!(reply["unsupported"], json!(["text", "effect"]));
        assert_eq!(
            reply["errors"],
            json!({"limit":"bootstrap step limit exhausted"})
        );
    }

    #[test]
    fn calls_charge_for_fetch_and_return_but_not_the_final_value() {
        let module =
            sporec_parser::parse("fn id(n: Int) -> Int { n } static result = id(42);").unwrap();
        let image = sporec_typeck::check(&[module]).unwrap().image;
        // Global, Call, Global, Lambda, return callee, Num, return argument, Local.
        assert_eq!(
            evaluate(&image, "result", 7).unwrap_err(),
            "bootstrap step limit exhausted"
        );
        assert_eq!(
            evaluate(&image, "result", 8).unwrap().as_deref(),
            Some("42")
        );
    }

    #[test]
    fn successive_images_have_fresh_bindings_and_budgets() {
        for x in [17, 42, -8] {
            let request = json!({
                "stage":"dynamic", "bindings":["n", "high", "n2", "f"],
                "source":format!("static n = {x}; static f: Int -> Int = a => n - a; static high = f(0) >= 40; static n2 = f(n);")
            });
            let reply = observation::observe(&request, |image, name| evaluate(image, name, 4096));
            assert_eq!(reply["errors"], json!({}));
            assert_eq!(
                reply["values"],
                json!({
                    "n":x.to_string(), "high":(x >= 40).to_string(), "n2":"0", "f":"<function>"
                })
            );
        }
    }
}
