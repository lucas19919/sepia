"""Fetches the local embedding model into data/models, and checks each file against its known hash.

Sepia never downloads anything while it runs. This runs once, and a real install ships the files.

    py -3 deploy/get_model.py
"""

import hashlib
import sys
import urllib.request
from pathlib import Path

REPO = "https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2/resolve/main"
TARGET = Path(__file__).resolve().parents[1] / "data" / "models" / "paraphrase-multilingual-MiniLM-L12-v2"

# Each file, where it's kept in that repository, and its SHA-256.
FILES = {
    "model.onnx": ("onnx/model_quantized.onnx", "66fc00f5f29afcaff34092e1bdd20008ca3918265a82fb9695a551e510cc4ebc"),
    "tokenizer.json": ("tokenizer.json", "b60b6b43406a48bf3638526314f3d232d97058bc93472ff2de930d43686fa441"),
    "config.json": ("config.json", "05b570bff786faa5c4604152aa16f19f77ed6dfc31e47dd0f3dd987078693ac7"),
    "special_tokens_map.json": ("special_tokens_map.json", "06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f"),
    "tokenizer_config.json": ("tokenizer_config.json", "3f5961b9ac86288cccdb97f32fb848d6187c78e1603958c53f3ea1f296b7d8a2"),
}


def digest(path: Path) -> str:
    sha = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            sha.update(chunk)
    return sha.hexdigest()


def main() -> int:
    TARGET.mkdir(parents=True, exist_ok=True)
    for name, (source, expected) in FILES.items():
        path = TARGET / name
        if path.exists() and digest(path) == expected:
            print(f"{name}: already here")
            continue
        print(f"{name}: downloading", flush=True)
        partial = path.with_suffix(path.suffix + ".part")
        urllib.request.urlretrieve(f"{REPO}/{source}", partial)
        found = digest(partial)
        if found != expected:
            partial.unlink()
            print(f"{name} doesn't match its known hash, so it wasn't kept. It was {found}.", file=sys.stderr)
            return 1
        partial.replace(path)
    print(f"the model is in {TARGET}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
