"""A stand-in for the search model: a real ONNX file and tokenizer, but tiny, for tests that aren't about how well
search finds things. Sepia loads it, cuts text into tokens and stores its vectors as it does the real one's, in a
thousandth of the time. A text's vector is the average of one made-up vector for each of its letters.

python tests/fakes/small_model.py FOLDER REAL    # FOLDER then holds it by the real one's name, and links REAL's others
"""

import json
import random
import struct
import sys
from pathlib import Path

NAME = "paraphrase-multilingual-MiniLM-L12-v2"
LENGTH = 384
LETTERS = ["<pad>", "<unk>", *"abcdefghijklmnopqrstuvwxyz0123456789äöüßéè.,:;-_/@&()'\"%€$#+*"]
FLOAT, INTEGER = 1, 7


def number(value: int) -> bytes:
    said = b""
    while value > 0x7F:
        said += bytes([value & 0x7F | 0x80])
        value >>= 7
    return said + bytes([value])


def field(tag: int, value) -> bytes:
    """One field of a protobuf message, which is what an ONNX file is."""
    if isinstance(value, int):
        return number(tag << 3) + number(value)
    raw = value.encode() if isinstance(value, str) else value
    return number(tag << 3 | 2) + number(len(raw)) + raw


def tensor(name: str, kind: int, *shape) -> bytes:
    """What goes in or comes out: its name, and its type and shape, where a letter is any length."""
    dims = b"".join(field(1, field(1, d) if isinstance(d, int) else field(2, d)) for d in shape)
    return field(1, name) + field(2, field(1, field(1, kind) + field(2, dims)))


def model() -> bytes:
    made_up = random.Random(1)
    table = b"".join(struct.pack("<f", made_up.gauss(0, 1)) for _ in range(len(LETTERS) * LENGTH))
    held = field(1, len(LETTERS)) + field(1, LENGTH) + field(2, FLOAT) + field(8, "table") + field(9, table)
    look_up = field(1, "table") + field(1, "input_ids") + field(2, "last_hidden_state") + field(3, "look_up") + field(4, "Gather")
    graph = field(1, look_up) + field(2, "small") + field(5, held)
    for name in ("input_ids", "attention_mask", "token_type_ids"):
        graph += field(11, tensor(name, INTEGER, "texts", "tokens"))
    graph += field(12, tensor("last_hidden_state", FLOAT, "texts", "tokens", LENGTH))
    return field(1, 8) + field(2, "sepia") + field(7, graph) + field(8, field(1, "") + field(2, 17))


def tokenizer() -> dict:
    special = [{"id": i, "content": LETTERS[i], "single_word": False, "lstrip": False, "rstrip": False, "normalized": False, "special": True} for i in (0, 1)]
    letters = {"type": "BPE", "dropout": None, "unk_token": "<unk>", "continuing_subword_prefix": None, "end_of_word_suffix": None, "fuse_unk": False, "byte_fallback": False, "vocab": {letter: i for i, letter in enumerate(LETTERS)}, "merges": []}
    return {"version": "1.0", "truncation": None, "padding": None, "added_tokens": special, "normalizer": {"type": "Lowercase"}, "pre_tokenizer": {"type": "Whitespace"}, "post_processor": None, "decoder": None, "model": letters}


def main():
    folder, real = Path(sys.argv[1]), Path(sys.argv[2]).resolve()
    small = folder / NAME
    small.mkdir(parents=True, exist_ok=True)
    (small / "model.onnx").write_bytes(model())
    for name, said in {
        "tokenizer.json": tokenizer(),
        "config.json": {"pad_token_id": 0, "hidden_size": LENGTH},
        "special_tokens_map.json": {"pad_token": "<pad>", "unk_token": "<unk>"},
        "tokenizer_config.json": {"model_max_length": 512, "pad_token": "<pad>"},
    }.items():
        (small / name).write_text(json.dumps(said), encoding="utf-8")
    for other in real.iterdir():
        if other.is_dir() and other.name != NAME and not (folder / other.name).exists():
            (folder / other.name).symlink_to(other, target_is_directory=True)


if __name__ == "__main__":
    main()
