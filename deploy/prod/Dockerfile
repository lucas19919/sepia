# Sepia for a firm's own server: the engine, the worker, the connectors and the app, without the samples, run as a user
# that isn't root, on a root filesystem deploy/prod/docker-compose.yml mounts read-only. Built from the repository's
# root by that compose file, or by hand:
#
#     docker build -f deploy/prod/Dockerfile -t sepia:prod .
#     docker build -f deploy/prod/Dockerfile --build-arg SQLSERVER_ODBC=1 -t sepia:prod-mssql .   # with SQL Server's driver
#
# Released images are built the same way by .github/workflows/release.yml, scanned and pushed to GHCR.
#
# The first stages are deploy/Dockerfile's, so the same crates, app and models go into both: see there for where
# crates come from, and why it's Debian trixie. Nothing here holds a login: the store's,
# the secrets key and every source's come from the environment the container runs in.

FROM oven/bun:1.5.0-alpine AS app
WORKDIR /src/app
COPY app/package.json app/bun.lock app/bunfig.toml ./
RUN bun install --frozen-lockfile
COPY app/ ./
RUN bun run build

FROM rust:1.98.1-trixie AS build
ARG JOBS=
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
# SQL Server's ODBC driver, for the `mssql` connector, only when built with `--build-arg SQLSERVER_ODBC=1`: it's
# Microsoft's, under Microsoft's licence, which building with it accepts. It comes from Microsoft's own package source
# for this Debian release, checked with Microsoft's signing key.
ARG SQLSERVER_ODBC=
RUN if [ -n "$SQLSERVER_ODBC" ]; then \
      set -e; \
      apt-get update; \
      apt-get install -y --no-install-recommends ca-certificates curl gnupg; \
      . /etc/os-release; \
      curl -fsSL https://packages.microsoft.com/keys/microsoft.asc | gpg --dearmor -o /usr/share/keyrings/microsoft-prod.gpg; \
      echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/microsoft-prod.gpg] https://packages.microsoft.com/debian/${VERSION_ID}/prod ${VERSION_CODENAME} main" > /etc/apt/sources.list.d/microsoft-prod.list; \
      apt-get update; \
      ACCEPT_EULA=Y apt-get install -y --no-install-recommends msodbcsql18 unixodbc; \
      apt-get purge -y --auto-remove curl gnupg; \
      rm -rf /var/lib/apt/lists/*; \
    fi
# What Backups runs, from Debian's own packages: pg_dump and pg_restore of the store's version (17, trixie's), age to
# encrypt, restic and rclone to send to a destination, tar, and ssh-keyscan to check an SFTP server's host key.
RUN set -e; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates postgresql-client-17 age restic rclone openssh-client tar; \
    rm -rf /var/lib/apt/lists/*
COPY connectors/requirements.txt connectors/requirements.txt
RUN pip install --no-cache-dir -r connectors/requirements.txt
COPY --from=build /out/ /usr/local/bin/
COPY --from=app /src/app/dist app/dist
COPY connectors connectors
COPY samples/apps samples/apps
COPY deploy/serve.sh deploy/ready.py deploy/
COPY deploy/prod/run.sh deploy/prod/
COPY LICENSE ./
COPY deploy/MODELS.md models/README.md
COPY --from=models /src/data/models models
# Sepia runs as its own user, which owns only /sepia/data: everything else is root's, and read-only when it runs. The
# folders are made here, owned by that user, so the volumes compose mounts on them start out owned by it too.
RUN groupadd --system --gid 10001 sepia \
    && useradd --system --uid 10001 --gid sepia --home-dir /sepia/data --no-create-home --shell /usr/sbin/nologin sepia \
    && mkdir -p /sepia/data/model /sepia/data/blobs /sepia/data/models /sepia/managed/garage /sepia/managed-data/garage /sepia/backup-work \
    && chown -R sepia:sepia /sepia/data /sepia/managed /sepia/managed-data /sepia/backup-work
# What Sepia keeps beside its store, all under /sepia/data: its model, which changes as it's changed from the browser,
# what each sync read, and a firm's own models, which come before those the image has in models. HOME is there too, for anything a connector
# caches. Python writes no bytecode, since the code is read-only.
ENV SEPIA_MODELS=/sepia/data/models SEPIA_SHIPPED_MODELS=/sepia/models SEPIA_APPS=/sepia/samples/apps HOME=/sepia/data PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
USER sepia
VOLUME /sepia/data
EXPOSE 8787
HEALTHCHECK --interval=15s --timeout=5s --start-period=60s --retries=4 CMD ["python", "deploy/ready.py"]
CMD ["bash", "deploy/prod/run.sh"]
