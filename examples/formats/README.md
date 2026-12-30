# Local Spore format libraries

Read a project manifest as ordered data without giving a parser filesystem access:

```sh
cargo build --release --locked -p sporec-driver --example formats
target/release/examples/formats toml < examples/formats/spore.toml
target/release/examples/formats toml < stdlib/docs.toml
printf '%s' '{"z":0,"a":[3,1]}' | target/release/examples/formats sorted
```

Run these commands from the repository root. The last one writes `{"a":[3,1],"z":0}`.
The [embedding example](../../crates/sporec-driver/examples/formats.rs) checks and links
`byte-filter-v1`, not the console platform. It reads stdin and, only for `audit`, the
UTF-8 files named by the caller. It does not open files mentioned in a manifest.
The [adapter](filter/src/bridge.sp) exposes one conversion and can report a failure.
The five library packages have no platform dependency, no native declarations and
no file access. They use the compiler's core library but are not preloaded or shipped
as extra core modules. Their interfaces are experimental.

## Use a library from another project

Declare the packages you import as direct dependencies. For a sibling of `formats/`:

```toml
[dependencies]
binary = { path = "../formats/binary" }
text = { path = "../formats/text" }
data = { path = "../formats/data" }
toml = { path = "../formats/toml" }
json = { path = "../formats/json" }
```

```spore
import text;
import toml;
import json;

fn convert(source: Str) -> text.Result[text.Text] {
    match toml.parse(text.of_str(source)) {
        text.Result.Err { error: let e } => text.err[text.Text](e),
        text.Result.Ok { value: let v } => text.ok[text.Text](json.render(v)),
    }
}
```

- [binary](binary/src/binary.sp) provides [unsigned fields](#read-and-write-unsigned-fields)
  for byte lists, including checked shifts and little-endian prefix reads.
- [text](text/src/text.sp) uses scalar lists, not byte lists, as `Text`. For arbitrary input use
  [utf8.decode](text/src/utf8.sp) first. Pass each chunk to `utf8.feed` starting at `utf8.initial`;
  call `utf8.finish` only at EOF. `utf8.chunks` proves that splitting the input preserves the
  state, not that every accepted byte sequence is valid. A malformed sequence is reported at
  its lead byte. A bad continuation is excluded from the rejected range. Offsets are zero-based
  UTF-8 bytes, end exclusive. `os.encode_scalars` converts computed text back to bytes, reporting
  an invalid **scalar index** instead. Neither conversion normalizes text or inserts a BOM.
- [ordered](text/src/ordered.sp) stores entries in a list. Lookup and replacement are linear.
  A replacement keeps its slot. Sorting uses scalar order and is quadratic in the number of
  keys. This example targets small tables; it buffers the input and the resulting tree.
- [data](data/src/value.sp) shares quoted strings, tokens with byte spans, checked number
  spellings and nested values. Groups are limited to 128 levels; TOML paths to 128 components.
- [toml](toml/src/toml.sp) handles the TOML 1.0 subset used here: bare and quoted keys,
  dotted assignments and headers, arrays of tables, arrays, inline tables with single-part
  keys, comments, strings including multiline forms, booleans and decimal integers. Reopening
  a closed value or defining a key twice is an error. Dates, times, floating point values,
  non-decimal integers and dotted keys inside inline tables are not supported. This is not
  the compiler's manifest resolver or a complete TOML implementation.
- [json](json/src/json.sp) has two distinct reading policies. `json.parse_pairs` with
  `json.render` retains member order and repeated names (`json` mode). `json.parse` rejects
  repeated decoded names; `json.sorted` recursively sorts objects, never arrays (`sorted`
  mode). Integers use decimal digits without separators or negative zero. Fractional and
  exponent spellings stay intact. This is not a general numeric canonicalization scheme.

## Read and write unsigned fields

The [binary package](binary/src/binary.sp) represents `U32` and `U64` as bounded
`Int` values. [u32](binary/src/u32.sp) and [u64](binary/src/u64.sp) expose the same
operations. Each `Byte` is a `numeric.U8`. A prefix read consumes four
or eight little-endian bytes. Keep
`read.rest` for the next field. For a field supplied on its own, check that the
suffix is empty.

```spore
import binary;
import u32;

fn test_count() -> Bool {
    match u32.read_le([160u8, 134u8, 1u8, 0u8]) {
        Either.Right { value: let read } when (List.Empty {} = read.rest) => {
            let bytes = u32.write_le(read.value);
            if read.value.value == 100000, List.length[Byte](bytes) == 4 { true } else { false }
        },
        _ => false,
    }
}
```

The [tests](src/binary_test.sp) compare the encoded bytes and check the count
against the size of a binary STL file. After the 80-byte header and the count,
each triangle occupies 50 bytes. Compute lengths as `Int` to retain every bit.

- `checked` reports `OutOfRange` for negative or oversized integers.
  `wrapping` keeps the low bits by Euclidean remainder. For example,
  `u32.wrapping(-1).value` is 4294967295.
- `read_le` reports `ShortInput` on a truncated field. It does not scan
  the suffix. The caller can keep the original bytes for a retry.
- `bit_and`, `bit_or`, `bit_xor` and `bit_not` preserve the width. The logical
  shifts `shift_left` and `shift_right` fill with zeros. Both report
  `InvalidShift` if the count is negative or reaches or exceeds the word width.
  These pure Spore operations use bounded loops and mathematical integers.

## Check the real inputs

```sh
spore test examples/formats
cargo test --locked -p sporec-driver --example formats
python3 examples/formats/differential.py
```

The [differential check](differential.py) uses Python 3.11+ `tomllib` to check the complete
ordered JSON output for every example manifest, the group directory and the Simplified
Chinese resources. To also check a CLI that provides `spore doc`, pass its executable path:

```sh
python3 examples/formats/differential.py --spore /path/to/spore
/path/to/spore doc --stdlib stdlib -f report -l zh-Hans |
  target/release/examples/formats audit stdlib/locales/zh-Hans/*.toml
```

[Identity audit](src/catalog.sp) compares `kind:name` pairs across all the supplied files
with one language's expected `entries`. It returns `missing`, `orphaned` and `duplicates`
as data, including one duplicate for each extra occurrence. It does not judge translations
or refresh `based_on`. The Python check separately compares the explicit member order and
review identities, then verifies that Spore's sorted UTF-8 bytes reproduce the existing
v1 review hashes. Use `--source /path/to/checkout` to check another source tree.
The Rust documentation tool remains responsible for Markdown, locale selection and evidence.
