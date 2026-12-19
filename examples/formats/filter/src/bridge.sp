import native;
import os;
import text;

static Bytes = List[os.Byte];
type Exports {
    pub field convert: (Str, Bytes, List[Str]) ~> Bytes;
}

fn connect(app: (Str, Bytes, List[Str]) -> text.Result[text.Text]) -> Exports {
    Exports { convert: (mode, input, files) => match app(mode, input, files) {
        text.Result.Err { error: let e } => {
            native.reject(e.span.start, e.span.end, e.reason);
            []
        },
        text.Result.Ok { value: let output } => match os.encode_scalars(output) {
            Either.Right { value: let bytes } => bytes,
            Either.Left { value: let i } => {
                native.reject(i, i + 1, "invalid output scalar");
                []
            },
        },
    } }
}
