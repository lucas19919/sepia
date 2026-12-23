# Sepia Fine-Tune Reference Runner

Reference GPU runner implementing the Fine-Tune Studio runner contract (`POST /jobs`, `GET /jobs/{id}`, `GET /jobs/{id}/artifact`, `POST /serve`) for LoRA (SFT) and DPO training on private or rented EU GPU hardware.

## Running locally in dry-run mode (no GPU)

```bash
SEPIA_RUNNER_DRY_RUN=1 SEPIA_RUNNER_WORK_DIR=./tmp-runner SEPIA_VLLM_URL=http://127.0.0.1:8000/v1 \
  python deploy/fine-tune-runner/server.py
```

## Running on a GPU host with Docker

```bash
docker build -t sepia-fine-tune-runner deploy/fine-tune-runner
docker run --gpus all -p 127.0.0.1:8090:8090 \
  -e SEPIA_RUNNER_TOKEN="your-shared-secret" \
  -e SEPIA_VLLM_URL="http://vllm:8000/v1" \
  -v sepia-adapters:/var/lib/sepia-runner \
  sepia-fine-tune-runner
```

Register `http://127.0.0.1:8090` (or its internal HTTPS URL) under **Settings → AI & Spend → Fine-tune studio → Training → Add training server**.
