# 1. Interface React
FROM node:22-slim AS interface
WORKDIR /app/site
RUN npm install -g pnpm@10
COPY site/package.json site/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY site/ ./
RUN pnpm build

# 2. Serveur Rust, qui contient l'interface construite juste avant
FROM rust:1-slim-trixie AS serveur
WORKDIR /app/server
COPY server/ ./
COPY --from=interface /app/site/dist /app/site/dist
# Les deux caches évitent de recompiler toutes les bibliothèques à chaque changement.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/server/target \
    touch src/lib.rs src/main.rs && cargo build --release --locked && cp target/release/docagent-site /usr/local/bin/

# 3. Image finale : le serveur et l'assistant en Python, qu'il lance lui-même
FROM python:3.13-slim
WORKDIR /app
ENV PYTHONUNBUFFERED=1 PYTHON=python SITE_HOST=0.0.0.0 SITE_PORT=3000 DATA_DIR=/app/data

COPY requirements-site.txt .
RUN pip install --no-cache-dir -r requirements-site.txt

COPY --from=serveur /usr/local/bin/docagent-site /usr/local/bin/
COPY corpus/ corpus/
COPY docagent/ docagent/

# Le volume "donnees" reprend le propriétaire de ce dossier.
RUN useradd --create-home docagent && mkdir data && chown docagent data
USER docagent

EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=2s \
    CMD ["python", "-c", "import urllib.request; urllib.request.urlopen('http://localhost:3000/', timeout=4)"]
# Le serveur s'arrête proprement avec Ctrl+C (SIGINT), pas avec le signal habituel de Docker.
STOPSIGNAL SIGINT
CMD ["docagent-site"]
