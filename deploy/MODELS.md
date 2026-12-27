# The models in Sepia's images

Each is as its makers published it, under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
`deploy/get_model.py` fetches them from Hugging Face as an image is built, and checks each file against its known hash.

| Model | What it does | From |
|---|---|---|
| `paraphrase-multilingual-MiniLM-L12-v2` | Finds text by its meaning | [sentence-transformers](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2), as ONNX by [Xenova](https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2) |
| `mmarco-mMiniLMv2-L12-H384-v1` | Puts the best of what's found first | [cross-encoder](https://huggingface.co/cross-encoder/mmarco-mMiniLMv2-L12-H384-v1) |
| `PP-OCRv6-small` | Reads scans | PaddlePaddle, [the lines](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx) and [the words](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx) |
