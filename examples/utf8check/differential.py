"""Cross-check the CLI's first invalid byte against Python's strict decoder."""

import random
import subprocess
import tempfile
from pathlib import Path


def inputs():
    for lead in range(256):
        yield b"prefix" + bytes([lead, 0x80, 0x80, 0x80])
    rng = random.Random(0)
    for _ in range(256):
        prefix = "aé中𠮷" * rng.randrange(8)
        yield prefix.encode() + rng.randbytes(rng.randrange(12))
    for split in range(1, 5):
        yield b"a" * (4096 - split) + "𠮷".encode() + b"\xed\xa0\x80"


def main() -> None:
    binary = Path(__file__).resolve().parents[2] / "target/release/examples/utf8check"
    with tempfile.TemporaryDirectory() as directory:
        paths = []
        errors = []
        for index, data in enumerate(inputs()):
            path = Path(directory) / str(index)
            paths.append(path)
            path.write_bytes(data)
            try:
                data.decode("utf-8")
            except UnicodeDecodeError as error:
                errors.append(f"{path}: invalid UTF-8 at byte {error.start}")
        result = subprocess.run([binary, *paths], capture_output=True, text=True)
        if result.returncode != 1 or result.stdout or result.stderr.splitlines() != errors:
            raise SystemExit(f"unexpected utf8check output (exit {result.returncode}): {result.stderr}")
        print(f"{len(paths)} files agree with Python, including {len(errors)} first-error offsets")


if __name__ == "__main__":
    main()
