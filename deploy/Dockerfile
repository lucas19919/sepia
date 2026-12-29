# Sepia in one image: the engine and the worker, the app, the connectors and the samples. Each release
# publishes it, and `docker compose up` in the repository's root downloads and starts it (see compose.yaml). Building it
# from the root by hand:
#
#     docker build -f deploy/Dockerfile -t sepia:local .
#
# Crates come from `deploy/crates/vendor` when `sh deploy/crates/vendor.sh` has filled it from this machine's cargo
# cache, so nothing is downloaded for them, and from crates.io otherwise.
#
# It's built on Debian trixie because the ONNX Runtime that fastembed downloads for Linux needs glibc 2.38 and GCC 13's
# libstdc++, which bookworm doesn't have. The runtime is trixie too, to match the glibc the binaries were linked with.
#
# What the build downloads: the app's npm packages, the connectors' Python packages from PyPI, the models from Hugging
# Face (deploy/MODELS.md), and ONNX Runtime for Linux from pyke's CDN, plus crates from crates.io when they aren't vendored.
#
# Nothing here holds a login. The store's and the sample's come from the environment where the image runs.

FROM oven/bun:1.5.0-alpine AS app
WORKDIR /src/app
COPY app/package.json app/bun.lock app/bunfig.toml ./
RUN bun install --frozen-lockfile
COPY app/ ./
RUN bun run build

FROM rust:1.98.1-trixie AS build
# How many jobs cargo runs at once. Empty means one per core. DuckDB's C++ takes about 1.5 GB a job.
ARG JOBS=
# Builds keep cargo's target and ONNX Runtime's download in caches of their own, together, since a build script's
# output in the target names where ONNX Runtime was put. Every checkout on a machine shares the target's cache, and
# cargo goes by file times, so another checkout's older sources could look built already: the workspace's own files
# are touched before building, so its crates are always built from what was copied, and only the dependencies come
# from the cache. This step only runs when something copied has changed, which needs those crates built anyway.
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY crates crates
COPY tests tests
# The worker includes AdventureWorks' model, as the modeller's example.
COPY samples/adventureworks/ontology.yaml samples/adventureworks/bindings.yaml samples/adventureworks/
COPY deploy/crates deploy/crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=sepia-target-trixie,target=/src/target \
    --mount=type=cache,id=sepia-ort,target=/root/.cache \
    set -e; \
    find crates tests samples -type f -exec touch {} +; \
    if [ -d deploy/crates/vendor ]; then \
      cat deploy/crates/vendored.toml >> .cargo/config.toml; \
    fi; \
    cargo build --release --locked ${JOBS:+--jobs $JOBS} -p sepia-http -p sepia-worker; \
    mkdir -p /out; \
    cp target/release/sepia-engine target/release/sepia-worker /out/

# The models Sepia runs itself, each file checked against its known hash, so search, reranking and scans work from the first
# start and nothing is fetched while Sepia runs.
FROM python:3.12-slim-trixie AS models
WORKDIR /src
COPY deploy/get_model.py deploy/
RUN python deploy/get_model.py

FROM python:3.12-slim-trixie
WORKDIR /sepia
COPY connectors/requirements.txt connectors/requirements.txt
RUN pip install --no-cache-dir -r connectors/requirements.txt
COPY --from=build /out/ /usr/local/bin/
COPY --from=app /src/app/dist app/dist
COPY connectors connectors
COPY samples/unseen samples/unseen
COPY samples/maritime samples/maritime
COPY samples/apps samples/apps
COPY deploy/start.sh deploy/serve.sh deploy/ready.py deploy/sample.py deploy/
# The mailbox a sample's email goes to.
COPY tests/fakes/mail.py tests/fakes/
COPY LICENSE ./
COPY deploy/MODELS.md models/README.md
COPY --from=models /src/data/models models
# What Sepia keeps beside its store: its model, which changes as it's changed from the browser, and what each sync
# read. A firm's own models go in data/models, before those that came with the image in models. SEPIA_APPS is where Build's Apps finds the packs. SEPIA_SECRETS_KEY_FILE is the key deploy/start.sh makes when
# SEPIA_SECRETS_KEY isn't set: named here, not only there, so a command run with `docker compose exec` has it too.
ENV SEPIA_MODELS=/sepia/data/models SEPIA_SHIPPED_MODELS=/sepia/models SEPIA_APPS=/sepia/samples/apps SEPIA_SECRETS_KEY_FILE=/sepia/data/secrets-key PYTHONDONTWRITEBYTECODE=1
VOLUME /sepia/data
EXPOSE 8787
CMD ["sh", "deploy/start.sh"]
