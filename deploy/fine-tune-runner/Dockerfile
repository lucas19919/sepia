FROM pytorch/pytorch:2.6.0-cuda12.4-cudnn9-runtime

WORKDIR /opt/sepia-runner
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt

COPY server.py train_adapter.py ./

ENV SEPIA_RUNNER_HOST=0.0.0.0 \
    SEPIA_RUNNER_PORT=8090 \
    SEPIA_RUNNER_WORK_DIR=/var/lib/sepia-runner \
    SEPIA_VLLM_URL=http://127.0.0.1:8000/v1

EXPOSE 8090
CMD ["python3", "server.py"]
