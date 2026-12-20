"""Compare the compiled Spore filter with tomllib and, optionally, spore doc."""

import argparse
import hashlib
import json
import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def compact(value: object, *, sorted_keys: bool = False) -> bytes:
    return json.dumps(
        value, ensure_ascii=False, separators=(",", ":"), sort_keys=sorted_keys
    ).encode()


def main() -> None:
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument(
        "--binary", type=Path, default=ROOT / "target/release/examples/formats"
    )
    cli.add_argument(
        "--source",
        type=Path,
        default=ROOT,
        help="Spore tree with stdlib/ and examples/",
    )
    cli.add_argument("--spore", type=Path, help="CLI with spore doc support")
    args = cli.parse_args()
    stdlib = args.source / "stdlib"
    locales = sorted((stdlib / "locales/zh-Hans").glob("*.toml"))
    directory = stdlib / "docs.toml"
    manifests = sorted((args.source / "examples").rglob("spore.toml"))
    if not locales or not manifests:
        raise SystemExit("expected translation files and example manifests")

    def convert(mode: str, data: bytes, *files: Path) -> bytes:
        return subprocess.check_output(
            [args.binary, mode, *files], input=data, timeout=120
        )

    parsed = {}
    for path in [directory, *locales, *manifests]:
        raw = path.read_bytes()
        result = convert("toml", raw)
        if result != compact(tomllib.loads(raw.decode())):
            raise SystemExit(f"TOML content or order differs: {path}")
        parsed[path] = json.loads(result)
    print(f"{len(parsed)} TOML files match tomllib, including order")
    if not args.spore:
        return

    def doc(fmt: str, *flags: str) -> dict:
        return json.loads(
            subprocess.check_output(
                [
                    args.spore,
                    "doc",
                    "--stdlib",
                    stdlib,
                    "--strict",
                    "-f",
                    fmt,
                    *flags,
                ]
            )
        )

    groups = parsed[directory]["groups"]
    members = [name for group in groups.values() for name in group["members"]]
    order = doc("json")["order"]
    if len(members) != len(order) or any(
        order[name] != i for i, name in enumerate(members)
    ):
        raise SystemExit("spore doc member order differs")
    report = doc("report", "-l", "zh-Hans")
    items = doc("review")["items"]
    names = [
        f"{e['kind']}:{e['name']}" for path in locales for e in parsed[path]["entry"]
    ]
    if (
        len(names) != len(set(names))
        or not set(names) == items.keys() == report["zh-Hans"]["entries"].keys()
    ):
        raise SystemExit("translation identities differ")
    if {f"group:{key}" for key in groups} != {
        k for k in items if k.startswith("group:")
    }:
        raise SystemExit("group identities differ")
    audit = json.loads(convert("audit", compact(report), *locales))
    if audit != {"missing": [], "orphaned": [], "duplicates": []}:
        raise SystemExit(f"identity audit: {audit}")
    print(
        f"{len(groups)} groups, {len(members)} members and {len(names)} translations match spore doc"
    )

    # Batch the exact inputs, not the digest strings. The array framing must
    # match byte-for-byte before the per-entry hashes can be checked.
    entries = list(items.values())
    for i in range(0, len(entries), 16):
        batch = entries[i : i + 16]
        inputs = [entry["source"] for entry in batch]
        encoded = [compact(src, sorted_keys=True) for src in inputs]
        if convert("sorted", compact(inputs)) != b"[" + b",".join(encoded) + b"]":
            raise SystemExit(f"sorted UTF-8 differs in review batch {i}")
        for entry, data in zip(batch, encoded, strict=True):
            if "v1:sha256:" + hashlib.sha256(data).hexdigest() != entry["based_on"]:
                raise SystemExit(f"review digest mismatch: {entry['location']}")
    print(f"{len(entries)} review inputs reproduce their v1 digests")


if __name__ == "__main__":
    main()
