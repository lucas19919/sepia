"""Fetches the models Sepia runs itself into data/models, and checks each file against its known hash.

Sepia never downloads anything while it runs. This runs once in a checkout, and as an image is built, so both images have
the ones Sepia uses by itself (deploy/MODELS.md).

    py -3 deploy/get_model.py                        # the ones Sepia uses by itself, about 300 MB
    py -3 deploy/get_model.py bge-reranker-v2-m3     # only the ones named
"""

import hashlib
import sys
import urllib.request
from pathlib import Path

HUB = "https://huggingface.co"
TARGET = Path(__file__).resolve().parents[1] / "data" / "models"

# Each model: the repository and the version of it, then each file, where it's kept there, and its SHA-256. A model that
# reads scans is made of two, one that finds the lines and one that reads them, so its files name their own repository.
# The names are those in `crates/search/src/local.rs`.
MODELS = {
    "paraphrase-multilingual-MiniLM-L12-v2": (
        "Xenova/paraphrase-multilingual-MiniLM-L12-v2",
        "2c4055b12046f11709e9df2c122e59ffbdc2f900",
        {
            "model.onnx": ("onnx/model_quantized.onnx", "66fc00f5f29afcaff34092e1bdd20008ca3918265a82fb9695a551e510cc4ebc"),
            "tokenizer.json": ("tokenizer.json", "b60b6b43406a48bf3638526314f3d232d97058bc93472ff2de930d43686fa441"),
            "config.json": ("config.json", "05b570bff786faa5c4604152aa16f19f77ed6dfc31e47dd0f3dd987078693ac7"),
            "special_tokens_map.json": ("special_tokens_map.json", "06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f"),
            "tokenizer_config.json": ("tokenizer_config.json", "3f5961b9ac86288cccdb97f32fb848d6187c78e1603958c53f3ea1f296b7d8a2"),
        },
    ),
    "mmarco-mMiniLMv2-L12-H384-v1": (
        "cross-encoder/mmarco-mMiniLMv2-L12-H384-v1",
        "1427fd652930e4ba29e8149678df786c240d8825",
        {
            "model.onnx": ("onnx/model_quint8_avx2.onnx", "6c2513767fb63d008a4377bef7a7a3555433d9436342bb53e35a3a72ffc52d4b"),
            "tokenizer.json": ("tokenizer.json", "62c24cdc13d4c9952d63718d6c9fa4c287974249e16b7ade6d5a85e7bbb75626"),
            "config.json": ("config.json", "cc2cfe51aa3fd759d21d21acf5dfd6994aa67a3c9210636d22e143699d336c77"),
            "special_tokens_map.json": ("special_tokens_map.json", "378eb3bf733eb16e65792d7e3fda5b8a4631387ca04d2015199c4d4f22ae554d"),
            "tokenizer_config.json": ("tokenizer_config.json", "e7fbfbfa6347b4e414c1cee50d142e2c2f9a895dad68b068ae83a8b564c3837e"),
        },
    ),
    "bge-reranker-v2-m3": (
        "onnx-community/bge-reranker-v2-m3-ONNX",
        "6f5ff65298512715a1e669753bc754d2bc8f367b",
        {
            "model.onnx": ("onnx/model_int8.onnx", "912fc1215c2dbff6499700534bd8d31253af01573861abbfc43afd1fab6cce5d"),
            "tokenizer.json": ("tokenizer.json", "8bf8afbfd11306bd872018c53bfdf2e160a56f8edbcf49933324404791c148d3"),
            "config.json": ("config.json", "122e922dcfed6503c8721e6fe1daf090340c3d95ca7f3aa3a72730b321a51cfd"),
            "special_tokens_map.json": ("special_tokens_map.json", "8c785abebea9ae3257b61681b4e6fd8365ceafde980c21970d001e834cf10835"),
            "tokenizer_config.json": ("tokenizer_config.json", "b87c8703482b0300d3da30e201519aa641f6a450f5eb5bf1e624afbf70c74d80"),
        },
    ),
    "PP-OCRv6-small": (
        "PaddlePaddle/PP-OCRv6_small_rec_onnx",
        "b8f84f0b80c529de40b4fbb3544b84fa7233a513",
        {
            "model.onnx": ("inference.onnx", "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"),
            "letters.yml": ("inference.yml", "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1"),
            "lines.onnx": (
                "PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62/inference.onnx",
                "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
            ),
        },
    ),
    "PP-OCRv6-medium": (
        "PaddlePaddle/PP-OCRv6_medium_rec_onnx",
        "50c7eacafc52fa7bcf4194e8cd08e46f8558504b",
        {
            "model.onnx": ("inference.onnx", "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba"),
            "letters.yml": ("inference.yml", "991b700facf5b50a7de193468207d5f4255b538dde0d312ae3b7c7a9b6873129"),
            "lines.onnx": (
                "PaddlePaddle/PP-OCRv6_medium_det_onnx/resolve/61323801669c338b7891481ec7bac61ce31b576a/inference.onnx",
                "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
            ),
        },
    ),
}

# What's fetched when none is named: what Sepia uses until somebody chooses otherwise.
USUAL = ["paraphrase-multilingual-MiniLM-L12-v2", "mmarco-mMiniLMv2-L12-H384-v1", "PP-OCRv6-small"]


def digest(path: Path) -> str:
    sha = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            sha.update(chunk)
    return sha.hexdigest()


def fetch(model: str) -> bool:
    """One model into its own folder, and whether every file was the one expected."""
    repo, version, files = MODELS[model]
    folder = TARGET / model
    folder.mkdir(parents=True, exist_ok=True)
    for name, (source, expected) in files.items():
        path = folder / name
        if path.exists() and digest(path) == expected:
            print(f"{model}/{name}: already here")
            continue
        print(f"{model}/{name}: downloading", flush=True)
        partial = path.with_suffix(path.suffix + ".part")
        where = source if "/resolve/" in source else f"{repo}/resolve/{version}/{source}"
        urllib.request.urlretrieve(f"{HUB}/{where}", partial)
        found = digest(partial)
        if found != expected:
            partial.unlink()
            print(f"{model}/{name} doesn't match its known hash, so it wasn't kept. It was {found}.", file=sys.stderr)
            return False
        partial.replace(path)
    print(f"{model} is in {folder}")
    return True


def main() -> int:
    wanted = sys.argv[1:] or USUAL
    if unknown := [m for m in wanted if m not in MODELS]:
        print(f"There's no model called {unknown[0]}. Name one of: {', '.join(MODELS)}.", file=sys.stderr)
        return 2
    return 0 if all([fetch(m) for m in wanted]) else 1


if __name__ == "__main__":
    sys.exit(main())
