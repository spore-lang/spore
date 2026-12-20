@doc.module("""
Experimental. Unix byte paths and read-only directory access.
Write `import os;` to use the path, result and directory interfaces.
""")

## An integer from 0 through 255 inclusive. Lists of bytes cross the host boundary without text conversion.
pub static Byte = Int when byte_range(self);

fn byte_range(value: Int) -> Bool {
    if value >= 0, value < 256 { true } else { false }
}

@doc("""
Stores Unix path bytes verbatim.
Constructing a path only records its bytes.
The target need not exist.
""")
pub type Path {
    ## The raw path bytes. The sequence may be empty or contain NUL or invalid UTF-8.
    pub field bytes: List[Byte];

    ## Encodes text as a UTF-8 path, preserving empty strings and NUL.
    pub fn from_text(text: Str) -> Path {
        Path { bytes: encode_utf8(text) }
    }

    ## Returns `true` if the first byte is a slash (47). An empty path returns `false`.
    @doc.example("os-path-bytes#empty_absolute")
    @doc.example("os-path-bytes#slash_absolute")
    @doc.example("os-path-bytes#byte_relative")
    pub method is_absolute() -> Bool {
        match self.bytes {
            List[Byte].Item { value: 47, rest: _ } => true,
            _ => false
        }
    }

    @doc("""
    Appends a relative path to an absolute base. An empty relative path leaves the base unchanged.

    Adds a slash only when the boundary needs one.
    For example, joining `/a/` and `../b` gives `/a/../b`.
    This operation leaves `..` intact and does not check whether the target exists.
    Use `os.Directory.open` to validate a directory.
    """)
    @doc.example("os-path-bytes#empty_relative")
    @doc.example("os-path-bytes#missing_slash")
    @doc.example("os-path-bytes#raw")
    pub fn join(base: Path, relative: Path) -> Path {
        match relative.bytes {
            List[Byte].Empty {} => base,
            _ => Path {
                bytes: List.inductor[Byte](xs => List[Byte], relative.bytes, join_byte, base.bytes)
            }
        }
    }
}

# Insert a slash only if the base path lacks a trailing one.
fn join_byte(byte: Byte, tail: List[Byte], joined: List[Byte]) -> List[Byte] {
    let rest: List[Byte] = match (tail, byte) {
        (List[Byte].Empty {}, 47) => joined,
        (List[Byte].Empty {}, _) => List[Byte].Item { value: 47, rest: joined },
        _ => joined
    };
    List[Byte].Item { value: byte, rest: rest }
}

# Check the refinement when introducing a byte. For the prefixes and
# payload widths below every constructed value is in 0..255.
fn pack(base: Int, payload: Int) -> Byte {
    let b = base + payload;
    if byte_range(b) { b } else { 0 }
}

fn continuation(n: Int, rest: List[Byte]) -> List[Byte] {
    List[Byte].Item { value: pack(128, n % 64), rest: rest }
}

fn encode_scalar(n: Int, tail: List[Byte]) -> List[Byte] {
    if n < 128 {
        List[Byte].Item { value: pack(0, n % 128), rest: tail }
    } else {
        let high = n / 64;
        let last = continuation(n, tail);
        if n < 2048 {
            List[Byte].Item { value: pack(192, high % 32), rest: last }
        } else {
            let top = high / 64;
            let pair = continuation(high, last);
            if n < 65536 {
                List[Byte].Item { value: pack(224, top % 16), rest: pair }
            } else {
                List[Byte].Item { value: pack(240, (top / 64) % 8), rest: continuation(top, pair) }
            }
        }
    }
}

fn encode_utf8(text: Str) -> List[Byte] {
    List.fold_right[Int, List[Byte]](encode_scalar, [], Str.scalars(text))
}

fn is_scalar(n: Int) -> Bool {
    if n >= 0, n <= 1114111 {
        if n >= 55296, n < 57344 { false } else { true }
    } else { false }
}

@doc("""
Encodes Unicode scalars in order as UTF-8 bytes in `Right`.
`Left` carries the zero-based index of the first integer outside 0..0x10FFFF or in the surrogate range 0xD800..0xDFFF.
No byte order mark or replacement character is inserted.
""")
pub fn encode_scalars(scalars: List[Int]) -> Either[Int, List[Byte]] {
    List.fold_right[Int, Either[Int, List[Byte]]]((n, tail) => {
        if is_scalar(n) {
            match tail {
                Either.Left { value: let at } => Either[Int, List[Byte]].Left { value: at + 1 },
                Either.Right { value: let bytes } => Either[Int, List[Byte]].Right { value: encode_scalar(n, bytes) }
            }
        } else { Either[Int, List[Byte]].Left { value: 0 } }
    }, Either[Int, List[Byte]].Right { value: [] }, scalars)
}

## Records why a file system operation failed.
pub type Error {
    ## A description of the failure for the caller to report.
    pub field reason: Str;
}

@doc("""
The result of a read-only file system operation.
Success carries a value and failure carries an `Error`.
""")
pub type Result[Value: Type] {
    cases {
        ## Records a successful operation and its return value.
        case Ok {
            ## The value returned on success.
            pub field value: Value;
        }
        ## Records a failed operation and its error.
        case Err {
            ## The error that caused the operation to fail.
            pub field error: Error;
        }
    }

    @doc("""
    On success, calls `transform` once and wraps its result in `Ok`.
    On failure, forwards the original error and skips the callback.
    Use `os.Result.and_then` when the callback returns a `Result` to avoid nesting.
    """)
    @doc.example("os-result-branches#mapped")
    @doc.example("os-result-branches#mapped_error")
    pub method map[Next: Type, p: Purity](transform: Value -[p]-> Next) -[p]-> Result[Next] {
        match self {
            Result[Value].Ok { value: let value } => Result[Next].Ok { value: transform(value) },
            Result[Value].Err { error: let error } => Result[Next].Err { error: error }
        }
    }

    @doc("""
    On success, calls `next` once and returns its `Result` directly.
    On failure, forwards the original error and skips the callback.
    """)
    @doc.example("os-result-branches#chained")
    @doc.example("os-result-branches#chained_error")
    pub method and_then[Next: Type, p: Purity](next: Value -[p]-> Result[Next]) -[p]-> Result[Next] {
        match self {
            Result[Value].Ok { value: let value } => next(value),
            Result[Value].Err { error: let error } => Result[Next].Err { error: error }
        }
    }
}

@doc("""
Reads the process's current working directory through the `fs` capability.
Returns an absolute byte path on success or `Err` on failure.
""")
pub fn current_dir(fs: FileRead) ~> Result[Path] { fs.current_dir() }

## Records a single observation of a path. A type parameter ties the observation to that path.
pub type PathInfo[path: Path] {
    cases {
        ## The target is a directory. Records both access permissions observed at check time.
        case Directory {
            ## Whether the directory was readable when checked.
            pub field readable: Bool;
            ## Whether names could be looked up in the directory when checked.
            pub field searchable: Bool;
        }
        ## The target existed and was something other than a directory at check time.
        case Other;
    }
}

@doc("""
Read-only file system capability provided by the host platform.
Each field is a runtime operation; `inspect_path` returns an observation indexed by its target path.
""")
pub type FileRead {
    ## Reads the process's current working directory.
    pub field current_dir: () ~> Result[Path];
    ## Resolves relative paths and follows symbolic links to a canonical absolute path.
    pub field canonicalize: Path ~> Result[Path];
    ## Inspects a resolved path and returns an observation indexed by `target`.
    pub field inspect_path: (target: Path) ~> Result[PathInfo[target]];
}

## Stores a directory path that passed the read and search checks. Later access can still fail.
pub type Directory {
    ## The canonical absolute path obtained by this check.
    pub field path: Path;

    @doc("""
    Resolves relative paths and follows symbolic links through `fs`, then checks that the target is a readable, searchable directory.
    Returns the directory on success or `Err` if resolution or a check fails.
    """)
    pub fn open(fs: FileRead, path: Path) ~> Result[Directory] {
        fs.canonicalize(path).and_then(target => {
            fs.inspect_path(target).and_then(info => match info {
                PathInfo[target].Directory { readable: let readable, searchable: let searchable } =>
                    if readable, searchable {
                        Result[Directory].Ok { value: Directory { path: target } }
                    } else {
                        Result[Directory].Err { error: Error { reason: "Directory is inaccessible" } }
                    },
                PathInfo[target].Other {} =>
                    Result[Directory].Err { error: Error { reason: "Path is not a directory" } }
            })
        })
    }
}

fn open_text(fs: FileRead, text: Str) ~> Result[Directory] {
    Directory.open(fs, Path.from_text(text))
}

## Opens a directory through `fs` given a byte path or a string. Only the string is encoded as UTF-8.
@doc.example("overload-directory")
pub overload open_dir { Directory.open; open_text; }
