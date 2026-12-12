use insta::assert_debug_snapshot;
use sporec_parser::parse;

fn parse_ok(src: &str) -> sporec_parser::ast::Module {
    parse(src).unwrap_or_else(|errs| {
        panic!(
            "parse failed:\n{}",
            errs.iter()
                .map(|err| err.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

#[test]
fn core_surface_ast_snapshot() {
    let module = parse_ok(
        r#"
        import std.io.File as File

        pub type Bytes = List[U8]

        pub struct Point[T] { x: T, y: T }

        enum Option[T] { Some(T), None }

        trait Display[T] {
            type Output
            fn show(self: T) -> Str;
        }

        effect Console {
            fn println(msg: Str) -> Unit;
        }

        surface IO = [Console, FileRead]

        handler MockConsole for Console {
            fn Console.println(msg: Str) -> Unit { return }
        }

        fn render[T: Display](point: Point[T]) -> Str uses [Console]
        budget {
            calls: 2
        }
        properties {
            origin(): render(Point { x: 0, y: 0 }) == "(0, 0)"
            non_negative_identity(x: I32 when self >= 0): x >= 0
        }
        {
            let message = f"point {point.x}";
            handle {
                perform Console.println(message);
                message
            } with {
                on Console.println(msg) => { msg; }
            }
        }
        "#,
    );

    assert_debug_snapshot!(module);
}
